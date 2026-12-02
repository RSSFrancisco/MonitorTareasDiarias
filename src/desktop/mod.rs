use std::path::Path;

use eframe::egui;

use crate::transport::Client;

mod capture;
mod controller;
mod view;

pub fn runDesktop(root: &Path) -> eframe::Result<()> {
    let client = Client::new(root);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 790.0])
            .with_min_inner_size([710.0, 590.0]),
        ..Default::default()
    };
    eframe::run_native("Monitor de pantalla", options, Box::new(move |creation| {
        view::configureAppearance(&creation.egui_ctx);
        Ok(Box::new(view::DesktopView::new(controller::DesktopController::new(client))))
    }))
}
