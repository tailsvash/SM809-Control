use crate::bg::Background;
use crate::device::{Reply, Request, Verify, Worker};
use crate::proto::{self, Code, Dpi, Lighting, Status};
use crate::store::{self, MouseSetup, Settings};
use eframe::egui::{self, Color32, ColorImage, CornerRadius, Margin, RichText, Stroke, TextureHandle, TextureOptions};
use std::time::{Duration, Instant};

const ACCENT: Color32 = Color32::from_rgb(0xE0, 0x3C, 0x5A);
const ACCENT_SOFT: Color32 = Color32::from_rgb(0x8A, 0x2B, 0x40);
const OK: Color32 = Color32::from_rgb(0x4C, 0xD1, 0x7E);
const WARN: Color32 = Color32::from_rgb(0xF2, 0xB1, 0x3C);
const BAD: Color32 = Color32::from_rgb(0xF0, 0x55, 0x55);
const MUTED: Color32 = Color32::from_rgb(0xA8, 0xAE, 0xBC);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Status,
    Dpi,
    Lighting,
    Buttons,
    Profiles,
    Settings,
}

impl Page {
    const ALL: [Page; 6] = [Page::Status, Page::Dpi, Page::Lighting, Page::Buttons, Page::Profiles, Page::Settings];
    fn title(self) -> &'static str {
        match self {
            Page::Status => "Status",
            Page::Dpi => "DPI",
            Page::Lighting => "Lighting",
            Page::Buttons => "Buttons",
            Page::Profiles => "Profiles",
            Page::Settings => "Settings",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Ok,
    Warn,
    Bad,
}

/// A write that is in flight: what the mouse will hold if it succeeds.
struct Pending {
    after: MouseSetup,
    all_groups: bool,
}

enum Confirm {
    FactoryReset,
    ApplyProfile(String, MouseSetup),
    UnlockMainClicks,
}

pub struct App {
    page: Page,
    settings: Settings,
    worker: Worker,
    busy: bool,
    pending: Option<Pending>,
    status: Option<Status>,
    status_err: Option<String>,
    detected: Option<crate::device::Detected>,
    /// the safety gate refused this mouse
    unsupported: bool,
    status_at: Option<Instant>,
    toast: Option<(String, Tone, Instant)>,
    // editors
    light_edit: Lighting,
    dpi_edit: Dpi,
    buttons_edit: [Code; 18],
    main_clicks_unlocked: bool,
    backup_mouse_ok: bool,
    // custom key editor per button
    key_mods: [u8; 18],
    key_code: [u8; 18],
    // profiles
    profile_name: String,
    profiles: Vec<String>,
    confirm: Option<Confirm>,
    // background
    bg: Option<Background>,
    bg_err: Option<String>,
    // safety
    games: Vec<String>,
    games_checked: Option<Instant>,
    vanguard: bool,
    first_run_ack: bool,
    logo: TextureHandle,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        style(&cc.egui_ctx);
        let logo = load_logo(&cc.egui_ctx);
        let settings = store::load_settings();
        let worker = Worker::start(cc.egui_ctx.clone());
        let mut bg = None;
        let mut bg_err = None;
        if let Some(p) = &settings.background {
            match Background::load(&cc.egui_ctx, p) {
                Ok(b) => bg = Some(b),
                Err(e) => bg_err = Some(e),
            }
        }
        let on = settings.on_mouse.clone();
        let mut key_mods = [0u8; 18];
        let mut key_code = [4u8; 18];
        for (i, c) in on.buttons.iter().enumerate() {
            if c[0] == 112 {
                key_mods[i] = c[1];
                key_code[i] = c[2];
            }
        }
        let app = Self {
            page: Page::Status,
            worker,
            busy: true,
            pending: None,
            status: None,
            status_err: None,
            detected: None,
            unsupported: false,
            status_at: None,
            toast: None,
            light_edit: on.lighting,
            dpi_edit: on.dpi.clone(),
            buttons_edit: on.buttons,
            main_clicks_unlocked: false,
            backup_mouse_ok: false,
            key_mods,
            key_code,
            profile_name: String::new(),
            profiles: store::list_profiles(),
            confirm: None,
            bg,
            bg_err,
            games: Vec::new(),
            games_checked: None,
            vanguard: guard::vanguard_running(),
            first_run_ack: false,
            logo,
            settings,
        };
        app.worker.send(Request::ReadStatus);
        app
    }

    fn save(&mut self) {
        if let Err(e) = store::save_settings(&self.settings) {
            self.toast(format!("Couldn't save the app's settings: {e}"), false);
        }
    }

    fn toast(&mut self, msg: impl Into<String>, ok: bool) {
        self.toast = Some((msg.into(), if ok { Tone::Ok } else { Tone::Bad }, Instant::now()));
    }

    fn toast_tone(&mut self, msg: impl Into<String>, tone: Tone) {
        self.toast = Some((msg.into(), tone, Instant::now()));
    }

    /// Button writes (Buttons page, Factory Reset, applying a profile) are only for the
    /// tested 809F dongle. Other models stay off until their button format is confirmed.
    fn buttons_allowed(&self) -> bool {
        self.detected.as_ref().map(|d| d.buttons_allowed()).unwrap_or(true)
    }

