//! AMOLED mobile presentation. Remote authority remains in the laptop engine.
use super::*;

pub(super) const ACCENT: Color32 = Color32::from_rgb(183, 139, 255);
const MUTED: Color32 = Color32::from_rgb(173, 168, 183);
const GREEN: Color32 = Color32::from_rgb(74, 222, 111);
const BLUE: Color32 = Color32::from_rgb(78, 171, 255);
const RED: Color32 = Color32::from_rgb(255, 97, 112);
const YELLOW: Color32 = Color32::from_rgb(255, 195, 49);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Screen {
    Home,
    Schedule,
    History,
    Settings,
}

fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(Color32::from_rgb(19, 19, 23))
        .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(42, 40, 49)))
        .corner_radius(18)
        .inner_margin(16)
        .show(ui, |ui| {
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
        ui.colored_label(ACCENT, label);
        if let Some(value) = value {
            if let Some((date, time)) = value.split_once(',') {
                ui.heading(time.trim());
                ui.small(date);
            } else {
                ui.label(value);
            }
        } else {
            ui.label("Not scheduled");
        }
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
        self.screen = Screen::Schedule;
    }

    fn cancel_edit(&mut self) {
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
                ui.horizontal(|ui| {
                    if self.screen != Screen::Home
                        && ui
                            .add(egui::Button::new("←").min_size(Vec2::splat(44.)))
                            .clicked()
                    {
                        if self.screen == Screen::Schedule {
                            self.cancel_edit();
                        } else {
                            self.screen = Screen::Home;
                            self.settings_section = 0;
                        }
                    }
                    let title = match self.screen {
                        Screen::Home => "RTC-SLEEPER",
                        Screen::Schedule => "Set Sleep Schedule",
                        Screen::History => "Sleep History",
                        Screen::Settings => "Settings",
                    };
                    ui.label(RichText::new(title).size(21.).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new("...").min_size(Vec2::splat(44.)))
                            .clicked()
                        {
                            if self.screen == Screen::Schedule {
                                self.cancel_edit();
                            }
                            self.screen = Screen::Settings;
                        }
                    });
                });
            });
        if self.session.is_some() {
            egui::TopBottomPanel::bottom("navigation")
                .frame(
                    egui::Frame::new()
                        .fill(Color32::from_rgb(10, 9, 14))
                        .inner_margin(8),
                )
                .show(ctx, |ui| {
                    ui.columns(4, |cols| {
                        for (i, (screen, label)) in [
                            (Screen::Home, "Home"),
                            (Screen::Schedule, "Schedule"),
                            (Screen::History, "History"),
                            (Screen::Settings, "Settings"),
                        ]
                        .iter()
                        .enumerate()
                        {
                            let selected = self.screen == *screen;
                            let b = egui::Button::new(
                                RichText::new(format!("\n{label}"))
                                    .size(13.)
                                    .color(if selected { ACCENT } else { MUTED }),
                            )
                            .fill(if selected {
                                Color32::from_rgb(40, 27, 60)
                            } else {
                                Color32::TRANSPARENT
                            })
                            .corner_radius(20)
                            .min_size(Vec2::new(cols[i].available_width(), 54.));
                            let response = cols[i].add(b);
                            navigation_icon(
                                &cols[i],
                                response.rect,
                                i,
                                if selected { ACCENT } else { MUTED },
                            );
                            if response.clicked() && !selected {
                                if self.screen == Screen::Schedule {
                                    self.cancel_edit();
                                }
                                if *screen == Screen::Schedule {
                                    self.edit_schedule(false);
                                } else {
                                    self.screen = *screen;
                                    self.settings_section = 0;
                                }
                            }
                        }
                    });
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(16))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(format!("page_{}", self.screen as usize))
                    .show(ui, |ui| {
                        // Android's native-activity backend can report the
                        // viewport in physical pixels while egui lays out in
                        // density-independent points.  Keep the mobile
                        // content column within the 480px emulator viewport
                        // (240dpi = 1.5x), instead of allowing the desktop
                        // 560pt cap to render wider than the screen.
                        ui.set_max_width(ui.available_width().min(320.));
                        if self.demo {
                            ui.colored_label(YELLOW, "TEST MODE · Simulated laptop");
                        }
                        if self.busy {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Connecting…");
                            });
                        }
                        self.warnings_ui(ui);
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
                ui.label("Approve or unblock this phone in Settings → Remote Control on your laptop. RTC conflicts and scheduler service problems must be resolved on the laptop.");
                if button(ui,"Close",true) {self.details_open=false;}
            });
            if response.should_close() {
                self.details_open = false;
            }
        }
    }

    fn connect_ui(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(12.);
            ui.heading("Connect Laptop");
            ui.label("Link your laptop to control sleep\nand wake using RTC.");
            hero(ui, "pair", ACCENT);
        });
        card(ui, |ui| {
            for (n, t) in [
                ("1", "Scan the QR code or enter the phrase from your laptop"),
                ("2", "Your phone signs in and pairs automatically"),
                ("3", "Approve the connection on your laptop"),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(ACCENT, n);
                    ui.label(t);
                });
            }
        });
        let phase = network_phase(self.network["BackendState"].as_str().unwrap_or("Starting"));
        if phase == NetworkPhase::Running {
            ui.colored_label(GREEN, "● Tailscale connected");
        }
        if button(ui, "Scan QR Code", true) {
            self.adapter("scanQr");
        }
        if button(ui, "Alternative Methods", false) {
            self.alternative_pairing = !self.alternative_pairing;
        }
        if self.alternative_pairing {
            card(ui, |ui| {
                ui.label("On your laptop: Settings → Remote Control → set up Phone Sign-in, then show the QR / phrase. No email sign-in is needed on this phone.");
                if button(ui, "Enter Pairing Phrase", false) {
                    self.adapter("enterPhrase");
                }
                ui.add(
                    egui::TextEdit::multiline(&mut self.phrase)
                        .hint_text("Paste pairing phrase or QR link")
                        .desired_width(f32::INFINITY)
                        .desired_rows(4),
                );
                if button(ui, "Legacy code: Tailscale settings", false) {
                    self.screen = Screen::Settings;
                    self.settings_section = 1;
                }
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
                ui.label("Connecting to your laptop via Tailscale…");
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
                    "● Online · Connected"
                } else if asleep {
                    "Suspended · Offline (last confirmed schedule)"
                } else {
                    "Offline · Status unconfirmed"
                },
            );
        });
        ui.add_space(10.);
        if asleep {
            card(ui, |ui| {
                ui.label("◷  Scheduled Wake");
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
            ui.columns(2, |cols| {
                next_time(
                    &mut cols[0],
                    "☾  Next Sleep",
                    self.state["next_sleep_text"].as_str(),
                );
                next_time(
                    &mut cols[1],
                    "☼  Next Wake",
                    self.state["next_wake_text"].as_str(),
                );
            });
            ui.add_enabled_ui(online && !self.busy, |ui| {
                if button(ui, "☾  Sleep Now", true) {
                    self.edit_schedule(true);
                }
            });
            ui.columns(2, |cols| {
                let paused = self.state["status"] == "paused";
                cols[0].add_enabled_ui(
                    online && !self.busy && self.state["status"] != "idle",
                    |ui| {
                        if button(ui, if paused { "Resume" } else { "Pause Schedule" }, false) {
                            self.confirm =
                                Some((if paused { "resume" } else { "pause" }.into(), json!({})));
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
                    "{} → {}",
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
            if self.now {
                ui.heading("Sleep Now");
                ui.label("Choose the RTC wake time before continuing.");
            } else {
                time_fields(
                    ui,
                    "☾  Sleep Time",
                    &mut self.sh,
                    &mut self.sm,
                    &mut self.sp,
                );
                ui.separator();
            }
            time_fields(ui, "☼  Wake Time", &mut self.wh, &mut self.wm, &mut self.wp);
        });
        if !self.now {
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
        }
        ui.add_enabled_ui(self.online() && !self.busy, |ui| {
            if button(
                ui,
                if self.now {
                    "☾  Sleep Now"
                } else if !self.schedule_enabled {
                    "Pause Schedule"
                } else {
                    "✓  Save Schedule"
                },
                true,
            ) {
                if !self.schedule_enabled && !self.now {
                    self.confirm = Some(("pause".into(), json!({})));
                } else if self.repeat_enabled && !self.now && !self.days.iter().any(|d| *d) {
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
            if !self.now
                && matches!(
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
            for (i, label) in ["All", "✓ Success", "× Failed"].iter().enumerate() {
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
                        "×  Sleep (Failed)"
                    } else if !complete {
                        "◷  Sleep (Unconfirmed)"
                    } else if rec["source"] == "system" {
                        "☾  Sleep (Manual / System)"
                    } else {
                        "✓  Sleep (Scheduled)"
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
                    "Laptop",
                    vec![(2, "My Laptop", "Connection, approval & pairing")],
                ),
                ("App", vec![(5, "Advanced", "Logs & saved data")]),
                (
                    "About",
                    vec![(6, "About RTC-SLEEPER", "Android remote control")],
                ),
            ] {
                ui.label(RichText::new(heading).strong());
                card(ui, |ui| {
                    for (section, title, subtitle) in items {
                        if button(ui, &format!("{title}    ›"), false) {
                            self.settings_section = section;
                        }
                        ui.small(subtitle);
                    }
                });
            }
            return;
        }
        if button(ui, "← All Settings", false) {
            self.settings_section = 0;
            return;
        }
        match self.settings_section {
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
                    ui.add_enabled_ui(!self.busy && !self.polling, |ui| {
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
            2 => {
                card(ui, |ui| {
                    ui.heading("My Laptop");
                    if let Some(s) = &self.session {
                        ui.label(format!("Device ID: {}", device_id(s)));
                        ui.label(if self.online() {
                            "Online · Awake"
                        } else {
                            "Offline · Last confirmed data"
                        });
                        if button(ui, "Connection Details", false) {
                            self.details_open = true;
                        }
                        if !self.busy && !self.polling && button(ui, "Forget Laptop", false) {
                            self.confirm = Some(("forget".into(), json!({})));
                        }
                    } else {
                        ui.label("No laptop paired.");
                        if button(ui, "Connect Laptop", true) {
                            self.screen = Screen::Home;
                        }
                    }
                    ui.small("Device approval and remote-access permissions are managed on the laptop in Settings → Remote Control.");
                });
            }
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
                    if !self.busy && !self.polling && button(ui, "Clear Saved Data", false) {
                        self.confirm = Some(("clear".into(), json!({})));
                    }
                    ui.small("Clears local schedules, cached status, history and logs. Pairing and the laptop's actual schedule are retained.");
                });
            }
            _ => {
                card(ui, |ui| {
                    ui.heading("RTC-SLEEPER");
                    hero(ui, "sleep", ACCENT);
                    ui.label("Android remote control for system suspend and RTC wake.");
                    ui.label(format!(
                        "Version {}",
                        java_string("appVersion", None).unwrap_or_else(|_| "Unknown".into())
                    ));
                    ui.small("Encrypted private networking with Tailscale. Hardware wake depends on the laptop's firmware.");
                });
            }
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
            Some(("Awaiting Approval / Device Blocked","This phone needs approval or has been blocked. Check Settings → Remote Control on the laptop.","Show Instructions",false,0))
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
        } else if self.session.is_some() && !self.demo && network == NetworkPhase::SignedOut {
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
                    RichText::new(format!("⚠  {title}")).strong(),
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
            "schedule" if payload["now"]==true=>("Sleep Now?","Your laptop will enter sleep mode in approximately 5 seconds. Continue?","Sleep Now"),
            "schedule"=>("Save Schedule?","Apply these sleep and wake times to your laptop?","Save"),
            "pause"=>("Pause Schedule?","Pausing the schedule will also cancel its scheduled RTC wake alarm.","Pause"),
            "cancel"=>("Remove Schedule?","Remove the current schedule and its associated wake alarm?","Remove"),
            "forget"=>("Forget Laptop?","Remove this laptop from your phone? Access on the laptop must be revoked separately.","Forget"),
            "clear"=>("Clear Saved Data?","Delete locally saved schedules, history, and logs?","Clear Data"),
            "signout"=>("Sign Out?","Sign in again to control your laptop over Tailscale.","Sign Out"),
            _=>("Resume Schedule?","Recalculate the next future sleep cycle and arm its RTC wake alarm?","Resume"),
        };
        let modal = modal("confirm_action").show(ctx, |ui| {
            ui.set_max_width((ctx.content_rect().width() - 72.).min(310.));
            ui.heading(title);
            ui.label(message);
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
                            self.screen = Screen::Home;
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
