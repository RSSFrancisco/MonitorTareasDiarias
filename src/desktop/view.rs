use chrono::{DateTime, Local};
use eframe::egui::{self, Color32, RichText, Stroke};

use super::controller::{CapturePhase, DesktopController, Notice};
use crate::model::{MAX_DESCRIPTION_CHARS, Report};

const BACKGROUND: Color32 = Color32::from_rgb(241, 245, 248);
const BORDER: Color32 = Color32::from_rgb(215, 225, 231);
const INK: Color32 = Color32::from_rgb(21, 40, 52);
const MUTED: Color32 = Color32::from_rgb(76, 99, 113);
const ACCENT: Color32 = Color32::from_rgb(0, 104, 103);
const ERROR_INK: Color32 = Color32::from_rgb(156, 36, 46);

pub(super) fn configureAppearance(context: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = BACKGROUND;
    visuals.override_text_color = Some(INK);
    visuals.selection.bg_fill = Color32::from_rgb(208, 234, 231);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    context.set_visuals(visuals);
    context.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(10.0, 10.0);
        style.spacing.button_padding = egui::vec2(12.0, 7.0);
        style.spacing.interact_size.y = 29.0;
    });
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Tab {
    Capture,
    Reports,
    Accounts,
}

pub(super) struct DesktopView {
    controller: DesktopController,
    tab: Tab,
    username: String,
    password: String,
    new_username: String,
    new_password: String,
    date: String,
}

impl DesktopView {
    pub(super) fn new(controller: DesktopController) -> Self {
        Self {
            controller,
            tab: Tab::Capture,
            username: String::new(),
            password: String::new(),
            new_username: String::new(),
            new_password: String::new(),
            date: Local::now().date_naive().to_string(),
        }
    }

