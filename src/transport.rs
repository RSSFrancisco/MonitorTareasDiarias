use std::fs::{self, DirBuilder};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, ensure};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
#[cfg(any(test, feature = "desktop"))]
use rustls::{ClientConfig, ClientConnection, RootCertStore, pki_types::ServerName};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::model::{Request, Response};

const LOCAL_ADDRESS: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 47_638);
const IO_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_MESSAGE_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct DataPaths(PathBuf);

impl DataPaths {
    pub(crate) fn new(root: &Path) -> Self {
        Self(root.to_path_buf())
    }

    fn privateDirectory(&self) -> PathBuf {
        self.0.join("private")
    }

    fn identityPath(&self) -> PathBuf {
        self.privateDirectory().join("identity.msgpack")
    }

    fn certificatePath(&self) -> PathBuf {
        self.0.join("service.der")
    }

    pub(crate) fn databasePath(&self) -> PathBuf {
        self.privateDirectory().join("monitor.sqlite3")
    }

    fn ensurePrivateDirectory(&self) -> anyhow::Result<()> {
        fs::create_dir_all(&self.0)?;
        let directory = self.privateDirectory();
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        self.checkPrivateDirectory()
    }

    pub(crate) fn checkPrivateDirectory(&self) -> anyhow::Result<()> {
        let directory = self.privateDirectory();
        let metadata = fs::symlink_metadata(&directory).context("No se pudo abrir el directorio privado")?;
        ensure!(metadata.is_dir(), "Se requiere un directorio privado real: {}", directory.display());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(metadata.permissions().mode() & 0o077 == 0,
                "El directorio privado debe tener permisos 0700: {}", directory.display());
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
struct Identity {
    #[serde(with = "serde_bytes")]
    certificate: Vec<u8>,
    #[serde(with = "serde_bytes")]
    key: Vec<u8>,
}

pub(crate) fn provisionIdentity(paths: &DataPaths) -> anyhow::Result<()> {
    paths.ensurePrivateDirectory()?;
    // La clave y el certificado se guardan juntos para poder reanudar una inicialización interrumpida.
    let identity = match fs::read(paths.identityPath()) {
        Ok(bytes) => rmp_serde::from_slice::<Identity>(&bytes)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let rcgen::CertifiedKey { cert, signing_key } = rcgen::generate_simple_self_signed(vec!["localhost".into()])?;
            let generated = Identity { certificate: cert.der().to_vec(), key: signing_key.serialize_der() };
            writeNewFile(&paths.identityPath(), &rmp_serde::to_vec(&generated)?, false)?;
            generated
        }
        Err(error) => return Err(error.into()),
    };
    match fs::read(paths.certificatePath()) {
        Ok(certificate) => ensure!(certificate == identity.certificate, "El certificado público no corresponde a la clave del servicio."),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            writeNewFile(&paths.certificatePath(), &identity.certificate, true)?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

fn writeNewFile(path: &Path, bytes: &[u8], public: bool) -> anyhow::Result<()> {
    let parent = path.parent().context("El archivo debe tener un directorio padre")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if public { 0o644 } else { 0o600 };
        temporary.as_file().set_permissions(fs::Permissions::from_mode(mode))?;
    }
    // En Windows se hereda la ACL del directorio donde se crea el archivo.
    #[cfg(not(unix))]
    let _ = public;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

fn readMessage<T: DeserializeOwned>(stream: &mut impl Read) -> anyhow::Result<T> {
    let mut header = [0; 4];
    stream.read_exact(&mut header)?;
    let length = u32::from_be_bytes(header) as usize;
    ensure!((1..=MAX_MESSAGE_BYTES).contains(&length), "Mensaje fuera del tamaño permitido.");
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes)?;
    Ok(rmp_serde::from_slice(&bytes)?)
}

fn writeMessage<T: Serialize>(stream: &mut impl Write, message: &T) -> anyhow::Result<()> {
    let bytes = rmp_serde::to_vec(message)?;
    ensure!(bytes.len() <= MAX_MESSAGE_BYTES, "Mensaje fuera del tamaño permitido.");
    stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
    stream.write_all(&bytes)?;
    stream.flush()?;
    Ok(())
}

#[cfg(feature = "desktop")]
#[derive(Clone)]
pub(crate) struct Client(DataPaths);

#[cfg(feature = "desktop")]
impl Client {
    pub(crate) fn new(root: &Path) -> Self {
        Self(DataPaths::new(root))
    }

    pub(crate) fn send(&self, request: &Request) -> Response {
        use crate::model::{ErrorKind, ServiceError};

        self.exchange(request).map_err(|error| ServiceError::new(
            ErrorKind::Unavailable,
            format!("No se pudo comunicar con el servicio local. {error}"),
        ))?
    }

    fn exchange(&self, request: &Request) -> anyhow::Result<Response> {
        let certificate = fs::read(self.0.certificatePath())
            .context("Falta el certificado del servicio en el directorio configurado.")?;
        exchangeWithCertificate(certificate, LOCAL_ADDRESS, request)
    }
}

#[cfg(any(test, feature = "desktop"))]
fn exchangeWithCertificate(certificate: Vec<u8>, address: SocketAddr, request: &Request) -> anyhow::Result<Response> {
    // El certificado de la instalación evita entregar credenciales a otro proceso local.
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(certificate))?;
    let tls = ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
    let socket = TcpStream::connect_timeout(&address, IO_TIMEOUT).context("Comprueba que monitor-service esté iniciado.")?;
    configureSocket(&socket)?;
    let connection = ClientConnection::new(Arc::new(tls), ServerName::try_from("localhost")?)?;
    let mut stream = StreamOwned::new(connection, socket);
    writeMessage(&mut stream, request)?;
    readMessage(&mut stream)
}

fn configureSocket(socket: &TcpStream) -> io::Result<()> {
    socket.set_read_timeout(Some(IO_TIMEOUT))?;
    socket.set_write_timeout(Some(IO_TIMEOUT))
}

fn serverConfig(paths: &DataPaths) -> anyhow::Result<Arc<ServerConfig>> {
    paths.checkPrivateDirectory()?;
    let bytes = fs::read(paths.identityPath()).context("Ejecuta primero monitor-service init.")?;
    let identity: Identity = rmp_serde::from_slice(&bytes)?;
    let config = ServerConfig::builder().with_no_client_auth().with_single_cert(
        vec![CertificateDer::from(identity.certificate)],
        PrivatePkcs8KeyDer::from(identity.key).into(),
    )?;
    Ok(Arc::new(config))
}

fn handleConnection(
    socket: TcpStream,
    tls: Arc<ServerConfig>,
    dispatch: &mut impl FnMut(Request) -> Response,
) -> anyhow::Result<()> {
    configureSocket(&socket)?;
    let mut stream = StreamOwned::new(ServerConnection::new(tls)?, socket);
    let request = readMessage(&mut stream)?;
    writeMessage(&mut stream, &dispatch(request))
}

pub(crate) fn serve(paths: &DataPaths, stopping: &AtomicBool, mut dispatch: impl FnMut(Request) -> Response) -> anyhow::Result<()> {
    let tls = serverConfig(paths)?;
    let listener = TcpListener::bind(LOCAL_ADDRESS).context("No se pudo abrir el puerto local 47638.")?;
    listener.set_nonblocking(true)?;
    while !stopping.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((socket, _)) => {
                // Algunas plataformas heredan el modo no bloqueante del socket que escucha.
                if socket.set_nonblocking(false).is_ok() {
                    let _ = handleConnection(socket, tls.clone(), &mut dispatch);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(25)),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Action, Reply};

    #[test]
    fn connectsUsingTheInstalledCertificate() -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let paths = DataPaths::new(folder.path());
        provisionIdentity(&paths)?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let address = listener.local_addr()?;
        let config = serverConfig(&paths)?;
        let server = std::thread::spawn(move || -> anyhow::Result<()> {
            let (socket, _) = listener.accept()?;
            handleConnection(socket, config, &mut |_| Ok(Reply::Saved))
        });
        let request = Request { token: None, action: Action::Logout };
        let reply = exchangeWithCertificate(fs::read(paths.certificatePath())?, address, &request)?;
        server.join().expect("El servidor de prueba debe terminar")?;
        assert!(matches!(reply, Ok(Reply::Saved)));
        Ok(())
    }
}