    fn can_write_buttons(&self) -> bool {
        self.can_write() && self.buttons_allowed()
    }

    fn buttons_off_note(&self, ui: &mut egui::Ui) {
        if !self.buttons_allowed() {
            ui.label(RichText::new(crate::device::BUTTONS_OFF).color(WARN));
        }
    }

    fn refresh_status(&mut self) {
        if !self.busy {
            self.busy = true;
            self.worker.send(Request::ReadStatus);
        }
    }

    fn can_write(&self) -> bool {
        !self.busy && self.games.is_empty() && self.settings.accepted_first_run && self.write_allowed()
    }

    /// Dongles other than the tested 809F stay locked until the safety gate has passed
    /// (matching report list + a sane status read). The worker enforces this too.
    fn write_allowed(&self) -> bool {
        if self.unsupported {
            return false;
        }
        match &self.detected {
            Some(d) => d.known || d.verified,
            None => true,
        }
    }

    fn write(&mut self, req: Request, after: MouseSetup, all_groups: bool) {
        if !self.can_write() {
            return;
        }
        if matches!(req, Request::SetButtons(_) | Request::ApplyAll { .. }) && !self.buttons_allowed() {
            self.toast_tone(crate::device::BUTTONS_OFF, Tone::Warn);
            return;
        }
        self.busy = true;
        self.pending = Some(Pending { after, all_groups });
        self.worker.send(req);
    }

    fn poll_worker(&mut self) {
        while let Ok(r) = self.worker.rx.try_recv() {
            self.busy = false;
            match r {
                Reply::Status { detected, unsupported, result } => {
                    self.detected = detected;
                    self.unsupported = unsupported;
                    match result {
                        Ok(s) => {
                            self.status = Some(s);
                            self.status_err = None;
                        }
                        Err(e) => {
                            self.status = None;
                            self.status_err = Some(e);
                        }
                    }
                    self.status_at = Some(Instant::now());
                }
                Reply::Done { what, result } => {
                    let p = self.pending.take();
                    match result {
                        Ok(v) => {
                            // A readback that still shows the old value means the write did not take:
                            // don't pretend the app's saved copy matches the mouse.
                            if !matches!(v, Verify::Mismatch(_)) {
                                if let Some(p) = p {
                                    self.settings.on_mouse = p.after;
                                    if p.all_groups {
                                        self.settings.mouse_known = true;
                                    }
                                    self.save();
                                }
                            }
                            match v {
                                Verify::Confirmed(n) => self.toast_tone(format!("{what}: sent and confirmed. {n}"), Tone::Ok),
                                Verify::Unconfirmed(n) => self.toast_tone(format!("{what}: Sent, not confirmed. {n}"), Tone::Warn),
                                Verify::Mismatch(n) => self.toast_tone(
                                    format!("{what}: Sent, but the mouse didn't change ({n}). Try again, or press Refresh."),
                                    Tone::Bad,
                                ),
                            }
                            // read the status back so the Status page is fresh
                            self.busy = true;
                            self.worker.send(Request::ReadStatus);
                        }
                        Err(e) => self.toast(format!("{what}: {e}"), false),
                    }
                }
            }
        }
    }

    fn check_games(&mut self) {
        let due = self.games_checked.map(|t| t.elapsed() > Duration::from_secs(3)).unwrap_or(true);
        if due {
            self.games = guard::running_games();
            self.games_checked = Some(Instant::now());
        }
    }

    fn factory_setup() -> MouseSetup {
        MouseSetup::default()
    }

    fn do_factory_reset(&mut self) {
        let f = Self::factory_setup();
        self.light_edit = f.lighting;
        self.dpi_edit = f.dpi.clone();
        self.buttons_edit = f.buttons;
        self.write(
            Request::ApplyAll { lighting: f.lighting, dpi: f.dpi.clone(), buttons: Box::new(f.buttons) },
            f,
            true,
        );
    }
}

fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::from_rgba_unmultiplied(16, 18, 26, 235);
    v.window_fill = Color32::from_rgb(22, 24, 34);
    v.extreme_bg_color = Color32::from_rgb(12, 13, 19);
    v.faint_bg_color = Color32::from_rgb(28, 30, 42);
    v.selection.bg_fill = ACCENT_SOFT;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.widgets.inactive.corner_radius = CornerRadius::same(6);
    v.widgets.hovered.corner_radius = CornerRadius::same(6);
    v.widgets.active.corner_radius = CornerRadius::same(6);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 41, 56);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(52, 56, 76);
    v.widgets.active.weak_bg_fill = ACCENT_SOFT;
    v.window_corner_radius = CornerRadius::same(12);
    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = 26.0;
        use egui::{FontId, TextStyle};
        s.text_styles.insert(TextStyle::Body, FontId::proportional(15.0));
        s.text_styles.insert(TextStyle::Button, FontId::proportional(15.0));
        s.text_styles.insert(TextStyle::Heading, FontId::proportional(24.0));
        s.text_styles.insert(TextStyle::Small, FontId::proportional(12.5));
    });
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(24, 26, 38, 215))
        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 22)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        });
}

