use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{Context, ensure};
use chrono::{Local, NaiveDate, Utc};
use image::{ImageFormat, ImageReader};

use crate::auth::{Sessions, hashPassword, normalizeUsername, validatePassword, verifyPassword};
use crate::model::{
    Account, Action, ErrorKind, Jpeg, MAX_DESCRIPTION_CHARS, MAX_IMAGE_BYTES, MAX_IMAGE_EDGE,
    Reply, Request, Response, ServiceError,
};
use crate::storage::{EditOutcome, Store};
use crate::transport::{self, DataPaths};

pub fn defaultDataDirectory() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
            .join("MonitorTareasDiarias")
    }
    #[cfg(target_os = "macos")]
    {
        PathBuf::from("/Library/Application Support/MonitorTareasDiarias")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        PathBuf::from("/var/lib/monitor-tareas-diarias")
    }
}

pub fn initialize(root: &Path, username: &str, password: &str) -> anyhow::Result<()> {
    let username = normalizeUsername(username)?;
    validatePassword(password)?;
    let hash = hashPassword(password)?;
    let paths = DataPaths::new(root);
    transport::provisionIdentity(&paths)?;
    let store = Store::open(&paths.databasePath())?;
    ensure!(store.bootstrapAdministrator(&username, &hash)?, "La instalación ya tiene un administrador.");
    Ok(())
}

pub fn runService(root: &Path, stopping: &AtomicBool) -> anyhow::Result<()> {
    let paths = DataPaths::new(root);
    ensure!(paths.databasePath().is_file(), "Ejecuta primero monitor-service init en {}.", root.display());
    paths.checkPrivateDirectory()?;
    let mut controller = ServiceController::new(Store::open(&paths.databasePath())?)?;
    transport::serve(&paths, stopping, |request| controller.dispatch(request))
        .with_context(|| format!("Falló el servicio en {}", root.display()))
}

struct ServiceController {
    store: Store,
    sessions: Sessions,
    unknown_account_hash: String,
}

impl ServiceController {
    fn new(store: Store) -> anyhow::Result<Self> {
        Ok(Self {
            store,
            sessions: Sessions::default(),
            unknown_account_hash: hashPassword("cuenta-inexistente")?,
        })
    }

    fn dispatch(&mut self, request: Request) -> Response {
        match request.action {
            Action::Login { username, password } => self.signIn(&username, &password),
            action => {
                let token = request.token.as_deref().ok_or_else(ServiceError::unauthorized)?;
                let account = self.sessions.getAccount(token)?;
                self.handleAuthenticated(&account, token, action)
            }
        }
    }

    fn signIn(&mut self, username: &str, password: &str) -> Response {
        let invalid_credentials = || ServiceError::new(ErrorKind::Unauthorized, "Usuario o contraseña incorrectos.");
        let username = normalizeUsername(username).map_err(|_| invalid_credentials())?;
        validatePassword(password).map_err(|_| invalid_credentials())?;
        let account = self.store.findAccount(&username).map_err(storageError)?;
        // La verificación usa Argon2id incluso cuando la cuenta no existe.
        let hash = account.as_ref().map(|(_, hash)| hash).unwrap_or(&self.unknown_account_hash);
        if !verifyPassword(password, hash) {
            return Err(invalid_credentials());
        }
        let (account, _) = account.ok_or_else(invalid_credentials)?;
        Ok(Reply::SignedIn(self.sessions.startSession(account)?))
    }

