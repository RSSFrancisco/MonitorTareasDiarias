use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::Duration;

#[cfg(not(target_os = "macos"))]
use anyhow::Context;
use anyhow::{bail, ensure};
use chrono::Local;
use eframe::egui;
use image::{DynamicImage, RgbaImage, codecs::jpeg::JpegEncoder};
use xcap::Monitor;

use crate::model::{Action, Jpeg, MAX_IMAGE_BYTES, MAX_IMAGE_EDGE, Reply, Request, ServiceError};
use crate::transport::Client;

#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "macos")]
mod macos;

#[derive(Clone)]
pub(super) struct ScreenSource {
    pub label: String,
    source: ScreenSelection,
}

#[derive(Clone)]
enum ScreenSelection {
    Native(u32),
    #[cfg(target_os = "linux")]
    Wayland,
}

enum Screen {
    #[cfg(not(target_os = "macos"))]
    Native(Monitor),
    #[cfg(target_os = "macos")]
    Mac(macos::MacScreen),
    #[cfg(target_os = "linux")]
    Wayland(Box<wayland::WaylandScreen>),
}

pub(super) fn listScreens() -> anyhow::Result<Vec<ScreenSource>> {
    #[cfg(target_os = "linux")]
    if std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty())
    {
        return Ok(vec![ScreenSource { label: "Elegir pantalla en Wayland".into(), source: ScreenSelection::Wayland }]);
    }

    Monitor::all()?.into_iter().map(|monitor| {
        let id = monitor.id()?;
        let name = monitor.friendly_name().or_else(|_| monitor.name()).unwrap_or_default();
        let label = if name.trim().is_empty() { format!("Monitor {id}") } else { format!("{name} · {id}") };
        Ok(ScreenSource { label, source: ScreenSelection::Native(id) })
    }).collect()
}

#[cfg(target_os = "macos")]
pub(super) use macos::requestDesktopPermission;

fn openScreen(source: ScreenSelection, _cancellation: &Receiver<()>) -> anyhow::Result<Screen> {
    match source {
        #[cfg(target_os = "macos")]
        ScreenSelection::Native(id) => Ok(Screen::Mac(macos::MacScreen::open(id)?)),
        #[cfg(not(target_os = "macos"))]
        ScreenSelection::Native(id) => {
            let monitor = Monitor::all()?.into_iter()
                .find(|monitor| monitor.id().is_ok_and(|candidate| candidate == id))
                .context("El monitor seleccionado se desconectó.")?;
            Ok(Screen::Native(monitor))
        }
        #[cfg(target_os = "linux")]
        ScreenSelection::Wayland => Ok(Screen::Wayland(Box::new(wayland::WaylandScreen::open(_cancellation)?))),
    }
}

impl Screen {
    fn captureFrame(&self) -> anyhow::Result<RgbaImage> {
        match self {
            #[cfg(not(target_os = "macos"))]
            Self::Native(monitor) => Ok(monitor.capture_image()?),
            #[cfg(target_os = "macos")]
            Self::Mac(screen) => screen.captureFrame(),
            #[cfg(target_os = "linux")]
            Self::Wayland(screen) => screen.captureFrame(),
        }
    }
}

fn encodeCapture(frame: RgbaImage) -> anyhow::Result<Jpeg> {
    let mut frame = DynamicImage::ImageRgba8(frame);
    if frame.width() > MAX_IMAGE_EDGE || frame.height() > MAX_IMAGE_EDGE {
        frame = frame.resize(MAX_IMAGE_EDGE, MAX_IMAGE_EDGE, image::imageops::FilterType::Triangle);
    }
    let rgb = DynamicImage::ImageRgb8(frame.into_rgb8());
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 85).encode_image(&rgb)?;
    if bytes.len() > MAX_IMAGE_BYTES {
        bytes.clear();
        JpegEncoder::new_with_quality(&mut bytes, 60).encode_image(&rgb)?;
    }
    ensure!(bytes.len() <= MAX_IMAGE_BYTES, "La imagen excede el tamaño permitido.");
    Ok(Jpeg(bytes))
}

pub(super) enum CaptureEvent {
    Started,
    Stored(String),
    Finished(anyhow::Result<()>),
}

pub(super) struct CaptureJob {
    cancellation_sender: Option<Sender<()>>,
    pub events: Receiver<CaptureEvent>,
}

impl CaptureJob {
    pub(super) fn startCapture(
        context: egui::Context,
        source: ScreenSource,
        interval: Duration,
        client: Client,
        token: String,
    ) -> anyhow::Result<Self> {
        let (cancellation_sender, cancellation) = mpsc::channel();
        let (events_sender, events) = mpsc::channel();
        std::thread::Builder::new().name("captura".into()).spawn(move || {
            let notify = |event| {
                let _ = events_sender.send(event);
                context.request_repaint();
            };
            let capture = || {
                let screen = openScreen(source.source, &cancellation)?;
                if isCancelled(&cancellation) {
                    return Ok(());
                }
                notify(CaptureEvent::Started);
                // Se da tiempo a que la ventana muestre el indicador antes de la primera captura.
                if waitForCapture(&cancellation, Duration::from_millis(350)) {
                    loop {
                        let image = encodeCapture(screen.captureFrame()?)?;
                        if isCancelled(&cancellation) {
                            break;
                        }
                        let reply = client.send(&Request {
                            token: Some(token.clone()),
                            action: Action::SaveCapture { monitor: source.label.clone(), image },
                        });
                        match reply {
                            Ok(Reply::Saved) => notify(CaptureEvent::Stored(Local::now().format("%H:%M:%S").to_string())),
                            Err(error) => return Err(anyhow::Error::new(error)),
                            Ok(_) => bail!("Respuesta inesperada al guardar la captura."),
                        }
                        if !waitForCapture(&cancellation, interval) {
                            break;
                        }
                    }
                }
                Ok(())
            };
            let result = capture();
            notify(CaptureEvent::Finished(if isCancelled(&cancellation) { Ok(()) } else { result }));
        })?;
        Ok(Self { cancellation_sender: Some(cancellation_sender), events })
    }

    pub(super) fn cancelCapture(&mut self) {
        // Cerrar el canal interrumpe la espera entre capturas de inmediato.
        drop(self.cancellation_sender.take());
    }
}

fn isCancelled(cancellation: &Receiver<()>) -> bool {
    !matches!(cancellation.try_recv(), Err(TryRecvError::Empty))
}

fn waitForCapture(cancellation: &Receiver<()>, duration: Duration) -> bool {
    matches!(cancellation.recv_timeout(duration), Err(RecvTimeoutError::Timeout))
}

pub(super) fn isSessionExpired(error: &anyhow::Error) -> bool {
    error.downcast_ref::<ServiceError>().is_some_and(|error| error.kind == crate::model::ErrorKind::Unauthorized)
}