fn stat(ui: &mut egui::Ui, label: &str, value: String, color: Color32) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(30, 33, 48, 225))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(170.0);
            ui.label(RichText::new(label).color(MUTED).small());
            ui.label(RichText::new(value).size(22.0).strong().color(color));
        });
}

fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).strong().color(Color32::WHITE)).fill(ACCENT)
}

fn hexc(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        [0.04, 0.045, 0.07, 1.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_worker();
        self.check_games();
        let ctx = ui.ctx().clone();
        // keep the game check and pending replies ticking
        ctx.request_repaint_after(Duration::from_secs(1));

        let full = ctx.content_rect();
        if let Some(bg) = &self.bg {
            bg.paint(ui, full, self.settings.background_dim);
        }
        let has_bg = self.bg.is_some();
        let panel_alpha = if has_bg { 200 } else { 255 };

        // ---------- top bar
        egui::Panel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(12, 13, 20, panel_alpha))
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Image::from_texture(&self.logo).fit_to_exact_size(egui::vec2(32.0, 32.0)));
                    ui.add_space(6.0);
                    ui.label(RichText::new("SM809").size(22.0).strong().color(ACCENT));
                    ui.label(RichText::new("Control").size(22.0).strong());
                    ui.add_space(12.0);
                    let (txt, col) = match (&self.status, &self.status_err) {
                        _ if self.unsupported => ("Unsupported mouse".to_string(), BAD),
                        (Some(s), _) if s.link == 1 => ("Connected (2.4G)".to_string(), OK),
                        (Some(_), _) => ("Dongle found, mouse asleep".to_string(), WARN),
                        (None, Some(_)) => ("Not connected".to_string(), BAD),
                        _ => ("Checking...".to_string(), MUTED),
                    };
                    ui.label(RichText::new(txt).color(col));
                    if let Some(s) = &self.status {
                        ui.label(RichText::new(format!("Battery {}%", s.battery)).color(MUTED));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!self.busy, egui::Button::new("Refresh")).clicked() {
                            self.refresh_status();
                        }
                        if self.busy {
                            ui.spinner();
                        }
                    });
                });
            });

        // ---------- bottom message line
        egui::Panel::bottom("bottom")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(12, 13, 20, panel_alpha))
                    .inner_margin(Margin::symmetric(16, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if !self.games.is_empty() {
                        ui.label(
                            RichText::new(format!(
                                "Warning: {} is running. Close the game before changing mouse settings.",
                                self.games.join(", ")
                            ))
                            .color(WARN),
                        );
                    } else if let Some((m, ok, t)) = &self.toast {
                        if t.elapsed() < Duration::from_secs(12) {
                            ui.label(RichText::new(m).color(match ok { Tone::Ok => OK, Tone::Warn => WARN, Tone::Bad => BAD }));
                        }
                    } else {
                        ui.label(RichText::new("Change a setting, press Apply, then close the app. Nothing runs in the background.").color(MUTED).small());
                    }
                });
            });

        // ---------- navigation
        egui::Panel::left("nav")
            .resizable(false)
            .exact_size(180.0)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(14, 15, 23, panel_alpha))
                    .inner_margin(Margin::symmetric(10, 14)),
            )
            .show(ui, |ui| {
                for p in Page::ALL {
                    let sel = self.page == p;
                    let text = RichText::new(p.title().to_string()).size(16.0);
                    let text = if sel { text.strong().color(Color32::WHITE) } else { text.color(MUTED) };
                    let b = egui::Button::new(text)
                        .fill(if sel { ACCENT_SOFT } else { Color32::TRANSPARENT })
                        .min_size(egui::vec2(160.0, 38.0));
                    if ui.add(b).clicked() {
                        self.page = p;
                        if p == Page::Profiles {
                            self.profiles = store::list_profiles();
                        }
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).small().color(MUTED));
                    ui.label(RichText::new("Only talks to SM809\n(04F3:809F)").small().color(MUTED));
                });
            });

        // ---------- page
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(Margin::same(18)).fill(Color32::TRANSPARENT))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.page {
                    Page::Status => self.page_status(ui),
                    Page::Dpi => self.page_dpi(ui),
                    Page::Lighting => self.page_lighting(ui),
                    Page::Buttons => self.page_buttons(ui),
                    Page::Profiles => self.page_profiles(ui),
                    Page::Settings => self.page_settings(ui),
                });
            });

        self.modals(&ctx);
    }
}

impl App {
    fn write_blocked_note(&self, ui: &mut egui::Ui) {
        if !self.games.is_empty() {
            ui.label(RichText::new("Apply is switched off while a protected game is open.").color(WARN));
        }
    }