    fn handleAuthenticated(&mut self, account: &Account, token: &str, action: Action) -> Response {
        match action {
            Action::Logout => {
                self.sessions.endSession(token);
                Ok(Reply::Saved)
            }
            Action::CreateUser { username, password } => self.createUser(account, &username, &password),
            Action::ListReports { date } => {
                let day = NaiveDate::parse_from_str(&date, "%Y-%m-%d")
                    .map_err(|_| ServiceError::invalidInput("La fecha debe tener formato AAAA-MM-DD."))?;
                Ok(Reply::Reports(self.store.listReports(account, &day.to_string()).map_err(storageError)?))
            }
            Action::OpenReport { report_id } => self.store.openReport(account, report_id)
                .map_err(storageError)?
                .map(Reply::Report)
                .ok_or_else(reportNotFound),
            Action::GetImage { capture_id } => self.store.readImage(account, capture_id)
                .map_err(storageError)?
                .map(|bytes| Reply::Image(Jpeg(bytes)))
                .ok_or_else(|| ServiceError::new(ErrorKind::NotFound, "La captura no está disponible.")),
            Action::SaveCapture { monitor, image } => self.saveCapture(account, &monitor, &image.0),
            Action::UpdateReportDescription { report_id, revision, description } => {
                self.updateReportDescription(account, report_id, revision, &description)
            }
            Action::Login { .. } => Err(ServiceError::invalidInput("Solicitud inválida.")),
        }
    }

    fn createUser(&self, account: &Account, username: &str, password: &str) -> Response {
        requireAdministrator(account)?;
        let username = normalizeUsername(username)?;
        validatePassword(password)?;
        let hash = hashPassword(password).map_err(|_| ServiceError::new(ErrorKind::Unavailable, "No se pudo proteger la contraseña."))?;
        if !self.store.createUser(&username, &hash).map_err(storageError)? {
            return Err(ServiceError::new(ErrorKind::Conflict, "Ese nombre de usuario ya existe."));
        }
        Ok(Reply::Saved)
    }

    fn saveCapture(&mut self, account: &Account, monitor: &str, jpeg: &[u8]) -> Response {
        if monitor.trim().is_empty() || monitor.len() > 512 || !(1..=MAX_IMAGE_BYTES).contains(&jpeg.len()) {
            return Err(ServiceError::invalidInput("La captura o el nombre del monitor exceden el tamaño permitido."));
        }
        let (width, height) = ImageReader::with_format(Cursor::new(jpeg), ImageFormat::Jpeg).into_dimensions()
            .map_err(|_| ServiceError::invalidInput("La captura debe ser una imagen JPEG válida."))?;
        if !(1..=MAX_IMAGE_EDGE).contains(&width) || !(1..=MAX_IMAGE_EDGE).contains(&height) {
            return Err(ServiceError::invalidInput("La captura excede la resolución permitida."));
        }
        let now = Local::now();
        self.store.saveCapture(account.id, &now.date_naive().to_string(), now.timestamp_millis(), monitor, jpeg)
            .map_err(storageError)?;
        Ok(Reply::Saved)
    }

    fn updateReportDescription(&mut self, account: &Account, report_id: i64, revision: i64, description: &str) -> Response {
        requireAdministrator(account)?;
        if description.chars().count() > MAX_DESCRIPTION_CHARS {
            return Err(ServiceError::invalidInput("La descripción admite hasta 4,000 caracteres."));
        }
        let result = self.store.updateReportDescription(report_id, revision, account.id, description, Utc::now().timestamp_millis())
            .map_err(storageError)?;
        match result {
            EditOutcome::Saved => Ok(Reply::Saved),
            EditOutcome::NotFound => Err(reportNotFound()),
            EditOutcome::Conflict => Err(ServiceError::new(
                ErrorKind::Conflict,
                "La descripción cambió. Abre el reporte de nuevo antes de guardar.",
            )),
        }
    }
}

fn requireAdministrator(account: &Account) -> Result<(), ServiceError> {
    if account.isAdministrator() {
        Ok(())
    } else {
        Err(ServiceError::new(ErrorKind::Forbidden, "Esta acción requiere una cuenta administradora."))
    }
}

fn reportNotFound() -> ServiceError {
    ServiceError::new(ErrorKind::NotFound, "El reporte no está disponible.")
}

fn storageError(error: rusqlite::Error) -> ServiceError {
    eprintln!("Error de SQLite: {error}");
    ServiceError::new(ErrorKind::Unavailable, "No se pudo completar la operación en SQLite.")
}

#[cfg(test)]
mod tests;
