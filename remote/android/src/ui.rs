//! AMOLED mobile presentation. Remote authority remains in the laptop engine.
use super::*;

pub(super) const ACCENT: Color32 = Color32::from_rgb(183, 139, 255);
const MUTED: Color32 = Color32::from_rgb(173, 168, 183);
const GREEN: Color32 = Color32::from_rgb(74, 222, 111);
const BLUE: Color32 = Color32::from_rgb(78, 171, 255);
const RED: Color32 = Color32::from_rgb(255, 97, 112);
const YELLOW: Color32 = Color32::from_rgb(255, 195, 49);
pub(super) const MY_DEVICES: usize = 2;
pub(super) const ADD_LAPTOP: usize = 3;
pub(super) const ABOUT: usize = 6;
pub(super) const UPDATES: usize = 7;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Screen {
    Home,
    Schedule,
    History,
    Settings,
}

#[derive(Default)]
pub(super) struct PageTransition {
    page: Option<(Screen, usize)>,
    motion: Option<(f32, Instant)>,
}

impl PageTransition {
    fn position(&mut self, page: (Screen, usize), ctx: &egui::Context) -> (f32, f32) {
        if let Some(previous) = self.page.replace(page).filter(|old| *old != page) {
            let direction = if previous.0 == page.0 {
                if page.1 == 0 || (previous.1 == UPDATES && page.1 == ABOUT) { -1. } else { 1. }
            } else if (previous.0 as usize) < (page.0 as usize) {
                1.
            } else {
                -1.
            };
            self.motion = Some((direction, Instant::now()));
        }
        if let Some((direction, started)) = self.motion {
            let t = (started.elapsed().as_secs_f32() / 0.28).min(1.);
            if t < 1. {
                ctx.request_repaint();
                let remaining = (1. - t).powi(3);
                return (direction * remaining, 1. - remaining * 0.65);
            }
            self.motion = None;
        }
        (0., 1.)
    }
}

fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgb(19, 19, 23))
        .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(42, 40, 49)))
        .corner_radius(18)
        .inner_margin(16)
}

fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        content(ui);
    });
}

fn button(ui: &mut egui::Ui, text: &str, primary: bool) -> bool {
    ui.add(
        egui::Button::new(RichText::new(text).strong().color(if primary {
            Color32::BLACK
        } else {
            Color32::WHITE
        }))
        .fill(if primary {
            ACCENT
        } else {
            Color32::from_rgb(22, 20, 29)
        })
        .stroke(egui::Stroke::new(
            1.0_f32,
            if primary {
                ACCENT
            } else {
                Color32::from_gray(70)
            },
        ))
        .corner_radius(24)
        .min_size(Vec2::new(ui.available_width(), 48.)),
    )
    .clicked()
}

fn navigation_icon(ui: &egui::Ui, rect: egui::Rect, index: usize, color: Color32) {
    let p = ui.painter();
    let c = egui::pos2(rect.center().x, rect.top() + 16.);
    let stroke = egui::Stroke::new(1.7_f32, color);
    match index {
        0 => {
            p.add(egui::Shape::line(
                vec![
                    c + Vec2::new(-9., 0.),
                    c + Vec2::new(0., -8.),
                    c + Vec2::new(9., 0.),
                ],
                stroke,
            ));
            p.rect_stroke(
                egui::Rect::from_center_size(c + Vec2::new(0., 3.), Vec2::new(12., 11.)),
                1,
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        1 => {
            p.rect_stroke(
                egui::Rect::from_center_size(c, Vec2::splat(16.)),
                2,
                stroke,
                egui::StrokeKind::Inside,
            );
            p.line_segment([c + Vec2::new(-8., -3.), c + Vec2::new(8., -3.)], stroke);
            for x in [-4., 4.] {
                p.line_segment([c + Vec2::new(x, -10.), c + Vec2::new(x, -5.)], stroke);
            }
        }
        2 => {
            p.circle_stroke(c, 8., stroke);
            p.add(egui::Shape::line(
                vec![c + Vec2::new(0., -5.), c, c + Vec2::new(4., 2.)],
                stroke,
            ));
        }
        _ => {
            p.circle_stroke(c, 6., stroke);
            p.circle_stroke(c, 2., stroke);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.;
                let v = Vec2::new(a.cos(), a.sin());
                p.line_segment([c + v * 6., c + v * 10.], stroke);
            }
        }
    }
}

fn battery_card(ui: &mut egui::Ui, reading: &Value, last_report: Option<u64>) {
    let percent = reading["percent"]
        .as_u64()
        .filter(|percent| *percent <= 100);
    let charging = reading["charging"].as_bool();
    let plugged_in = reading["plugged_in"].as_bool();
    card_frame()
        .inner_margin(egui::Margin::symmetric(13, 9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                battery_icon(ui, percent);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5., 4.);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Laptop battery").strong());
                        ui.label(percent.map_or_else(
                            || "Level unavailable".into(),
                            |percent| format!("{percent}%"),
                        ));
                    });
                    ui.horizontal_wrapped(|ui| {
                        plug_icon(
                            ui,
                            if plugged_in == Some(true) {
                                GREEN
                            } else {
                                MUTED
                            },
                        );
                        ui.small(match plugged_in {
                            Some(true) => "Plugged in",
                            Some(false) => "Unplugged",
                            None => "Charger status unknown",
                        });
                        ui.label(
                            RichText::new(match charging {
                                Some(true) => "Charging",
                                Some(false) => "Not charging",
                                None => "Charging status unknown",
                            })
                            .small()
                            .color(if charging == Some(true) { GREEN } else { MUTED }),
                        );
                    });
                    if let Some(reported) = last_report {
                        ui.small(format!(
                            "Last reported {} ago",
                            dur(now().saturating_sub(reported))
                        ));
                    }
                });
            });
        });
}

fn plug_icon(ui: &mut egui::Ui, color: Color32) {
    let (icon, _) = ui.allocate_exact_size(Vec2::new(16., 16.), egui::Sense::hover());
    let c = icon.center();
    let painter = ui.painter();
    let stroke = egui::Stroke::new(1.5, color);
    painter.rect_stroke(
        egui::Rect::from_center_size(c, Vec2::new(10., 7.)),
        2,
        stroke,
        egui::StrokeKind::Inside,
    );
    for x in [-3., 3.] {
        painter.line_segment([c + Vec2::new(x, -7.), c + Vec2::new(x, -3.)], stroke);
    }
    painter.line_segment([c + Vec2::new(0., 3.), c + Vec2::new(0., 7.)], stroke);
}