    fn renderHeader(&mut self, context: &egui::Context) {
        let Some(session) = &self.controller.session else { return };
        let username = session.account.username.clone();
        let administrator = session.account.isAdministrator();
        egui::TopBottomPanel::top("encabezado")
            .frame(egui::Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1.0, BORDER)).inner_margin(egui::Margin::same(16)))
            .show(context, |ui| {
                let mut sign_out = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Monitor de pantalla").size(22.0).strong());
                    let phase = self.controller.phase;
                    let color = if phase == CapturePhase::Active { ACCENT } else { MUTED };
                    ui.label(RichText::new(phase.label()).strong().color(color));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        sign_out = ui.add_enabled(!self.controller.isBusy(), egui::Button::new("Cerrar sesión")).clicked();
                        ui.label(RichText::new(&username).small().color(MUTED));
                    });
                });
                if sign_out {
                    self.controller.signOut(context);
                    return;
                }

                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Capture, "Captura");
                    let going_to_reports = self.tab != Tab::Reports;
                    if ui.selectable_value(&mut self.tab, Tab::Reports, "Reportes").clicked()
                        && going_to_reports && !self.controller.isBusy()
                    {
                        self.controller.loadReports(context, &self.date);
                    }
                    if administrator {
                        ui.selectable_value(&mut self.tab, Tab::Accounts, "Usuarios");
                    }
                });
            });
    }

    fn renderLogin(&mut self, ui: &mut egui::Ui) {
        self.tab = Tab::Capture;
        self.new_username.clear();
        self.new_password.clear();
        ui.add_space(55.0);
        ui.vertical_centered(|ui| {
            ui.set_max_width(450.0);
            card().show(ui, |ui| {
                ui.set_width(385.0);
                ui.vertical(|ui| {
                    heading(ui, "Monitor de pantalla");
                    ui.label(RichText::new("Inicia sesión con tu cuenta del equipo.").color(MUTED));
                    ui.add_space(8.0);
                    let busy = self.controller.isBusy();
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.label("Usuario");
                        ui.add(egui::TextEdit::singleline(&mut self.username).desired_width(f32::INFINITY).char_limit(48));
                        ui.label("Contraseña");
                        let password = ui.add(egui::TextEdit::singleline(&mut self.password)
                            .desired_width(f32::INFINITY).password(true).char_limit(256));
                        let enter = password.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        if ui.add(primaryButton("Iniciar sesión")).clicked() || enter {
                            self.controller.signIn(ui.ctx(), &self.username, std::mem::take(&mut self.password));
                        }
                    });
                    if busy {
                        ui.spinner();
                    }
                    renderNotice(ui, self.controller.notice.as_ref());
                });
            });
        });
    }

    fn renderCapture(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Captura de pantalla");
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let has_job = self.controller.hasCaptureJob();
            ui.add_enabled_ui(!has_job, |ui| {
                ui.label(RichText::new("Pantalla").strong());
                ui.horizontal_wrapped(|ui| {
                    let label = self.controller.sources.get(self.controller.monitor)
                        .map(|source| source.label.as_str()).unwrap_or("Selecciona una pantalla");
                    egui::ComboBox::from_id_salt("pantalla").selected_text(label).width(250.0).show_ui(ui, |ui| {
                        for (index, source) in self.controller.sources.iter().enumerate() {
                            ui.selectable_value(&mut self.controller.monitor, index, &source.label);
                        }
                    });
                    if ui.button("Actualizar pantallas").clicked() {
                        self.controller.reloadMonitors();
                    }
                });
                ui.label(RichText::new("Intervalo entre capturas").strong());
                ui.add(egui::DragValue::new(&mut self.controller.interval_minutes).range(1..=240).suffix(" min"));
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                match self.controller.phase {
                    CapturePhase::Stopped | CapturePhase::Paused => {
                        let text = if self.controller.phase == CapturePhase::Paused { "Reanudar" } else { "Iniciar captura" };
                        if ui.add_enabled(!has_job && !self.controller.sources.is_empty(), primaryButton(text)).clicked() {
                            self.controller.startCapture(ui.ctx());
                        }
                    }
                    CapturePhase::Active => {
                        if ui.button("Pausar").clicked() {
                            self.controller.pauseCapture(ui.ctx());
                        }
                    }
                    _ => { ui.spinner(); }
                }
                if self.controller.phase != CapturePhase::Stopped
                    && self.controller.phase != CapturePhase::Stopping && ui.button("Detener").clicked()
                {
                    self.controller.stopCapture(ui.ctx());
                }
            });
            if let Some(time) = &self.controller.last_capture {
                ui.label(RichText::new(format!("Última captura guardada a las {time}")).color(MUTED));
            } else {
                ui.label(RichText::new("La primera imagen se guarda al iniciar la captura.").color(MUTED));
            }
        });
    }

    fn renderReports(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Reportes diarios");
        let busy = self.controller.isBusy();
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label("Fecha");
                ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.date).hint_text("AAAA-MM-DD")
                    .desired_width(116.0).char_limit(10));
                if ui.add_enabled(!busy, primaryButton("Consultar")).clicked() {
                    self.controller.loadReports(ui.ctx(), &self.date);
                }
                if busy {
                    ui.spinner();
                }
            });
            if self.controller.searched_reports && self.controller.reports.is_empty() {
                ui.label(RichText::new("No hay capturas para esa fecha.").color(MUTED));
            }
            if !self.controller.reports.is_empty() {
                let current = self.controller.report.as_ref().map(|report| report.summary.id);
                let mut selected = current;
                let label = self.controller.reports.iter().find(|report| Some(report.id) == current)
                    .map(|report| report.username.as_str()).unwrap_or("Selecciona un usuario");
                ui.add_enabled_ui(!busy, |ui| {
                    egui::ComboBox::from_id_salt("reporte").selected_text(label).width(220.0).show_ui(ui, |ui| {
                        for report in &self.controller.reports {
                            let label = format!("{} · {} capturas", report.username, report.capture_count);
                            ui.selectable_value(&mut selected, Some(report.id), label);
                        }
                    });
                });
                if selected != current && let Some(id) = selected {
                    self.controller.openReport(ui.ctx(), id);
                }
            }
        });

        let Some(report) = &self.controller.report else { return };
        let can_edit = self.controller.session.as_ref().is_some_and(|session| session.account.isAdministrator());
        let save = renderDescription(ui, report, &mut self.controller.description, can_edit, busy);
        let requested = renderGallery(ui, report, self.controller.texture.as_ref(), self.controller.selected_capture, busy);
        if save {
            self.controller.saveDescription(ui.ctx());
        } else if let Some(index) = requested {
            self.controller.loadImage(ui.ctx(), index);
        }
    }

    fn renderAccounts(&mut self, ui: &mut egui::Ui) {
        heading(ui, "Crear usuario");
        let busy = self.controller.isBusy();
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_enabled_ui(!busy, |ui| {
                ui.label("Usuario");
                ui.add(egui::TextEdit::singleline(&mut self.new_username).desired_width(305.0).char_limit(48));
                ui.label("Contraseña de al menos 12 caracteres");
                ui.add(egui::TextEdit::singleline(&mut self.new_password).desired_width(305.0).password(true).char_limit(256));
                if ui.add(primaryButton("Crear usuario")).clicked() {
                    self.controller.createUser(ui.ctx(), &self.new_username, std::mem::take(&mut self.new_password));
                }
            });
            if busy {
                ui.spinner();
            }
        });
    }
}

