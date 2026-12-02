use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use monitor_tareas_diarias::service::{defaultDataDirectory, runService};
use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

const SERVICE_NAME: &str = "MonitorTareasDiarias";

define_windows_service!(serviceEntry, serviceMain);

pub(super) fn registerDispatcher() -> anyhow::Result<()> {
    service_dispatcher::start(SERVICE_NAME, serviceEntry)?;
    Ok(())
}

fn serviceMain(_arguments: Vec<OsString>) {
    if let Err(error) = runWindowsService() {
        eprintln!("Error de MonitorTareasDiarias: {error:#}");
    }
}

fn runWindowsService() -> anyhow::Result<()> {
    let root = std::env::args_os().nth(2).map(PathBuf::from).unwrap_or_else(defaultDataDirectory);
    let stopping = Arc::new(AtomicBool::new(false));
    let control = stopping.clone();
    let status = service_control_handler::register(SERVICE_NAME, move |event| match event {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            control.store(true, Ordering::Relaxed);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    })?;
    status.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::ZERO,
        process_id: None,
    })?;
    let result = runService(&root, &stopping);
    status.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(u32::from(result.is_err())),
        checkpoint: 0,
        wait_hint: Duration::ZERO,
        process_id: None,
    })?;
    result
}