fn battery_icon(ui: &mut egui::Ui, percent: Option<u64>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(58., 26.), egui::Sense::hover());
    let painter = ui.painter();
    let origin = rect.left_top();
    painter.rect_stroke(
        egui::Rect::from_min_size(origin + Vec2::new(0., 2.), Vec2::new(54., 22.)),
        4,
        egui::Stroke::new(1.5, MUTED),
        egui::StrokeKind::Inside,
    );
    painter.rect_filled(
        egui::Rect::from_min_size(origin + Vec2::new(54., 9.), Vec2::new(4., 8.)),
        1,
        MUTED,
    );
    let level = percent.unwrap_or(0) as f32 / 25.;
    let fill = if percent.is_some_and(|value| value <= 20) {
        RED
    } else {
        ACCENT
    };
    for bar in 0..4 {
        let segment = egui::Rect::from_min_size(
            origin + Vec2::new(4. + bar as f32 * 12., 6.),
            Vec2::new(10., 14.),
        );
        painter.rect_filled(segment, 2, Color32::from_rgb(56, 51, 65));
        let charge = (level - bar as f32).clamp(0., 1.);
        if charge > 0. {
            let clip = egui::Rect::from_min_size(
                segment.min,
                Vec2::new(segment.width() * charge, segment.height()),
            );
            painter.with_clip_rect(clip).rect_filled(segment, 2, fill);
        }
    }
}

fn clock12(value: &str) -> String {
    let Some((h, m)) = value.split_once(':') else {
        return value.to_owned();
    };
    let Ok(h) = h.parse::<u32>() else {
        return value.to_owned();
    };
    format!(
        "{:02}:{m} {}",
        if h % 12 == 0 { 12 } else { h % 12 },
        if h >= 12 { "PM" } else { "AM" }
    )
}

fn modal(id: &str) -> egui::Modal {
    egui::Modal::new(egui::Id::new(id)).frame(
        egui::Frame::new()
            .fill(Color32::from_rgb(29, 25, 36))
            .corner_radius(28)
            .inner_margin(24)
            .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(66, 53, 83))),
    )
}

fn next_time(ui: &mut egui::Ui, label: &str, value: Option<&str>) {
    card(ui, |ui| {
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.colored_label(ACCENT, label);
            if let Some(value) = value {
                if let Some((date, time)) = value.split_once(',') {
                    ui.heading(time.trim());
                    ui.small(date);
                } else {
                    ui.label(value);
                }
            } else {
                ui.label(RichText::new("Not scheduled").size(15.));
            }
        });
    });
}

// Draw the reference artwork as vectors so icons are crisp at every phone density.
fn hero(ui: &mut egui::Ui, kind: &str, color: Color32) {
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 140.), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    if kind != "pair" {
        for (r, alpha) in [(58., 10), (55., 18), (52., 28)] {
            p.circle_stroke(
                c,
                r,
                egui::Stroke::new(7.0_f32, color.gamma_multiply(alpha as f32 / 255.)),
            );
        }
        p.circle_stroke(c, 49., egui::Stroke::new(3.0_f32, color));
    }
    if kind == "sleep" {
        p.circle_filled(c, 25., color);
        p.circle_filled(c + Vec2::new(12., -10.), 23., Color32::BLACK);
    } else if kind == "conflict" {
        let points = vec![
            c + Vec2::new(0., -29.),
            c + Vec2::new(30., 24.),
            c + Vec2::new(-30., 24.),
        ];
        p.add(egui::Shape::closed_line(
            points,
            egui::Stroke::new(3.0_f32, color),
        ));
        p.text(
            c,
            egui::Align2::CENTER_CENTER,
            "!",
            egui::FontId::proportional(35.),
            color,
        );
    } else {
        let scale = if kind == "pair" { 1.5 } else { 1. };
        let screen =
            egui::Rect::from_center_size(c - Vec2::new(0., 5.), Vec2::new(57., 37.) * scale);
        p.rect_stroke(
            screen,
            3.,
            egui::Stroke::new(3.0_f32, color),
            egui::StrokeKind::Inside,
        );
        p.line_segment(
            [
                c + Vec2::new(-38., 22.) * scale,
                c + Vec2::new(38., 22.) * scale,
            ],
            egui::Stroke::new(4.0_f32, color),
        );
        if kind == "pair" {
            for y in 0..5 {
                for x in 0..5 {
                    if (x * y + x + y) % 3 != 1 {
                        p.rect_filled(
                            egui::Rect::from_min_size(
                                c + Vec2::new(x as f32 * 5. - 12., y as f32 * 5. - 19.),
                                Vec2::splat(4.),
                            ),
                            0,
                            color,
                        );
                    }
                }
            }
        } else if kind == "awake" {
            let badge = c + Vec2::new(34., 36.);
            p.circle_filled(badge, 13., color);
            p.add(egui::Shape::line(
                vec![
                    badge + Vec2::new(-6., 0.),
                    badge + Vec2::new(-1., 5.),
                    badge + Vec2::new(7., -5.),
                ],
                egui::Stroke::new(3.0_f32, Color32::BLACK),
            ));
        } else if kind == "offline" || kind == "approval" {
            p.text(
                c - Vec2::new(0., 5.),
                egui::Align2::CENTER_CENTER,
                if kind == "offline" { "×" } else { "!" },
                egui::FontId::proportional(27.),
                color,
            );
        }
    }
}

impl Mobile {
    fn online(&self) -> bool {
        self.last_ok.is_some_and(|t| t.elapsed() < ONLINE_WINDOW)
    }

    fn edit_schedule(&mut self, immediate: bool) {
        self.draft_backup = Some(self.form_value());
        self.schedule_enabled = self.state["status"] != "paused";
        self.repeat_enabled = self.days.iter().any(|v| *v);
        self.now = immediate;
        if immediate {
            self.sleep_sheet = true;
            self.sleep_sheet_drag = 0.;
        } else {
            self.screen = Screen::Schedule;
        }
    }