impl eframe::App for DesktopView {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.controller.poll(context);
        self.renderHeader(context);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BACKGROUND).inner_margin(egui::Margin::same(24)))
            .show(context, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    if self.controller.session.is_none() {
                        self.renderLogin(ui);
                        return;
                    }
                    renderNotice(ui, self.controller.notice.as_ref());
                    match self.tab {
                        Tab::Capture => self.renderCapture(ui),
                        Tab::Reports => self.renderReports(ui),
                        Tab::Accounts => self.renderAccounts(ui),
                    }
                });
            });
        if self.controller.hasCaptureJob() || self.controller.isBusy() {
            context.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

fn renderDescription(ui: &mut egui::Ui, report: &Report, draft: &mut String, can_edit: bool, busy: bool) -> bool {
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(format!("{} · {}", report.summary.username, report.summary.date)).color(MUTED));
        ui.label(RichText::new("Descripción del reporte").size(18.0).strong());
        let save = if can_edit {
            ui.add_enabled(!busy, egui::TextEdit::multiline(draft).desired_width(f32::INFINITY).desired_rows(3)
                .char_limit(MAX_DESCRIPTION_CHARS).hint_text("Escribe una descripción"));
            ui.add_enabled(!busy && *draft != report.description, primaryButton("Guardar descripción")).clicked()
        } else {
            let description = if report.description.is_empty() { "Sin descripción" } else { &report.description };
            ui.add(egui::Label::new(description).wrap().selectable(true));
            false
        };
        if let Some(edit) = &report.last_edit {
            let time = formatTimestamp(edit.edited_at, "%d/%m/%Y a las %H:%M");
            ui.label(RichText::new(format!("Editado por {} el {time}", edit.username)).small().color(MUTED));
        }
        save
    }).inner
}

fn renderGallery(
    ui: &mut egui::Ui,
    report: &Report,
    texture: Option<&egui::TextureHandle>,
    selected: usize,
    busy: bool,
) -> Option<usize> {
    let capture = report.captures.get(selected)?;
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(format!("Captura {} de {}", selected + 1, report.captures.len())).size(18.0).strong());
        let mut requested = None;
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!busy && selected > 0, egui::Button::new("Anterior")).clicked() {
                requested = selected.checked_sub(1);
            }
            if ui.add_enabled(!busy && selected + 1 < report.captures.len(), egui::Button::new("Siguiente")).clicked() {
                requested = Some(selected + 1);
            }
            ui.label(RichText::new(format!("{} · {}", formatTimestamp(capture.captured_at, "%H:%M:%S"), capture.monitor)).color(MUTED));
        });
        if let Some(image) = texture {
            ui.add(egui::Image::new(image).max_width(ui.available_width()).max_height(520.0));
        } else if busy {
            ui.spinner();
        }
        requested
    }).inner
}

fn formatTimestamp(milliseconds: i64, format: &str) -> String {
    DateTime::from_timestamp_millis(milliseconds)
        .map(|date| date.with_timezone(&Local).format(format).to_string())
        .unwrap_or_else(|| "Hora no disponible".into())
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(27.0).strong());
}

fn card() -> egui::Frame {
    egui::Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1.0, BORDER))
        .corner_radius(12).inner_margin(egui::Margin::same(20))
}

fn primaryButton(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(ACCENT)
}

fn renderNotice(ui: &mut egui::Ui, notice: Option<&Notice>) {
    if let Some(notice) = notice {
        let color = if notice.is_error { ERROR_INK } else { ACCENT };
        ui.add(egui::Label::new(RichText::new(&notice.text).color(color)).wrap());
    }
}
