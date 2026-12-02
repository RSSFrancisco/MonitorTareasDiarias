use anyhow::{Context, bail};
use image::RgbaImage;
use screencapturekit::screenshot_manager::{CGImageExt, SCScreenshotManager};
use screencapturekit::shareable_content::SCShareableContent;
use screencapturekit::stream::{configuration::SCStreamConfiguration, content_filter::SCContentFilter};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

pub(in crate::desktop) fn requestDesktopPermission() -> anyhow::Result<()> {
    // macOS decide si muestra el diálogo de permisos tras la acción del usuario.
    if unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() } {
        Ok(())
    } else {
        bail!("Autoriza la grabación de pantalla en Ajustes del Sistema y vuelve a abrir la aplicación.")
    }
}

pub(super) struct MacScreen {
    filter: SCContentFilter,
    configuration: SCStreamConfiguration,
}

impl MacScreen {
    pub(super) fn open(id: u32) -> anyhow::Result<Self> {
        let content = SCShareableContent::get().context("macOS no permitió consultar las pantallas disponibles.")?;
        let displays = content.displays();
        let display = displays.iter().find(|display| display.display_id() == id)
            .context("El monitor seleccionado se desconectó.")?;
        let filter = SCContentFilter::create().with_display(display).with_excluding_windows(&[]).build()?;
        let configuration = SCStreamConfiguration::new()
            .with_width(display.width())
            .with_height(display.height())
            .with_shows_cursor(false);
        Ok(Self { filter, configuration })
    }

    pub(super) fn captureFrame(&self) -> anyhow::Result<RgbaImage> {
        // ScreenCaptureKit toma una imagen individual en la pantalla autorizada.
        let image = SCScreenshotManager::capture_image(&self.filter, &self.configuration)?;
        RgbaImage::from_raw(u32::try_from(image.width())?, u32::try_from(image.height())?, image.rgba_data()?)
            .context("No se pudo ensamblar la imagen de macOS.")
    }
}