    /// Handles the Android back gesture/button. Returns false when nothing is left to
    /// close, so the caller can send the app to the background.
    pub(super) fn handle_back(&mut self) -> bool {
        if self.confirm.is_some() {
            self.confirm = None;
            return true;
        }
        if self.details_open {
            self.details_open = false;
            return true;
        }
        if self.sleep_sheet {
            self.cancel_edit();
            return true;
        }
        match self.screen {
            Screen::Home => false,
            Screen::Schedule => {
                self.cancel_edit();
                true
            }
            Screen::History => {
                self.screen = Screen::Home;
                true
            }
            Screen::Settings => {
                if self.settings_section == UPDATES {
                    self.settings_section = ABOUT;
                } else if self.settings_section == ADD_LAPTOP {
                    self.error.clear();
                    self.settings_section = MY_DEVICES;
                } else if self.settings_section != 0 {
                    self.settings_section = 0;
                } else {
                    self.screen = Screen::Home;
                }
                true
            }
        }
    }

    fn cancel_edit(&mut self) {
        self.sleep_sheet = false;
        if let Some(f) = self.draft_backup.take() {
            self.sh = f["sh"].as_i64().unwrap_or(11) as i32;
            self.sm = f["sm"].as_i64().unwrap_or(0) as i32;
            self.wh = f["wh"].as_i64().unwrap_or(7) as i32;
            self.wm = f["wm"].as_i64().unwrap_or(0) as i32;
            self.sp = f["sp"].as_bool().unwrap_or(true);
            self.wp = f["wp"].as_bool().unwrap_or(false);
            self.now = f["now"].as_bool().unwrap_or(false);
            for (i, d) in self.days.iter_mut().enumerate() {
                *d = f["days"][i].as_bool().unwrap_or(false);
            }
        }
        self.screen = Screen::Home;
    }

