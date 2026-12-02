use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use eframe::egui;

use super::capture::{self, CaptureEvent, CaptureJob, ScreenSource};
use crate::model::{Action, ErrorKind, Reply, Report, ReportSummary, Request, Response, ServiceError, Session};
use crate::transport::Client;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum CapturePhase {
    Stopped,
    Starting,
    Active,
    Pausing,
    Paused,
    Stopping,
}

impl CapturePhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => "Captura detenida",
            Self::Starting => "Abriendo pantalla",
            Self::Active => "Captura activa",
            Self::Pausing => "Pausando captura",
            Self::Paused => "Captura pausada",
            Self::Stopping => "Deteniendo captura",
        }
    }
}

enum Operation {
    Login,
    Logout,
    CreateUser,
    ListReports,
    OpenReport,
    GetImage,
    SaveDescription { report_id: i64 },
}

struct PendingRequest {
    operation: Operation,
    response: Receiver<Response>,
}

pub(super) struct Notice {
    pub text: String,
    pub is_error: bool,
}

pub(super) struct DesktopController {
    client: Client,
    pending: Option<PendingRequest>,
    capture: Option<CaptureJob>,
    pub session: Option<Session>,
    pub notice: Option<Notice>,
    pub sources: Vec<ScreenSource>,
    pub monitor: usize,
    pub interval_minutes: u32,
    pub phase: CapturePhase,
    pub last_capture: Option<String>,
    pub searched_reports: bool,
    pub reports: Vec<ReportSummary>,
    pub report: Option<Report>,
    pub description: String,
    pub selected_capture: usize,
    pub texture: Option<egui::TextureHandle>,
}

