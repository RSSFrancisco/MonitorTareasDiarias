use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::{bail, ensure};
use monitor_tareas_diarias::service::{defaultDataDirectory, initialize, runService};

#[cfg(windows)]
#[path = "monitor_service/windows.rs"]
mod windows;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let command = args.next().unwrap_or_else(|| "help".into());
    let root = args.next().map(PathBuf::from).unwrap_or_else(defaultDataDirectory);
    ensure!(args.next().is_none(), "Uso: monitor-service <init|run> [directorio]");
    match command.to_str() {
        Some("init") => initializeFromTerminal(&root),
        Some("run") => {
            println!("Iniciando el servicio local en {}", root.display());
            runService(&root, &AtomicBool::new(false))
        }
        #[cfg(windows)]
        Some("service") => windows::registerDispatcher(),
        Some("help" | "--help" | "-h") => {
            println!("Uso: monitor-service <init|run> [directorio]\n\n\
                init   Dar de alta al primer administrador\n\
                run    Iniciar el servicio local");
            Ok(())
        }
        _ => bail!("Comando inválido. Usa monitor-service --help."),
    }
}

fn initializeFromTerminal(root: &Path) -> anyhow::Result<()> {
    print!("Usuario administrador: ");
    io::stdout().flush()?;
    let mut username = String::new();
    io::stdin().read_line(&mut username)?;
    let password = rpassword::prompt_password("Contraseña (mínimo 12 caracteres): ")?;
    let confirmation = rpassword::prompt_password("Confirma la contraseña: ")?;
    ensure!(password == confirmation, "Las contraseñas deben coincidir.");
    initialize(root, &username, &password)?;
    println!("Administrador creado en {}", root.display());
    Ok(())
}