    pub(super) fn render(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("app_header")
            .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(16))
            .show(ctx, |ui| {
                let title = match self.screen {
                    Screen::Home => "RTC-SLEEPER",
                    Screen::Schedule => "Set Sleep Schedule",
                    Screen::History => "Sleep History",
                    Screen::Settings if self.settings_section == MY_DEVICES => "My Devices",
                    Screen::Settings if self.settings_section == ADD_LAPTOP => "Add Laptop",
                    Screen::Settings if self.settings_section == ABOUT => "About",
                    Screen::Settings if self.settings_section == UPDATES => "Updates",
                    Screen::Settings => "Settings",
                };
                ui.label(RichText::new(title).size(21.).strong());
                if let Some(session) = &self.session {
                    if matches!(
                        self.screen,
                        Screen::Home | Screen::Schedule | Screen::History
                    ) {
                        ui.small(format!("Laptop · {}:{}", session.ip, session.port));
                    }
                }
            });
        let tabs = [
            (Screen::Home, "Home", 0),
            (Screen::Schedule, "Schedule", 1),
            (Screen::History, "History", 2),
            (Screen::Settings, "Settings", 3),
        ];
        let tabs = if self.session.is_some() {
            &tabs[..]
        } else {
            &[(Screen::Home, "Home", 0), (Screen::Settings, "Settings", 3)]
        };
        egui::TopBottomPanel::bottom("navigation")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(10, 9, 14))
                    .inner_margin(6),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                ui.columns(tabs.len(), |cols| {
                    for (ui, &(screen, label, icon)) in cols.iter_mut().zip(tabs) {
                        let selected = self.screen == screen;
                        let (rect, response) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 52.),
                            egui::Sense::click(),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel, true, selected, label,
                            )
                        });
                        if selected || response.hovered() || response.has_focus() {
                            ui.painter().rect_filled(rect, 16, Color32::from_rgb(40, 27, 60));
                        }
                        let color = if selected { ACCENT } else { MUTED };
                        navigation_icon(ui, rect, icon, color);
                        ui.painter().text(
                            egui::pos2(rect.center().x, rect.top() + 30.),
                            egui::Align2::CENTER_TOP,
                            label,
                            egui::FontId::proportional(13.),
                            color,
                        );
                        if response.clicked() {
                            if selected {
                                if screen == Screen::Settings {
                                    self.settings_section = 0;
                                }
                                continue;
                            }
                            if self.screen == Screen::Schedule {
                                self.cancel_edit();
                            }
                            if screen == Screen::Schedule {
                                self.edit_schedule(false);
                            } else {
                                self.screen = screen;
                                self.settings_section = 0;
                            }
                        }
                    }
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(16))
            .show(ctx, |ui| {
                let section = if self.screen == Screen::Settings { self.settings_section } else { 0 };
                let (offset, opacity) = self.page_transition.position((self.screen, section), ctx);
                let page = ui.available_rect_before_wrap();
                let mut content = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(page.translate(Vec2::new(offset * page.width() * 0.4, 0.))),
                );
                content.set_opacity(opacity);
                egui::ScrollArea::vertical()
                    .id_salt((
                        self.screen as usize,
                        section,
                        self.session.as_ref().map(|s| (s.ip, s.port)),
                    ))
                    .show(&mut content, |ui| {
                        ui.set_max_width(ui.available_width().min(560.));
                        if self.demo {
                            ui.colored_label(YELLOW, "TEST MODE · Simulated laptop");
                        }
                        if self.busy {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Connecting…");
                            });
                        }
                        if self.screen == Screen::Home && self.session.is_some() && button(ui, "My Devices", false) {
                            self.screen = Screen::Settings;
                            self.settings_section = MY_DEVICES;
                            return;
                        }
                        if self.adding_laptop() {
                            if !self.error.is_empty() {
                                ui.colored_label(RED, &self.error);
                            }
                        } else {
                            self.warnings_ui(ui);
                        }
                        match self.screen {
                            Screen::Home if self.session.is_none() => self.connect_ui(ui),
                            Screen::Home => self.home_ui(ui),
                            Screen::Schedule => self.schedule_ui(ui),
                            Screen::History => self.history_ui(ui),
                            Screen::Settings => self.preferences_ui(ui),
                        }
                        ui.add_space(16.);
                    });
            });
        self.sleep_now_sheet(ctx);
        self.confirmation_ui(ctx);
        if self.details_open {
            let response=modal("status_details").show(ctx,|ui| {
                ui.set_max_width((ctx.content_rect().width()-72.).min(320.));ui.heading("Connection & RTC Details");
                if let Some(s)=&self.session {ui.label(format!("Device ID: {}",device_id(s)));}
                ui.label(format!("Scheduler: {}",schedule_label(self.state["status"].as_str().unwrap_or("Unknown"))));
                ui.label(format!("Expected alarm: {}",self.state["expected_alarm"]));
                ui.label(format!("Last observed alarm: {}",self.state["actual_alarm"]));
                if let Some(t)=self.data_epoch {ui.label(format!("Last confirmed: {} ago (Unix {t})",dur(now().saturating_sub(t))));}
                if !self.error.is_empty() {ui.label(&self.error);}
                if let Some(m)=self.state["message"].as_str() {ui.label(m);}
                ui.label("Approve or unblock this phone in Settings > Remote Control on your laptop. RTC conflicts and scheduler service problems must be resolved on the laptop.");
                if button(ui,"Close",true) {self.details_open=false;}
            });
            if response.should_close() {
                self.details_open = false;
            }
        }
    }

    fn sleep_now_sheet(&mut self, ctx: &egui::Context) {
        let visible = self.sleep_sheet && self.confirm.is_none();
        let id = egui::Id::new("sleep_now_sheet");
        let progress = ctx.animate_bool_with_time(id.with("slide"), visible, 0.24);
        if progress == 0. || self.confirm.is_some() {
            return;
        }
        let bounds = ctx.content_rect();
        let width = bounds.width().min(480.);
        let slide = 1. - (1. - progress).powi(3);
        let area = egui::Modal::default_area(id)
            .anchor(
                egui::Align2::CENTER_BOTTOM,
                Vec2::new(0., self.sleep_sheet_drag + (1. - slide) * 320.),
            )
            .default_width(width)
            .constrain(false)
            .fade_in(false);
        let response = egui::Modal::new(id)
            .area(area)
            .backdrop_color(Color32::from_black_alpha((100. * slide) as u8))
            .frame(egui::Frame::new()
                .fill(Color32::from_rgb(29, 25, 36))
                .corner_radius(egui::CornerRadius { nw: 26, ne: 26, sw: 0, se: 0 })
                .inner_margin(20))
            .show(ctx, |ui| {
                ui.set_width(width - 40.);
                let (handle, drag) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 16.),
                    egui::Sense::drag(),
                );
                ui.painter().rect_filled(
                    egui::Rect::from_center_size(handle.center(), Vec2::new(40., 4.)),
                    2,
                    MUTED,
                );
                if let Some(delta) = drag.total_drag_delta() {
                    self.sleep_sheet_drag = delta.y.max(0.);
                }
                if drag.drag_stopped() {
                    if self.sleep_sheet_drag >= 64. {
                        self.cancel_edit();
                    } else {
                        self.sleep_sheet_drag = 0.;
                    }
                }
                egui::ScrollArea::vertical().max_height(bounds.height() * 0.75).show(ui, |ui| {
                    ui.heading("Sleep Now");
                    time_fields(ui, "Wake Time", &mut self.wh, &mut self.wm, &mut self.wp);
                    ui.add_enabled_ui(visible && self.online() && !self.busy, |ui| {
                        if button(ui, "Continue", true) {
                            let payload = self.configuration();
                            if let Err(error) = validate_operation("schedule", &payload) {
                                self.error = error.to_string();
                            } else {
                                self.confirm = Some(("schedule".into(), payload));
                            }
                        }
                        if button(ui, "Sleep Without Wake Time", false) {
                            self.confirm = Some(("sleep-now".into(), json!({})));
                        }
                    });
                    if !self.online() {
                        ui.small("Connect to the laptop to continue.");
                    }
                    if button(ui, "Cancel Editing", false) {
                        self.cancel_edit();
                    }
                });
            });
        if visible && response.should_close() {
            self.cancel_edit();
        }
    }

    fn connect_ui(&mut self, ui: &mut egui::Ui) {
        if !self.adding_laptop() {
            ui.vertical_centered(|ui| {
                ui.add_space(12.);
                ui.heading("Connect Laptop");
                ui.label("Link your laptop to control sleep\nand wake using RTC.");
                hero(ui, "pair", ACCENT);
            });
            card(ui, |ui| {
                for (n, t) in [
                    ("1", "Sign in to Tailscale"),
                    ("2", "Scan the QR code from your laptop"),
                    ("3", "Approve the connection on your laptop"),
                ] {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(ACCENT, n);
                        ui.label(t);
                    });
                }
            });
        }
        let phase = network_phase(self.network["BackendState"].as_str().unwrap_or("Starting"));
        if phase != NetworkPhase::Running {
            if button(
                ui,
                if self.node.is_none() {
                    "Connect Private Network"
                } else {
                    "Sign in to Tailscale"
                },
                false,
            ) {
                self.screen = Screen::Settings;
                self.settings_section = 1;
            }
        } else {
            ui.colored_label(GREEN, "Tailscale connected");
        }
        if button(ui, "Scan QR Code", true) {
            self.adapter("scanQr");
        }
        if button(ui, "Alternative Methods", false) {
            self.alternative_pairing = !self.alternative_pairing;
        }
        if self.alternative_pairing {
            card(ui, |ui| {
                ui.label("On your laptop: Settings > Remote Control > Show QR / pairing phrase.");
                if button(ui, "Enter Pairing Phrase", false) {
                    self.adapter("enterPhrase");
                }
                ui.add(
                    egui::TextEdit::multiline(&mut self.phrase)
                        .hint_text("Paste pairing phrase or QR link")
                        .desired_width(f32::INFINITY)
                        .desired_rows(4),
                );
            });
        }
        if !self.phrase.is_empty() && !self.busy && button(ui, "Pair Laptop", true) {
            self.pair();
        }
        ui.small("After pairing, approve this phone on the laptop. If the code is invalid or expired, generate a new one there.");
    }

    fn adapter(&mut self, method: &str) {
        if let Err(e) = java_string(method, None) {
            self.error = e.to_string();
        }
    }

    fn home_ui(&mut self, ui: &mut egui::Ui) {
        let online = self.online();
        let heard = self.last_ok.is_some() || self.from_saved;
        if !heard && !self.probed && self.error.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(50.);
                ui.add(egui::Spinner::new().size(56.).color(ACCENT));
                ui.heading("Connecting…");
                ui.label("Checking your laptop connection…");
            });
            return;
        }
        let asleep = sleeping_until(&self.state, online, now()).is_some();
        let approval = self.error.contains("laptop approval")
            || self.error.contains("device access is blocked");
        let (heading, detail) = presence(&self.state, online, heard, now());
        let kind = if approval {
            "approval"
        } else if asleep {
            "sleep"
        } else if online {
            "awake"
        } else {
            "offline"
        };
        let color = if approval {
            ACCENT
        } else if asleep {
            BLUE
        } else if online {
            GREEN
        } else {
            RED
        };
        ui.vertical_centered(|ui| {
            hero(ui, kind, color);
            ui.heading(if approval {
                "Awaiting Approval / Access Blocked"
            } else {
                &heading
            });
            ui.colored_label(
                color,
                if online {
                    match self.last_route {
                        Some(Route::Lan) => "Online · Local Wi-Fi",
                        Some(Route::Tailscale) => "Online · Tailscale",
                        _ => "Online · Connected",
                    }
                } else if !self.probed && self.background.running() {
                    "Checking connection…"
                } else if asleep {
                    "Suspended · Offline (last confirmed schedule)"
                } else {
                    "Offline · Status unconfirmed"
                },
            );
        });
        if let Some(reading) = self.state.get("battery").filter(|reading| reading.is_object()) {
            let last_report = if online && !self.from_saved { None } else { self.data_epoch };
            battery_card(ui, reading, last_report);
        } else {
            ui.add_space(10.);
        }
        if asleep {
            card(ui, |ui| {
                ui.label("Scheduled Wake");
                ui.heading(self.state["next_wake_text"].as_str().unwrap_or("Unknown"));
                if let Some(w) = self.state["next_wake"].as_u64() {
                    ui.label(format!("In {}", dur(w.saturating_sub(now()))));
                }
            });
            card(ui, |ui| {
                ui.label("Wake Method");
                ui.label("RTC (Hardware)");
                ui.small("The phone cannot confirm live laptop status while it is unreachable. The last confirmed RTC alarm controls scheduled wake.");
            });
        } else {
            let without_wake = self.state["without_wake"] == true;
            ui.columns(2, |cols| {
                next_time(
                    &mut cols[0],
                    "Next Sleep",
                    self.state["next_sleep_text"].as_str().or(without_wake.then_some("Sleep Now")),
                );
                next_time(
                    &mut cols[1],
                    "Next Wake",
                    if without_wake { Some("Manual wake") } else { self.state["next_wake_text"].as_str() },
                );
            });
            ui.add_enabled_ui(online && !self.busy, |ui| {
                if button(ui, "Sleep Now", true) {
                    self.edit_schedule(true);
                }
            });
            ui.columns(2, |cols| {
                for col in cols.iter_mut() {
                    col.spacing_mut().button_padding.x = 8.;
                }
                let paused = self.state["status"] == "paused";
                let cancel_sleep = without_wake;
                cols[0].add_enabled_ui(
                    online && !self.busy && self.state["status"] != "idle",
                    |ui| {
                        let (label, operation) = if cancel_sleep {
                            ("Cancel Sleep", "cancel")
                        } else if paused {
                            ("Resume", "resume")
                        } else {
                            ("Pause Schedule", "pause")
                        };
                        if button(ui, label, false) {
                            self.confirm = Some((operation.into(), json!({})));
                        }
                    },
                );
                if button(&mut cols[1], "Set Schedule", false) {
                    self.edit_schedule(false);
                }
            });
        }
        card(ui, |ui| {
            ui.label(
                RichText::new(schedule_label(
                    self.state["status"]
                        .as_str()
                        .unwrap_or("No confirmed schedule"),
                ))
                .strong(),
            );
            if let Some(c) = self.state["config"].as_object() {
                ui.label(format!(
                    "{} to {}",
                    clock12(
                        c.get("sleep_time")
                            .and_then(Value::as_str)
                            .unwrap_or("Unknown")
                    ),
                    clock12(
                        c.get("wake_time")
                            .and_then(Value::as_str)
                            .unwrap_or("Unknown")
                    )
                ));
                if let Some(days) = c.get("days").and_then(Value::as_array) {
                    let labels = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
                    let selected: Vec<_> = days
                        .iter()
                        .filter_map(|d| d.as_u64().and_then(|i| labels.get(i as usize)).copied())
                        .collect();
                    ui.small(if selected.is_empty() {
                        "One-time".to_string()
                    } else if selected.len() == 7 {
                        "Daily".to_string()
                    } else {
                        selected.join(" · ")
                    });
                }
            }
            if let Some(t) = self.data_epoch {
                ui.small(format!(
                    "Last confirmed {} ago{}",
                    dur(now().saturating_sub(t)),
                    if !online { " · Cached data" } else { "" }
                ));
            }
        });
        if !detail.is_empty() {
            egui::CollapsingHeader::new("Status details").show(ui, |ui| {
                ui.label(detail);
            });
        }
        if let Some((text, at)) = &self.banner {
            if at.elapsed() < Duration::from_secs(30) {
                ui.colored_label(GREEN, text);
            }
        }
        ui.add_enabled_ui(!self.busy, |ui| {
            if button(
                ui,
                if online {
                    "Refresh Status"
                } else {
                    "Retry Connection"
                },
                false,
            ) {
                self.command("status", json!({}));
            }
        });
    }

    fn schedule_ui(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            time_fields(ui, "Sleep Time", &mut self.sh, &mut self.sm, &mut self.sp);
            ui.separator();
            time_fields(ui, "Wake Time", &mut self.wh, &mut self.wm, &mut self.wp);
        });
        card(ui, |ui| {
            toggle(ui, &mut self.repeat_enabled, "Repeat");
            if self.repeat_enabled {
                ui.horizontal_wrapped(|ui| {
                    for (i, label) in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
                        .iter()
                        .enumerate()
                    {
                        if ui
                            .add(
                                egui::Button::new(*label)
                                    .fill(if self.days[i] {
                                        ACCENT
                                    } else {
                                        Color32::from_gray(35)
                                    })
                                    .min_size(Vec2::new(44., 44.)),
                            )
                            .clicked()
                        {
                            self.days[i] = !self.days[i];
                        }
                    }
                });
                ui.small("Days refer to when sleep starts.");
            }
        });
        if matches!(
            self.state["status"].as_str(),
            Some("scheduled" | "paused" | "conflict" | "error")
        ) {
            card(ui, |ui| {
                toggle(ui, &mut self.schedule_enabled, "Enable Schedule");
            });
        }
        card(ui, |ui| {
            ui.label("Next Execution");
            ui.label("The laptop validates the next future cycle when you save.");
            if let Some(t) = self.state["next_sleep_text"].as_str() {
                ui.small(format!("Current accepted schedule: {t}"));
            }
        });
        ui.add_enabled_ui(self.online() && !self.busy, |ui| {
            if button(
                ui,
                if !self.schedule_enabled {
                    "Pause Schedule"
                } else {
                    "Save Schedule"
                },
                true,
            ) {
                if !self.schedule_enabled {
                    self.confirm = Some(("pause".into(), json!({})));
                } else if self.repeat_enabled && !self.days.iter().any(|d| *d) {
                    self.error = "Select at least one repeat day.".into();
                } else {
                    let mut p = self.configuration();
                    if !self.repeat_enabled {
                        p["days"] = json!([]);
                    }
                    match validate_operation("schedule", &p) {
                        Ok(()) => self.confirm = Some(("schedule".into(), p)),
                        Err(e) => self.error = e.to_string(),
                    }
                }
            }
            if matches!(
                    self.state["status"].as_str(),
                    Some("scheduled" | "paused" | "conflict" | "error")
                )
                && button(ui, "Remove Schedule", false)
            {
                self.confirm = Some(("cancel".into(), json!({})));
            }
        });
        if !self.online() {
            ui.small("Connect to the laptop to save changes.");
        }
        if button(ui, "Cancel Editing", false) {
            self.cancel_edit();
        }
    }

    fn history_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (i, label) in ["All", "Success", "Failed"].iter().enumerate() {
                if ui
                    .selectable_label(self.history_filter == i, *label)
                    .clicked()
                {
                    self.history_filter = i;
                }
            }
        });
        ui.small(
            "Only confirmed laptop records are shown. Unconfirmed sleeps are included under All.",
        );
        let mut count = 0;
        let mut last_day = String::new();
        for rec in self.history.iter().rev().take(MAX_HISTORY) {
            let failed = rec["wake"] == "failed";
            let complete = rec["woke_at"].is_number();
            if (self.history_filter == 1 && (!complete || failed))
                || (self.history_filter == 2 && !failed)
            {
                continue;
            }
            count += 1;
            let day = rec["at_text"]
                .as_str()
                .unwrap_or("Unknown date")
                .split(',')
                .next()
                .unwrap_or("Unknown date");
            if day != last_day {
                ui.label(RichText::new(day).strong());
                last_day = day.to_owned();
            }
            card(ui, |ui| {
                ui.colored_label(
                    if failed {
                        RED
                    } else if complete {
                        GREEN
                    } else {
                        ACCENT
                    },
                    if failed {
                        "Sleep (Failed)"
                    } else if !complete {
                        "Sleep (Unconfirmed)"
                    } else if rec["source"] == "system" {
                        "Sleep (Manual / System)"
                    } else {
                        "Sleep (Scheduled)"
                    },
                );
                let (a, b, c) = sleep_entry(rec);
                ui.label(a);
                ui.label(b);
                egui::CollapsingHeader::new("Details")
                    .id_salt(count)
                    .show(ui, |ui| {
                        ui.label(c);
                        if let (Some(a), Some(b)) = (rec["at"].as_u64(), rec["woke_at"].as_u64()) {
                            ui.label(format!("Duration: {}", dur(b.saturating_sub(a))));
                        }
                    });
            });
        }
        if count == 0 {
            card(ui, |ui| {
                ui.label("No matching sleep records yet.");
            });
        }
        if !self.logs.is_empty() {
            egui::CollapsingHeader::new("Activity Logs").show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.logs)
                        .interactive(false)
                        .desired_width(f32::INFINITY)
                        .desired_rows(12),
                );
            });
        }
        ui.add_enabled_ui(self.online() && !self.busy, |ui| {
            if button(ui, "Refresh Activity Logs", false) {
                self.command("logs", json!({"limit":50}));
            }
        });
    }

    fn preferences_ui(&mut self, ui: &mut egui::Ui) {
        if self.settings_section == 0 {
            for (heading, items) in [
                (
                    "Account",
                    vec![(1, "Tailscale", "Private network & sign-in")],
                ),
                (
                    "Devices",
                    vec![(MY_DEVICES, "My Devices", "Select, add or forget a laptop")],
                ),
                ("App", vec![(5, "Advanced", "Logs & saved data")]),
                (
                    "About",
                    vec![(ABOUT, "About RTC-SLEEPER", "Android remote control")],
                ),
            ] {
                ui.label(RichText::new(heading).strong());
                card(ui, |ui| {
                    for (section, title, subtitle) in items {
                        if button(ui, title, false) {
                            self.settings_section = section;
                        }
                        ui.small(subtitle);
                    }
                });
            }
            return;
        }
        match self.settings_section {
            UPDATES => {
                card(ui, |ui| {
                    ui.heading("Updates");
                    ui.label(format!(
                        "Installed version {}",
                        java_string("appVersion", None).unwrap_or_else(|_| "Unknown".into())
                    ));
                    if button(ui, "Check for Updates", true) {
                        self.adapter("showUpdates");
                    }
                });
            }
            1 => {
                card(ui, |ui| {
                    ui.heading("Tailscale");
                    let state = self.network["BackendState"]
                        .as_str()
                        .unwrap_or("Starting")
                        .to_owned();
                    ui.label(format!("Network: {state}"));
                    let uid = self.network["Self"]["UserID"]
                        .as_i64()
                        .unwrap_or(0)
                        .to_string();
                    if let Some(w) = self.network["User"][uid.as_str()]["LoginName"].as_str() {
                        ui.label(w);
                    }
                    if let Some(url) = self.network["AuthURL"]
                        .as_str()
                        .filter(|s| s.starts_with("https://login.tailscale.com/"))
                        .map(str::to_owned)
                    {
                        if button(ui, "Finish Sign-in in Browser", true) {
                            let _ = java_string("openBrowser", Some(&url));
                        }
                    }
                    ui.add_enabled_ui(!self.busy && !self.background.running(), |ui| {
                        if self.node.is_none() {
                            if button(ui, "Reconnect", true) {
                                self.start_network();
                            }
                        } else if state == "Running" {
                            if button(ui, "Sign Out", false) {
                                self.confirm = Some(("signout".into(), json!({})));
                            }
                        } else if button(ui, "Sign In", true) {
                            self.network_account(false);
                        }
                    });
                });
            }
            MY_DEVICES => {
                if !self.busy && button(ui, "Add Laptop", true) {
                    self.error.clear();
                    self.error_from_poll = false;
                    self.applied = self.seq + 1;
                    self.background.supersede_status();
                    self.refresh_requested = true;
                    self.settings_section = ADD_LAPTOP;
                }
                let mut select = None;
                for (index, laptop) in self.laptops.iter().enumerate() {
                    let selected = self
                        .session
                        .as_ref()
                        .is_some_and(|current| same_laptop(current, laptop));
                    card(ui, |ui| {
                        ui.label(RichText::new(format!("{}:{}", laptop.ip, laptop.port)).strong());
                        if selected {
                            ui.label("Selected laptop");
                            if button(ui, "Connection Details", false) {
                                self.details_open = true;
                            }
                            if !self.busy && button(ui, "Forget Laptop", false) {
                                self.confirm = Some(("forget".into(), json!({})));
                            }
                        } else if !self.busy && button(ui, "Select Laptop", false) {
                            select = Some(index);
                        }
                    });
                }
                if let Some(index) = select {
                    self.select_laptop(index);
                    return;
                }
                if self.laptops.is_empty() {
                    ui.label("No laptop paired.");
                }
            }
            ADD_LAPTOP => self.connect_ui(ui),
            5 => {
                card(ui, |ui| {
                    ui.heading("Advanced");
                    if let Some(t) = self.data_epoch {
                        ui.label(format!(
                            "Last confirmed {} ago (Unix {t})",
                            dur(now().saturating_sub(t))
                        ));
                    }
                    if button(ui, "View Logs & History", false) {
                        self.screen = Screen::History;
                    }
                    if !self.busy && !self.background.running() && button(ui, "Clear Saved Data", false) {
                        self.confirm = Some(("clear".into(), json!({})));
                    }
                    ui.small("Clears the selected laptop’s saved form, cached status, history and logs. Its pairing and actual schedule are retained.");
                });
            }
            ABOUT => {
                card(ui, |ui| {
                    ui.heading("RTC-SLEEPER");
                    hero(ui, "sleep", ACCENT);
                    ui.label("Android remote control for system suspend and RTC wake.");
                    ui.label(format!(
                        "Version {}",
                        java_string("appVersion", None).unwrap_or_else(|_| "Unknown".into())
                    ));
                    if button(ui, "Updates", false) {
                        self.settings_section = UPDATES;
                    }
                    ui.small("Encrypted private networking with Tailscale. Hardware wake depends on the laptop's firmware.");
                });
                card(ui, |ui| {
                    ui.heading("Developer");
                    ui.label("Bassem");
                    if button(ui, "GitHub · @mohamedbassem612", false) {
                        self.open_about_link("https://github.com/mohamedbassem612");
                    }
                    if button(ui, "RTC Sleeper on GitHub", false) {
                        self.open_about_link("https://github.com/mohamedbassem612/RTC-SLEEPER");
                    }
                });
            }
            _ => {}
        }
    }

    fn open_about_link(&mut self, url: &str) {
        if let Err(error) = java_string("openBrowser", Some(url)) {
            self.error = error.to_string();
        }
    }

    fn warnings_ui(&mut self, ui: &mut egui::Ui) {
        let online = self.online();
        let asleep = sleeping_until(&self.state, online, now()).is_some();
        let e = self.error.to_lowercase();
        let message = self.state["message"].as_str().unwrap_or("").to_lowercase();
        let network = network_phase(self.network["BackendState"].as_str().unwrap_or("Starting"));
        let warning = if e.contains("remote access is disabled") {
            Some((
                "Remote Access Disabled",
                "Remote access is disabled on your laptop.",
                "View Details",
                true,
                0,
            ))
        } else if e.contains("laptop approval") || e.contains("device access is blocked") {
            Some(("Awaiting Approval / Device Blocked","This phone needs approval or has been blocked. Check Settings > Remote Control on the laptop.","Show Instructions",false,0))
        } else if self.state["engine_running"] == false {
            Some((
                "Scheduler Stopped",
                "The scheduler service is not running. Your schedule cannot execute.",
                "View Details",
                true,
                0,
            ))
        } else if self.state["rtc_readable"] == false || message.contains("verify") {
            Some((
                "RTC Verification Failed",
                "Could not verify the hardware wake alarm.",
                "View Details",
                true,
                0,
            ))
        } else if self.state["status"] == "conflict" || e.contains("rtc_conflict") {
            Some((
                "RTC Conflict",
                "Another process changed the RTC wake alarm. Scheduled sleep is blocked.",
                "View Details",
                true,
                0,
            ))
        } else if self.history.last().is_some_and(|r| r["wake"] == "failed")
            && self.state["status"] == "error"
        {
            Some((
                "Sleep Failed",
                "The laptop failed to enter sleep mode. Check the system logs.",
                "View Logs",
                true,
                3,
            ))
        } else if !online
            && !self.background.running()
            && self.session.is_some()
            && !self.demo
            && network == NetworkPhase::SignedOut
        {
            Some((
                "Tailscale Disconnected",
                "Private network unavailable. Reconnect to control your laptop.",
                "Reconnect",
                false,
                2,
            ))
        } else if e.contains("pairing code")
            || e.contains("pairing word")
            || e.contains("24 pairing words")
            || e.contains("checksum")
        {
            Some((
                "Invalid Pairing Code",
                "The pairing code is invalid or expired. Generate a new one on your laptop.",
                "Scan Again",
                false,
                4,
            ))
        } else if !asleep
            && (e.contains("timed out") || e.contains("timeout") || e.contains("interrupted"))
        {
            Some((
                "Connection Timeout",
                "The connection timed out. Check laptop status before sending another command.",
                "Refresh Status",
                false,
                1,
            ))
        } else if !online
            && self.state["next_sleep"]
                .as_u64()
                .is_some_and(|t| t <= now())
            && self.state["next_wake"].as_u64().is_some_and(|t| t <= now())
            && matches!(
                self.state["status"].as_str(),
                Some("scheduled" | "sleeping")
            )
        {
            Some((
                "Wake Overdue",
                "The scheduled wake time has passed, but the laptop is still unreachable.",
                "Retry Connection",
                false,
                1,
            ))
        } else if !online && self.state["status"] == "sleeping" && self.state["next_wake"].is_null()
        {
            Some((
                "Wake Time Unknown",
                "No confirmed wake time is available for this sleep session.",
                "View Details",
                false,
                0,
            ))
        } else if !asleep
            && !online
            && self.session.is_some()
            && self.probed
            && self.data_epoch.is_some()
        {
            Some((
                "Laptop Offline",
                "Can't reach your laptop. Showing the last confirmed status.",
                "Retry Connection",
                false,
                1,
            ))
        } else {
            None
        };
        if let Some((title, text, action, error, kind)) = warning {
            card(ui, |ui| {
                ui.colored_label(
                    if error {
                        RED
                    } else if title.starts_with("Awaiting Approval") {
                        ACCENT
                    } else {
                        YELLOW
                    },
                    RichText::new(title).strong(),
                );
                ui.label(text);
                if !online {
                    if let Some(t) = self.data_epoch {
                        ui.small(format!(
                            "Last confirmed {} ago · Cached data",
                            dur(now().saturating_sub(t))
                        ));
                    }
                }
                ui.add_enabled_ui(!self.busy, |ui| {
                    if button(ui, action, false) {
                        match kind {
                            1 => self.command("status", json!({})),
                            2 => {
                                self.screen = Screen::Settings;
                                self.settings_section = 1;
                            }
                            3 => {
                                self.screen = Screen::History;
                                if online {
                                    self.command("logs", json!({"limit":50}));
                                }
                            }
                            4 => self.adapter("scanQr"),
                            _ => self.details_open = true,
                        }
                    }
                });
            });
        } else if !self.error.is_empty() && !asleep {
            card(ui, |ui| {
                ui.colored_label(RED, "!  Action could not be completed");
                ui.label(&self.error);
                if button(ui, "View Details", false) {
                    self.details_open = true;
                }
            });
        }
    }

    fn confirmation_ui(&mut self, ctx: &egui::Context) {
        let Some((op, payload)) = self.confirm.clone() else {
            return;
        };
        let (title,message,label)=match op.as_str() {
            "sleep-now"=>("Sleep Without Wake Time?","The laptop will suspend in about five seconds. Wake it manually when you need it again.","Sleep Now"),
            "schedule" if payload["now"]==true=>("Sleep Now?","Your laptop will enter sleep mode in approximately 5 seconds. Continue?","Sleep Now"),
            "schedule"=>("Save Schedule?","Apply these sleep and wake times to your laptop?","Save"),
            "pause"=>("Pause Schedule?","Pausing the schedule will also cancel its scheduled RTC wake alarm.","Pause"),
            "cancel" if self.state["without_wake"] == true=>("Cancel Sleep?","Stop the current Sleep Now request?","Cancel Sleep"),
            "cancel"=>("Remove Schedule?","Remove the current schedule and its associated wake alarm?","Remove"),
            "forget"=>("Forget Laptop?","Remove this laptop from your phone? Access on the laptop must be revoked separately.","Forget"),
            "clear"=>("Clear Saved Data?","Delete the selected laptop’s saved form, cached status, history and logs?","Clear Data"),
            "signout"=>("Sign Out?","Sign in again to control your laptop over Tailscale.","Sign Out"),
            _=>("Resume Schedule?","Recalculate the next future sleep cycle and arm its RTC wake alarm?","Resume"),
        };
        let modal = modal("confirm_action").show(ctx, |ui| {
            ui.set_max_width((ctx.content_rect().width() - 72.).min(310.));
            ui.heading(title);
            ui.label(message);
            if op != "signout" {
                if let Some(session) = &self.session {
                    ui.small(format!("Laptop · {}:{}", session.ip, session.port));
                }
            }
            if op == "schedule" {
                ui.label(format!(
                    "Wake: {}",
                    payload["wake_time"].as_str().unwrap_or("")
                ));
                if payload["now"] != true {
                    ui.label(format!(
                        "Sleep: {}",
                        payload["sleep_time"].as_str().unwrap_or("")
                    ));
                }
            }
            ui.add_enabled_ui(!self.busy, |ui| {
                if button(ui, label, true) {
                    self.confirm = None;
                    match op.as_str() {
                        "forget" => {
                            self.forget_laptop();
                        }
                        "clear" => {
                            self.clear_saved();
                            self.sh = 11;
                            self.sm = 0;
                            self.sp = true;
                            self.wh = 7;
                            self.wm = 0;
                            self.wp = false;
                            self.days = [false; 7];
                            self.now = false;
                            self.last_ok = None;
                        }
                        "signout" => self.network_account(true),
                        _ => {
                            if op == "schedule"
                                && payload["now"] != true
                                && payload["days"].as_array().is_some_and(|d| d.is_empty())
                            {
                                self.days = [false; 7];
                            }
                            if op != "schedule" && self.draft_backup.is_some() {
                                self.cancel_edit();
                            }
                            self.command(&op, payload.clone());
                            self.draft_backup = None;
                            self.sleep_sheet = false;
                            self.screen = Screen::Home;
                        }
                    }
                }
            });
            if button(ui, "Cancel", false) {
                self.confirm = None;
            }
        });
        if modal.should_close() {
            self.confirm = None;
        }
    }
}
