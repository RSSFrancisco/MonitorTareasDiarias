use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use ashpd::desktop::{
    PersistMode, Session,
    screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
};
use async_io::Timer;
use futures_lite::future;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::AppSink;
use gstreamer_video::{VideoFrameExt, VideoFrameRef, VideoInfo};
use image::RgbaImage;

use super::isCancelled;

pub(super) struct WaylandScreen {
    pipeline: gst::Pipeline,
    sink: AppSink,
    session: Session<Screencast>,
    _remote: OwnedFd,
}

impl WaylandScreen {
    pub(super) fn open(cancellation: &Receiver<()>) -> anyhow::Result<Self> {
        gst::init()?;
        // El flujo mantiene un solo fotograma en memoria para las capturas programadas.
        let pipeline = gst::parse::launch(
            "pipewiresrc name=source keepalive-time=1000 ! videorate drop-only=true max-rate=2 ! \
             videoconvert ! video/x-raw,format=RGBA ! appsink name=capture max-buffers=1 drop=true sync=false",
        ).context("Wayland requiere PipeWire y los complementos de GStreamer.")?
            .downcast::<gst::Pipeline>().map_err(|_| anyhow::anyhow!("No se pudo crear el flujo de pantalla."))?;
        let source = pipeline.by_name("source").context("Falta la fuente PipeWire.")?;
        let sink = pipeline.by_name("capture").and_then(|element| element.downcast::<AppSink>().ok())
            .context("Falta el receptor de imágenes.")?;

        let (portal, session) = async_io::block_on(future::race(async {
            let portal = Screencast::new().await.context("El portal de captura de Wayland no está disponible.")?;
            let session = portal.create_session(Default::default()).await?;
            Ok((portal, session))
        }, waitForCancellation(cancellation)))?;

        let setup = async_io::block_on(future::race(openPortal(&portal, &session), waitForCancellation(cancellation)));
        let (remote, node, serial) = match setup {
            Ok(feed) => feed,
            Err(error) => {
                closePortal(&session);
                return Err(error);
            }
        };
        source.set_property("fd", remote.as_raw_fd());
        if let Some(serial) = serial.filter(|_| source.find_property("target-object").is_some()) {
            source.set_property("target-object", serial.to_string());
        } else {
            source.set_property("path", node.to_string());
        }
        let screen = Self { pipeline, sink, session, _remote: remote };
        screen.pipeline.set_state(gst::State::Playing)?;
        Ok(screen)
    }

    pub(super) fn captureFrame(&self) -> anyhow::Result<RgbaImage> {
        let sample = self.sink.try_pull_sample(gst::ClockTime::from_seconds(3))
            .context("No se recibió una imagen. Vuelve a autorizar la pantalla desde el portal.")?;
        let caps = sample.caps().context("El portal no devolvió el formato de imagen.")?;
        let info = VideoInfo::from_caps(caps)?;
        let buffer = sample.buffer().context("El portal devolvió un fotograma vacío.")?;
        let frame = VideoFrameRef::from_buffer_ref_readable(buffer, &info)?;
        let row_size = info.width() as usize * 4;
        let height = info.height() as usize;
        let stride = usize::try_from(frame.plane_stride()[0])?;
        let plane = frame.plane_data(0)?;
        ensure!(row_size > 0 && height > 0 && stride >= row_size && plane.len() >= stride.saturating_mul(height - 1).saturating_add(row_size),
            "El portal devolvió una imagen incompleta.");
        // PipeWire puede alinear cada fila con bytes adicionales que no pertenecen a la imagen.
        let mut pixels = Vec::with_capacity(row_size * height);
        for row in 0..height {
            let offset = row * stride;
            pixels.extend_from_slice(&plane[offset..offset + row_size]);
        }
        RgbaImage::from_raw(info.width(), info.height(), pixels).context("No se pudo ensamblar la imagen de Wayland.")
    }
}

impl Drop for WaylandScreen {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
        closePortal(&self.session);
    }
}

async fn openPortal(portal: &Screencast, session: &Session<Screencast>) -> anyhow::Result<(OwnedFd, u32, Option<u64>)> {
    portal.select_sources(session, SelectSourcesOptions::default()
        .set_sources(SourceType::MONITOR)
        .set_cursor_mode(CursorMode::HIDDEN)
        .set_multiple(false)
        .set_persist_mode(PersistMode::DoNot),
    ).await?.response()?;
    let response = portal.start(session, None, Default::default()).await?.response()
        .context("El usuario canceló o el portal rechazó el permiso de captura.")?;
    let selected = response.streams().first().context("No se seleccionó una pantalla.")?;
    let remote = portal.open_pipe_wire_remote(session, Default::default()).await?;
    Ok((remote, selected.pipe_wire_node_id(), selected.pipewire_serial()))
}

async fn waitForCancellation<T>(cancellation: &Receiver<()>) -> anyhow::Result<T> {
    let deadline = Instant::now() + Duration::from_secs(90);
    while !isCancelled(cancellation) && Instant::now() < deadline {
        Timer::after(Duration::from_millis(100)).await;
    }
    bail!("Terminó la espera del permiso de Wayland.")
}

fn closePortal(session: &Session<Screencast>) {
    async_io::block_on(future::race(async {
        let _ = session.close().await;
    }, async {
        Timer::after(Duration::from_secs(1)).await;
    }));
}