impl DesktopController {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            pending: None,
            capture: None,
            session: None,
            notice: None,
            sources: Vec::new(),
            monitor: 0,
            interval_minutes: 5,
            phase: CapturePhase::Stopped,
            last_capture: None,
            searched_reports: false,
            reports: Vec::new(),
            report: None,
            description: String::new(),
            selected_capture: 0,
            texture: None,
        }
    }

    pub fn isBusy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn hasCaptureJob(&self) -> bool {
        self.capture.is_some()
    }

    pub fn poll(&mut self, context: &egui::Context) {
        self.pollRequest(context);
        self.pollCapture(context);
    }

    pub fn signIn(&mut self, context: &egui::Context, username: &str, password: String) {
        self.sendRequest(context, Operation::Login, Action::Login { username: username.to_string(), password });
    }

    pub fn signOut(&mut self, context: &egui::Context) {
        self.sendRequest(context, Operation::Logout, Action::Logout);
        self.clearSession(context);
    }

    pub fn createUser(&mut self, context: &egui::Context, username: &str, password: String) {
        self.sendRequest(context, Operation::CreateUser, Action::CreateUser { username: username.to_string(), password });
    }

    pub fn reloadMonitors(&mut self) {
        match capture::listScreens() {
            Ok(sources) => {
                self.sources = sources;
                self.monitor = 0;
                self.notice = None;
                if self.sources.is_empty() {
                    self.showError("Conecta un monitor y actualiza la lista.");
                }
            }
            Err(error) => self.showError(format!("No se pudieron consultar los monitores. {error}")),
        }
    }

    pub fn startCapture(&mut self, context: &egui::Context) {
        let (Some(session), Some(source)) = (&self.session, self.sources.get(self.monitor)) else {
            return;
        };
        if self.capture.is_some() {
            return;
        }
        #[cfg(target_os = "macos")]
        if let Err(error) = capture::requestDesktopPermission() {
            self.showError(error.to_string());
            return;
        }
        let interval = Duration::from_secs(u64::from(self.interval_minutes.clamp(1, 240)) * 60);
        match CaptureJob::startCapture(context.clone(), source.clone(), interval, self.client.clone(), session.token.clone()) {
            Ok(job) => {
                self.capture = Some(job);
                self.notice = None;
                self.setCapturePhase(context, CapturePhase::Starting);
            }
            Err(error) => self.showError(format!("No se pudo iniciar la captura. {error}")),
        }
    }

    pub fn pauseCapture(&mut self, context: &egui::Context) {
        if let Some(job) = self.capture.as_mut() {
            job.cancelCapture();
            self.setCapturePhase(context, CapturePhase::Pausing);
        }
    }

    pub fn stopCapture(&mut self, context: &egui::Context) {
        if let Some(job) = self.capture.as_mut() {
            job.cancelCapture();
            self.setCapturePhase(context, CapturePhase::Stopping);
        } else {
            self.setCapturePhase(context, CapturePhase::Stopped);
        }
    }

    pub fn loadReports(&mut self, context: &egui::Context, date: &str) {
        self.reports.clear();
        self.clearReport();
        self.searched_reports = false;
        self.sendRequest(context, Operation::ListReports, Action::ListReports { date: date.to_string() });
    }

    pub fn openReport(&mut self, context: &egui::Context, report_id: i64) {
        self.clearReport();
        self.sendRequest(context, Operation::OpenReport, Action::OpenReport { report_id });
    }

    pub fn loadImage(&mut self, context: &egui::Context, index: usize) {
        let Some(capture) = self.report.as_ref().and_then(|report| report.captures.get(index)) else {
            return;
        };
        let capture_id = capture.id;
        self.selected_capture = index;
        self.texture = None;
        self.sendRequest(context, Operation::GetImage, Action::GetImage { capture_id });
    }

    pub fn saveDescription(&mut self, context: &egui::Context) {
        let Some(report) = &self.report else { return };
        let report_id = report.summary.id;
        let action = Action::UpdateReportDescription {
            report_id,
            revision: report.revision,
            description: self.description.clone(),
        };
        self.sendRequest(context, Operation::SaveDescription { report_id }, action);
    }

    fn sendRequest(&mut self, context: &egui::Context, operation: Operation, action: Action) {
        if self.pending.is_some() {
            return;
        }
        let request = Request { token: self.session.as_ref().map(|session| session.token.clone()), action };
        let client = self.client.clone();
        let context = context.clone();
        let (sender, response) = mpsc::channel();
        self.notice = None;
        // La espera por SQLite o por la verificación de contraseña ocurre fuera de la interfaz.
        match std::thread::Builder::new().name("solicitud-local".into()).spawn(move || {
            let _ = sender.send(client.send(&request));
            context.request_repaint();
        }) {
            Ok(_) => self.pending = Some(PendingRequest { operation, response }),
            Err(error) => self.showError(format!("No se pudo iniciar la operación. {error}")),
        }
    }

    fn pollRequest(&mut self, context: &egui::Context) {
        let Some(pending) = self.pending.take() else { return };
        let result = match pending.response.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                self.pending = Some(pending);
                return;
            }
            Err(TryRecvError::Disconnected) => Err(ServiceError::new(ErrorKind::Unavailable, "La operación se interrumpió.")),
        };
        match result {
            Ok(reply) => self.applyReply(context, pending.operation, reply),
            Err(error) => {
                if error.kind == ErrorKind::Unauthorized && !matches!(pending.operation, Operation::Login) {
                    self.clearSession(context);
                }
                self.showError(error.message);
            }
        }
    }

    fn applyReply(&mut self, context: &egui::Context, operation: Operation, reply: Reply) {
        match (operation, reply) {
            (Operation::Login, Reply::SignedIn(session)) => {
                self.session = Some(session);
                self.reloadMonitors();
            }
            (Operation::Logout, Reply::Saved) => {}
            (Operation::CreateUser, Reply::Saved) => self.showSuccess("Usuario creado."),
            (Operation::ListReports, Reply::Reports(reports)) => {
                let first_id = reports.first().map(|report| report.id);
                self.reports = reports;
                self.searched_reports = true;
                if let Some(id) = first_id {
                    self.openReport(context, id);
                }
            }
            (Operation::OpenReport, Reply::Report(report)) => {
                self.description.clone_from(&report.description);
                self.report = Some(report);
                self.loadImage(context, 0);
            }
            (Operation::GetImage, Reply::Image(jpeg)) => {
                match image::load_from_memory_with_format(&jpeg.0, image::ImageFormat::Jpeg) {
                    Ok(image) => {
                        let pixels = image.into_rgba8();
                        let size = [pixels.width() as usize, pixels.height() as usize];
                        let rgba = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_raw());
                        self.texture = Some(context.load_texture("captura", rgba, egui::TextureOptions::LINEAR));
                    }
                    Err(error) => self.showError(format!("No se pudo abrir la imagen. {error}")),
                }
            }
            (Operation::SaveDescription { report_id }, Reply::Saved) => {
                self.openReport(context, report_id);
            }
            _ => self.showError("El servicio devolvió una respuesta inesperada."),
        }
    }

    fn pollCapture(&mut self, context: &egui::Context) {
        while let Some(job) = &self.capture {
            match job.events.try_recv() {
                Ok(CaptureEvent::Started) => {
                    if self.phase == CapturePhase::Starting {
                        self.setCapturePhase(context, CapturePhase::Active);
                    }
                }
                Ok(CaptureEvent::Stored(time)) => self.last_capture = Some(time),
                Ok(CaptureEvent::Finished(result)) => {
                    self.capture = None;
                    let phase = if self.phase == CapturePhase::Pausing { CapturePhase::Paused } else { CapturePhase::Stopped };
                    self.setCapturePhase(context, phase);
                    if let Err(error) = result {
                        if capture::isSessionExpired(&error) {
                            self.clearSession(context);
                            // Una respuesta de la sesión anterior no debe volver a poblar la vista.
                            self.pending = None;
                        }
                        self.showError(error.to_string());
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.capture = None;
                    self.setCapturePhase(context, CapturePhase::Stopped);
                    self.showError("El proceso de captura se interrumpió.");
                }
            }
        }
    }

    fn setCapturePhase(&mut self, context: &egui::Context, phase: CapturePhase) {
        self.phase = phase;
        context.send_viewport_cmd(egui::ViewportCommand::Title(format!("Monitor de pantalla · {}", phase.label())));
    }

    fn clearSession(&mut self, context: &egui::Context) {
        self.stopCapture(context);
        self.session = None;
        self.last_capture = None;
        self.sources.clear();
        self.reports.clear();
        self.searched_reports = false;
        self.clearReport();
    }

    fn clearReport(&mut self) {
        self.report = None;
        self.description.clear();
        self.selected_capture = 0;
        self.texture = None;
    }

    fn showError(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice { text: message.into(), is_error: true });
    }

    fn showSuccess(&mut self, message: &str) {
        self.notice = Some(Notice { text: message.to_string(), is_error: false });
    }
}
