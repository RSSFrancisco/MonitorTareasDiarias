#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;

use monitor_tareas_diarias::desktop::runDesktop;
use monitor_tareas_diarias::service::defaultDataDirectory;

fn main() -> eframe::Result<()> {
    let root = std::env::args_os().nth(1).map(PathBuf::from).unwrap_or_else(defaultDataDirectory);
    runDesktop(&root)
}