    // ------------------------------------------------------------ Status
    fn page_status(&mut self, ui: &mut egui::Ui) {
        ui.heading("Status");
        ui.label(RichText::new("Read live from the mouse. Reading never changes anything.").color(MUTED));
        ui.add_space(6.0);
        if let Some(e) = self.status_err.clone() {
            card(ui, |ui| {
                if self.unsupported {
                    ui.label(RichText::new("This mouse isn't supported yet").strong().color(BAD));
                    ui.label(e);
                    ui.label(RichText::new("Every setting is switched off for this mouse. To help add support, run the app once with --dump (see the README) and send the text it prints.").color(MUTED));
                } else {
                    ui.label(RichText::new("Mouse not found").strong().color(BAD));
                    ui.label(e);
                    ui.label(RichText::new("Plug in the 2.4G dongle, switch the mouse to 2.4G, move it to wake it, then press Refresh.").color(MUTED));
                }
            });
        }
        if let Some(d) = &self.detected {
            let (note, col) = if d.known {
                ("tested SM809 Pro dongle", OK)
            } else if d.verified {
                ("not tested by the author; matched the SM809 Pro report list and status, settings enabled", OK)
            } else if self.unsupported {
                ("failed the safety check, settings off", BAD)
            } else {
                ("not tested by the author; settings stay off until the safety check passes", WARN)
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("USB ID {}", d.id_text())).strong());
                ui.label(RichText::new(note).color(col));
            });
            ui.add_space(4.0);
        }
        if let Some(s) = self.status {
            ui.horizontal_wrapped(|ui| {
                stat(ui, "CONNECTION", if s.link == 1 { "Online".into() } else { "Asleep".into() }, if s.link == 1 { OK } else { WARN });
                let bat = match s.battery_status {
                    1 => format!("{}% (charging)", s.battery),
                    2 => "Full (charging)".into(),
                    _ => format!("{}%", s.battery),
                };
                let bc = if s.battery > 50 { OK } else if s.battery > 20 { WARN } else { BAD };
                stat(ui, "BATTERY", bat, bc);
                let dpi_v = self.settings.on_mouse.dpi.values.get(s.dpi_stage as usize).copied();
                let dpi_txt = match (dpi_v, self.settings.mouse_known) {
                    (Some(v), true) => format!("Stage {} · {}", s.dpi_stage + 1, v),
                    _ => format!("Stage {}", s.dpi_stage + 1),
                };
                stat(ui, "DPI", dpi_txt, Color32::WHITE);
                let rate = proto::rate_hz(s.rate).map(|h| format!("{h} Hz")).unwrap_or(format!("code {}", s.rate));
                stat(ui, "POLLING RATE", rate, Color32::WHITE);
                stat(ui, "LIGHTING", proto::light_mode_name(s.light_mode).replace(" (factory)", ""), Color32::WHITE);
                stat(ui, "SENSOR", proto::sensor_name(s.sensor), Color32::WHITE);
            });
            if let Some(t) = self.status_at {
                ui.label(RichText::new(format!("Updated {}s ago", t.elapsed().as_secs())).small().color(MUTED));
            }
        }
        ui.add_space(10.0);
        card(ui, |ui| {
            ui.label(RichText::new("What the app knows").strong());
            if self.settings.mouse_known {
                ui.label("The app has written every setting at least once, so its saved copy matches the mouse.");
            } else {
                ui.label("The mouse can't report its DPI values, colors or buttons back. Until you run Factory Reset (Profiles page) or apply a profile, the app assumes factory settings.");
            }
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.label(RichText::new("Coming later").strong());
            ui.label("Polling rate, sleep timer, sensor options and macros are read-only for now. They'll be added after each one is tested on a real mouse.");
            ui.label("Scripts will come later too. On Windows they will stay switched off while Riot Vanguard (League of Legends / VALORANT) is installed, because Vanguard runs all the time. That is on purpose, not a bug.");
            if self.vanguard {
                ui.label(RichText::new("Vanguard is running on this PC.").small().color(MUTED));
            }
            ui.label("Rapid-fire / auto-fire is never offered, to keep you on the right side of game rules.");
        });
    }

    // ------------------------------------------------------------ DPI
    fn page_dpi(&mut self, ui: &mut egui::Ui) {
        ui.heading("DPI");
        ui.label(RichText::new("Each Apply rewrites all stages at once. Values go up in steps of 100.").color(MUTED));
        ui.add_space(6.0);
        let current = self.status.map(|s| s.dpi_stage).unwrap_or(0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Stages switched on:");
                ui.add(egui::Slider::new(&mut self.dpi_edit.stages, 1..=8));
            });
            ui.add_space(4.0);
            egui::Grid::new("dpi_grid").num_columns(4).spacing([18.0, 10.0]).striped(false).show(ui, |ui| {
                ui.label(RichText::new("Stage").color(MUTED));
                ui.label(RichText::new("DPI").color(MUTED));
                ui.label(RichText::new("Color").color(MUTED));
                ui.label("");
                ui.end_row();
                for i in 0..8 {
                    let on = (i as u8) < self.dpi_edit.stages;
                    let name = RichText::new(format!("Stage {}", i + 1));
                    ui.label(if on { name.strong() } else { name.color(MUTED) });
                    ui.add_enabled(
                        on,
                        egui::DragValue::new(&mut self.dpi_edit.values[i])
                            .range(proto::DPI_MIN..=proto::DPI_MAX)
                            .speed(25.0)
                            .suffix(" DPI"),
                    );
                    ui.color_edit_button_srgb(&mut self.dpi_edit.colors[i]);
                    if i as u8 == current && self.status.is_some() {
                        ui.label(RichText::new("< in use now").color(OK));
                    } else {
                        ui.label("");
                    }
                    ui.end_row();
                }
            });
            for v in self.dpi_edit.values.iter_mut() {
                *v = proto::clamp_dpi(*v);
            }
        });
        ui.add_space(8.0);
        let saved = self.settings.on_mouse.dpi.clone();
        let values_changed = saved.values != self.dpi_edit.values || saved.stages != self.dpi_edit.stages;
        let colors_changed = saved.colors != self.dpi_edit.colors;
        ui.horizontal(|ui| {
            if ui.add_enabled(self.can_write() && values_changed, primary("Apply DPI values")).clicked() {
                let mut after = self.settings.on_mouse.clone();
                after.dpi.values = self.dpi_edit.values;
                after.dpi.stages = self.dpi_edit.stages;
                let mut d = after.dpi.clone();
                d.colors = saved.colors;
                self.write(Request::SetDpiValues(d, current), after, false);
            }
            if ui.add_enabled(self.can_write() && colors_changed, primary("Apply DPI colors")).clicked() {
                let mut after = self.settings.on_mouse.clone();
                after.dpi.colors = self.dpi_edit.colors;
                self.write(Request::SetDpiColors(after.dpi.clone()), after, false);
            }
            if ui.add_enabled(values_changed || colors_changed, egui::Button::new("Undo edits")).clicked() {
                self.dpi_edit = saved.clone();
            }
            if ui.button("Factory values").clicked() {
                self.dpi_edit = Dpi::default();
            }
        });
        self.write_blocked_note(ui);
        ui.label(RichText::new("Factory: 1200 · 1600 · 2400 · 3200 · 6400 · 16000 (6 stages).").small().color(MUTED));
    }

    // ------------------------------------------------------------ Lighting
    fn page_lighting(&mut self, ui: &mut egui::Ui) {
        ui.heading("Lighting");
        ui.label(RichText::new("Pick an effect. Solid color lets you choose the color. This mouse has no brightness or speed settings for its effects.").color(MUTED));
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (m, name) in proto::LIGHT_MODES {
                    let sel = self.light_edit.mode == *m;
                    let b = egui::Button::new(RichText::new(*name).color(if sel { Color32::WHITE } else { MUTED }))
                        .fill(if sel { ACCENT_SOFT } else { Color32::from_rgb(38, 41, 56) })
                        .min_size(egui::vec2(200.0, 34.0));
                    if ui.add(b).clicked() {
                        self.light_edit.mode = *m;
                    }
                }
            });
            if self.light_edit.mode == proto::LIGHT_SOLID {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Color:");
                    ui.color_edit_button_srgb(&mut self.light_edit.color);
                    ui.label(RichText::new(hexc(self.light_edit.color)).color(MUTED));
                    for (n, c) in [("Red", [255, 0, 0]), ("Green", [0, 255, 0]), ("Blue", [0, 0, 255]), ("White", [255, 255, 255]), ("Purple", [160, 0, 255])] {
                        if ui.small_button(n).clicked() {
                            self.light_edit.color = c;
                        }
                    }
                });
            }
        });
        ui.add_space(8.0);
        let saved = self.settings.on_mouse.lighting;
        let changed = saved != self.light_edit;
        ui.horizontal(|ui| {
            if ui.add_enabled(self.can_write() && changed, primary("Apply lighting")).clicked() {
                let mut after = self.settings.on_mouse.clone();
                after.lighting = self.light_edit;
                self.write(Request::SetLighting(self.light_edit), after, false);
            }
            if ui.add_enabled(changed, egui::Button::new("Undo edits")).clicked() {
                self.light_edit = saved;
            }
            if ui.button("Factory (Colorful breath)").clicked() {
                self.light_edit = Lighting::default();
            }
        });
        self.write_blocked_note(ui);
        if let Some(s) = self.status {
            ui.label(RichText::new(format!("The mouse reports: {}", proto::light_mode_name(s.light_mode))).small().color(MUTED));
        }
    }

    // ------------------------------------------------------------ Buttons
    fn page_buttons(&mut self, ui: &mut egui::Ui) {
        ui.heading("Buttons");
        ui.label(RichText::new("Each Apply rewrites all 18 buttons at once. Not sure which button is which? Change one, press it, then put it back.").color(MUTED));
        ui.add_space(6.0);
        if !self.buttons_allowed() {
            card(ui, |ui| {
                ui.label(RichText::new("Buttons are off for this mouse").strong().color(WARN));
                ui.label(crate::device::BUTTONS_OFF);
            });
            ui.add_space(6.0);
        }
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Main clicks").strong());
                if self.main_clicks_unlocked {
                    ui.label(RichText::new("Right and middle click are UNLOCKED.").color(WARN));
                    if ui.button("Lock again").clicked() {
                        self.main_clicks_unlocked = false;
                        self.backup_mouse_ok = false;
                    }
                } else {
                    ui.label(RichText::new("Right and middle click are locked so you can't lose them by accident.").color(MUTED));
                    if ui.button("Unlock…").clicked() {
                        self.confirm = Some(Confirm::UnlockMainClicks);
                    }
                }
            });
            ui.label(RichText::new("Left click is always locked.").small().color(MUTED));
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            egui::Grid::new("btn_grid").num_columns(3).spacing([14.0, 8.0]).show(ui, |ui| {
                for i in 0..18 {
                    let locked = i == proto::LEFT_CLICK_BUTTON
                        || (proto::MAIN_CLICK_BUTTONS.contains(&i) && !self.main_clicks_unlocked);
                    let changed = self.buttons_edit[i] != self.settings.on_mouse.buttons[i];
                    let mut label = RichText::new(proto::button_label(i));
                    if changed {
                        label = label.color(WARN);
                    }
                    ui.label(label);
                    if locked {
                        ui.label(RichText::new(format!("Locked: {}", proto::code_name(&self.buttons_edit[i]))).color(MUTED));
                    } else {
                        self.button_picker(ui, i);
                    }
                    if !locked && self.buttons_edit[i] != proto::FACTORY_BUTTONS[i] {
                        if ui.small_button("Factory").clicked() {
                            self.buttons_edit[i] = proto::FACTORY_BUTTONS[i];
                        }
                    } else {
                        ui.label("");
                    }
                    ui.end_row();
                }
            });
        });
        ui.add_space(8.0);
        let saved = self.settings.on_mouse.buttons;
        let changed = saved != self.buttons_edit;
        let main_changed = proto::MAIN_CLICK_BUTTONS.iter().any(|&i| saved[i] != self.buttons_edit[i]);
        ui.horizontal(|ui| {
            let allowed = self.can_write_buttons() && changed && (!main_changed || self.backup_mouse_ok);
            if ui.add_enabled(allowed, primary("Apply buttons")).clicked() {
                let mut after = self.settings.on_mouse.clone();
                after.buttons = self.buttons_edit;
                self.write(Request::SetButtons(Box::new(self.buttons_edit)), after, false);
            }
            if ui.add_enabled(changed, egui::Button::new("Undo edits")).clicked() {
                self.buttons_edit = saved;
            }
            if ui.button("Factory map").clicked() {
                self.buttons_edit = proto::FACTORY_BUTTONS;
            }
        });
        self.write_blocked_note(ui);
        ui.label(RichText::new("Button 10's factory setting is a special repeat key. The app keeps it if you leave it alone, but never offers rapid-fire for any button.").small().color(MUTED));
    }

    fn button_picker(&mut self, ui: &mut egui::Ui, i: usize) {
        let current = proto::code_name(&self.buttons_edit[i]);
        egui::ComboBox::from_id_salt(("btn", i))
            .width(240.0)
            .selected_text(current)
            .show_ui(ui, |ui| {
                ui.set_min_width(260.0);
                let mut last_cat = "";
                for (cat, name, code) in proto::PRESETS {
                    if *cat != last_cat {
                        ui.label(RichText::new(*cat).small().color(ACCENT));
                        last_cat = cat;
                    }
                    if ui.selectable_label(self.buttons_edit[i] == *code, *name).clicked() {
                        self.buttons_edit[i] = *code;
                    }
                }
                ui.separator();
                ui.label(RichText::new("Keyboard key").small().color(ACCENT));
                ui.horizontal(|ui| {
                    for (bit, n) in [(1u8, "Ctrl"), (2, "Shift"), (4, "Alt"), (8, "Win")] {
                        let mut on = self.key_mods[i] & bit != 0;
                        if ui.checkbox(&mut on, n).changed() {
                            if on { self.key_mods[i] |= bit } else { self.key_mods[i] &= !bit }
                        }
                    }
                });
                egui::ComboBox::from_id_salt(("key", i))
                    .selected_text(proto::key_name(self.key_code[i]))
                    .height(300.0)
                    .show_ui(ui, |ui| {
                        for (k, n) in proto::KEYS {
                            ui.selectable_value(&mut self.key_code[i], *k, *n);
                        }
                    });
                let preview = {
                    let m = proto::modifier_text(self.key_mods[i]);
                    let k = proto::key_name(self.key_code[i]);
                    if m.is_empty() { k } else { format!("{m}+{k}") }
                };
                if ui.button(format!("Use key: {preview}")).clicked() {
                    self.buttons_edit[i] = [112, self.key_mods[i], self.key_code[i]];
                }
            });
    }

    // ------------------------------------------------------------ Profiles
    fn page_profiles(&mut self, ui: &mut egui::Ui) {
        ui.heading("Profiles");
        ui.label(RichText::new("Save your whole setup (lighting, DPI, colors, buttons) and put it back any time. Profiles can be shared with friends as .json files.").color(MUTED));
        self.buttons_off_note(ui);
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.label(RichText::new("Save what's on the mouse now").strong());
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.profile_name).hint_text("Profile name").desired_width(240.0));
                if ui.add_enabled(!self.profile_name.trim().is_empty(), primary("Save profile")).clicked() {
                    match store::save_profile(&self.profile_name, &self.settings.on_mouse) {
                        Ok(_) => {
                            self.toast(format!("Saved profile \"{}\"", store::safe_name(&self.profile_name)), true);
                            self.profile_name.clear();
                            self.profiles = store::list_profiles();
                        }
                        Err(e) => self.toast(format!("Couldn't save: {e}"), false),
                    }
                }
            });
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Saved profiles").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Import file…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("SM809 profile", &["json"]).pick_file() {
                            match store::load_profile_file(&p) {
                                Ok(pr) => match store::save_profile(&pr.name, &pr.setup) {
                                    Ok(_) => {
                                        self.profiles = store::list_profiles();
                                        self.toast(format!("Imported \"{}\"", pr.name), true);
                                    }
                                    Err(e) => self.toast(e, false),
                                },
                                Err(e) => self.toast(e, false),
                            }
                        }
                    }
                    if ui.button("Open folder").clicked() {
                        let _ = std::fs::create_dir_all(store::profiles_dir());
                        open_folder(&store::profiles_dir());
                    }
                });
            });
            if self.profiles.is_empty() {
                ui.label(RichText::new("No profiles yet.").color(MUTED));
            }
            let names = self.profiles.clone();
            for name in names {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&name).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(self.can_write_buttons(), primary("Apply to mouse")).clicked() {
                            match store::load_profile(&name) {
                                Ok(p) => self.confirm = Some(Confirm::ApplyProfile(name.clone(), p.setup)),
                                Err(e) => self.toast(e, false),
                            }
                        }
                        if ui.button("Export…").clicked() {
                            if let Ok(p) = store::load_profile(&name) {
                                if let Some(dst) = rfd::FileDialog::new().set_file_name(format!("{name}.json")).save_file() {
                                    let json = serde_json::to_string_pretty(&p).unwrap_or_default();
                                    match std::fs::write(&dst, json) {
                                        Ok(_) => self.toast("Exported", true),
                                        Err(e) => self.toast(format!("Export failed: {e}"), false),
                                    }
                                }
                            }
                        }
                    });
                });
            }
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.label(RichText::new("Factory Reset").strong().color(WARN));
            ui.label("Writes the factory setup to the mouse: Colorful breath lighting, factory DPI (1200 / 1600 / 2400 / 3200 / 6400 / 16000), factory stage colors and the factory button map. Anything custom on the mouse is replaced.");
            if ui.add_enabled(self.can_write_buttons(), egui::Button::new(RichText::new("Factory Reset…").strong()).fill(Color32::from_rgb(110, 60, 20))).clicked() {
                self.confirm = Some(Confirm::FactoryReset);
            }
            self.write_blocked_note(ui);
            self.buttons_off_note(ui);
        });
    }

    // ------------------------------------------------------------ Settings
    fn page_settings(&mut self, ui: &mut egui::Ui) {
        ui.heading("Settings");
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.label(RichText::new("Background").strong());
            ui.label(RichText::new("Pick any picture (PNG, JPG, WEBP) or an animated GIF. GIFs play.").color(MUTED));
            ui.horizontal(|ui| {
                if ui.add(primary("Choose picture…")).clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Pictures and GIFs", &["png", "jpg", "jpeg", "webp", "gif"])
                        .pick_file()
                    {
                        self.set_background(ui.ctx(), &p);
                    }
                }
                if ui.add_enabled(self.bg.is_some(), egui::Button::new("Clear background")).clicked() {
                    self.bg = None;
                    self.settings.background = None;
                    self.save();
                }
            });
            if let Some(b) = &self.bg {
                let kind = if b.is_animated() { format!("animated GIF, {} frames", b.frame_count()) } else { "still picture".into() };
                ui.label(RichText::new(format!("Using a {kind} ({}×{}).", b.size[0], b.size[1])).small().color(MUTED));
            }
            if let Some(e) = &self.bg_err {
                ui.label(RichText::new(e).color(BAD));
            }
            ui.horizontal(|ui| {
                ui.label("Darken:");
                if ui.add(egui::Slider::new(&mut self.settings.background_dim, 0.0..=0.95).show_value(false)).drag_stopped() {
                    self.save();
                }
                ui.label(RichText::new(format!("{}%", (self.settings.background_dim * 100.0).round())).color(MUTED));
            });
            ui.label(RichText::new("Darker keeps the text easy to read.").small().color(MUTED));
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.label(RichText::new("Safety").strong());
            ui.label("• Configure, then close. No background service, no tray icon, no driver.");
            ui.label("• Talks only to the SM809 Pro 2.4G dongle (04F3:809F). It ignores every other device.");
            ui.label("• Never touches games, game files or other programs. Never updates firmware.");
            ui.label("• Won't apply settings while Easy Anti-Cheat, BattlEye, League or VALORANT is open.");
            ui.label("• No rapid-fire or auto-fire, ever.");
            ui.label("• This app isn't signed, so Windows SmartScreen may warn the first time: click \"More info\", then \"Run anyway\".");
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.label(RichText::new("App data").strong());
            ui.label(RichText::new(store::data_dir().display().to_string()).small().color(MUTED));
            if ui.button("Open folder").clicked() {
                let _ = std::fs::create_dir_all(store::data_dir());
                open_folder(&store::data_dir());
            }
        });
        ui.add_space(6.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::Image::from_texture(&self.logo).fit_to_exact_size(egui::vec2(72.0, 72.0)));
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("About SM809 Control").strong());
                    ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                    ui.label(RichText::new("Open-source settings app for the SOLAKAKA SM809 Pro mouse. Not affiliated with SOLAKAKA.").color(MUTED));
                });
            });
        });
    }

    fn set_background(&mut self, ctx: &egui::Context, src: &std::path::Path) {
        // keep our own copy so moving/deleting the original doesn't break it
        let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "png".into());
        let _ = std::fs::create_dir_all(store::data_dir());
        let dst = store::data_dir().join(format!("background.{ext}"));
        let use_path = match std::fs::copy(src, &dst) {
            Ok(_) => dst,
            Err(_) => src.to_path_buf(),
        };
        match Background::load(ctx, &use_path) {
            Ok(b) => {
                self.bg = Some(b);
                self.bg_err = None;
                self.settings.background = Some(use_path);
                self.save();
            }
            Err(e) => self.bg_err = Some(e),
        }
    }

    // ------------------------------------------------------------ dialogs
    fn modals(&mut self, ctx: &egui::Context) {
        if !self.settings.accepted_first_run {
            egui::Modal::new(egui::Id::unique("first_run")).show(ctx, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Image::from_texture(&self.logo).fit_to_exact_size(egui::vec2(56.0, 56.0)));
                    ui.add_space(8.0);
                    ui.heading("Welcome to SM809 Control");
                });
                ui.add_space(4.0);
                ui.label("Before you start:");
                ui.label("• The mouse can't tell the app its DPI values, colors or button map. The app keeps its own copy of everything it writes.");
                ui.label("• Until you change something, the app assumes the mouse has factory settings. Running Factory Reset (Profiles page) replaces whatever is on the mouse now with factory settings.");
                ui.label("• Change one thing at a time. Keep a second mouse plugged in when you change buttons.");
                ui.label("• Settings are saved on the mouse itself, so you can close this app before gaming.");
                ui.label("• If Windows SmartScreen warned you: that's because the app isn't signed. \"More info\", then \"Run anyway\" is expected.");
                ui.add_space(6.0);
                ui.checkbox(&mut self.first_run_ack, "I understand");
                ui.add_space(4.0);
                if ui.add_enabled(self.first_run_ack, primary("Continue")).clicked() {
                    self.settings.accepted_first_run = true;
                    self.save();
                }
            });
            return;
        }
        let Some(c) = self.confirm.take() else { return };
        let mut keep = true;
        match &c {
            Confirm::FactoryReset => {
                egui::Modal::new(egui::Id::unique("factory")).show(ctx, |ui| {
                    ui.set_width(460.0);
                    ui.heading("Factory Reset?");
                    ui.label("This replaces the lighting, DPI values, DPI colors and all 18 buttons on the mouse with factory settings.");
                    ui.horizontal(|ui| {
                        if ui.add(primary("Reset to factory")).clicked() {
                            keep = false;
                            self.do_factory_reset();
                        }
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            Confirm::ApplyProfile(name, setup) => {
                let (name, setup) = (name.clone(), setup.clone());
                egui::Modal::new(egui::Id::unique("apply_profile")).show(ctx, |ui| {
                    ui.set_width(460.0);
                    ui.heading(format!("Apply \"{name}\"?"));
                    ui.label("This rewrites lighting, DPI, colors and all buttons on the mouse.");
                    let main_diff = proto::MAIN_CLICK_BUTTONS.iter().any(|&i| setup.buttons[i] != proto::FACTORY_BUTTONS[i]);
                    if main_diff {
                        ui.label(RichText::new("This profile changes right or middle click. Plug in a backup mouse first.").color(WARN));
                    }
                    ui.horizontal(|ui| {
                        if ui.add(primary("Apply")).clicked() {
                            keep = false;
                            self.light_edit = setup.lighting;
                            self.dpi_edit = setup.dpi.clone();
                            self.buttons_edit = setup.buttons;
                            self.write(
                                Request::ApplyAll { lighting: setup.lighting, dpi: setup.dpi.clone(), buttons: Box::new(setup.buttons) },
                                setup.clone(),
                                true,
                            );
                        }
                        if ui.button("Cancel").clicked() {
                            keep = false;
                        }
                    });
                });
            }
            Confirm::UnlockMainClicks => {
                egui::Modal::new(egui::Id::unique("unlock")).show(ctx, |ui| {
                    ui.set_width(480.0);
                    ui.heading("Unlock right and middle click?");
                    ui.label("If you remap these by mistake you could lose an important click.");
                    ui.label(RichText::new("Plug in a backup mouse first, so you can always fix it.").strong().color(WARN));
                    ui.checkbox(&mut self.backup_mouse_ok, "A backup mouse is plugged in");
                    ui.horizontal(|ui| {
                        if ui.add_enabled(self.backup_mouse_ok, primary("Unlock")).clicked() {
                            self.main_clicks_unlocked = true;
                            keep = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.backup_mouse_ok = false;
                            keep = false;
                        }
                    });
                });
            }
        }
        if keep {
            self.confirm = Some(c);
        }
    }
}

use crate::guard;

fn load_logo(ctx: &egui::Context) -> TextureHandle {
    let img = image::load_from_memory(include_bytes!("../assets/icon-256.png"))
        .expect("app icon")
        .to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    ctx.load_texture(
        "app-logo",
        ColorImage::from_rgba_unmultiplied(size, img.as_raw()),
        TextureOptions::LINEAR,
    )
}

fn open_folder(p: &std::path::Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}
