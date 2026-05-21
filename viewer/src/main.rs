//! Native viewer for the Claude usage data the local server records.
//! A "mini me" of the on-page usage bar, plus a Config/details pane and a
//! compact always-on-top mini mode. Embeds the server on a background thread,
//! so `cargo run` here serves the extension and shows the GUI at once.

use eframe::egui;
use serde::Deserialize;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn home() -> PathBuf {
    env::var("HOME")
        .or_else(|_| env::var("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn base_dir() -> PathBuf {
    home().join(".local").join("local-ext")
}

fn config_path() -> PathBuf {
    env::var("LOCAL_EXT_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| base_dir().join("config.conf"))
}

// ---- palette (sampled from claude.ai dark) ---------------------------------

const BG: egui::Color32 = egui::Color32::from_rgb(38, 38, 36);
const BRIGHT: egui::Color32 = egui::Color32::from_rgb(236, 236, 233);
const HEAD: egui::Color32 = egui::Color32::from_rgb(201, 201, 196);
const DIM: egui::Color32 = egui::Color32::from_rgb(142, 142, 137);
const FAINT: egui::Color32 = egui::Color32::from_rgb(110, 110, 105);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(45, 127, 249);
const TRACK: egui::Color32 = egui::Color32::from_rgb(78, 78, 74);
const OK_C: egui::Color32 = egui::Color32::from_rgb(90, 180, 120);
const WARN_C: egui::Color32 = egui::Color32::from_rgb(210, 150, 70);

// Fixed side columns -> every bar is the same width (a 3-col grid: label | bar | value).
const LABEL_W: f32 = 132.0;
const VALUE_W: f32 = 104.0;

// ---- shared config.conf (key=value) ----------------------------------------

#[derive(Clone)]
struct Config {
    port: String,
    out: String,
    target_url: String,
    server_url: String,
    interval_minutes: String,
    extra_when_usage: bool,    // show the money meter when percent meters are present
    extra_when_no_usage: bool, // show the money meter when no percent meters are detected
    mini_bg: egui::Color32,
    mini_bar: egui::Color32,
    mini_text: egui::Color32,
    mini_track: egui::Color32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            port: "7777".into(),
            out: base_dir().join("claude_usage.json").display().to_string(),
            target_url: "https://claude.ai/new#settings/usage".into(),
            server_url: "http://localhost:7777/usage".into(),
            interval_minutes: "1".into(),
            extra_when_usage: true,
            extra_when_no_usage: true,
            mini_bg: BG,
            mini_bar: ACCENT,
            mini_text: BRIGHT,
            mini_track: TRACK,
        }
    }
}

fn parse_hex(s: &str) -> Option<egui::Color32> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(egui::Color32::from_rgb(r, g, b))
}

fn to_hex(c: egui::Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

fn load_config() -> Config {
    let mut c = Config::default();
    if let Ok(s) = fs::read_to_string(config_path()) {
        for line in s.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let v = v.trim().to_string();
                match k.trim() {
                    "port" => c.port = v,
                    "out" => c.out = v,
                    "target_url" => c.target_url = v,
                    "server_url" => c.server_url = v,
                    "interval_minutes" => c.interval_minutes = v,
                    "extra_when_usage" => c.extra_when_usage = v.eq_ignore_ascii_case("true"),
                    "extra_when_no_usage" => c.extra_when_no_usage = v.eq_ignore_ascii_case("true"),
                    "mini_bg" => if let Some(col) = parse_hex(&v) { c.mini_bg = col },
                    "mini_bar" => if let Some(col) = parse_hex(&v) { c.mini_bar = col },
                    "mini_text" => if let Some(col) = parse_hex(&v) { c.mini_text = col },
                    "mini_track" => if let Some(col) = parse_hex(&v) { c.mini_track = col },
                    _ => {}
                }
            }
        }
    }
    c
}

fn save_config(c: &Config) -> std::io::Result<()> {
    let p = config_path();
    if let Some(d) = p.parent() {
        let _ = fs::create_dir_all(d);
    }
    let body = format!(
        "# local-ext config — the server and the egui viewer both read this.\n\
         # Env vars (LOCAL_EXT_PORT, LOCAL_EXT_OUT) override the server.\n\
         port={}\n\
         out={}\n\
         target_url={}\n\
         server_url={}\n\
         interval_minutes={}\n\
         extra_when_usage={}\n\
         extra_when_no_usage={}\n\
         mini_bg={}\n\
         mini_bar={}\n\
         mini_text={}\n\
         mini_track={}\n",
        c.port,
        c.out,
        c.target_url,
        c.server_url,
        c.interval_minutes,
        c.extra_when_usage,
        c.extra_when_no_usage,
        to_hex(c.mini_bg),
        to_hex(c.mini_bar),
        to_hex(c.mini_text),
        to_hex(c.mini_track)
    );
    fs::write(p, body)
}

// ---- data record ------------------------------------------------------------

#[derive(Deserialize, Default, Clone)]
struct Meter {
    key: Option<String>,
    label: Option<String>,
    kind: Option<String>, // "percent" | "money"
    percent: Option<f64>,
    curr: Option<f64>,
    max: Option<f64>,
    #[serde(rename = "resetsAt")]
    resets_at: Option<String>,
}

#[derive(Deserialize, Default, Clone)]
struct Record {
    ts: Option<String>,
    percent: Option<f64>,
    curr: Option<f64>,
    max: Option<f64>,
    meters: Option<Vec<Meter>>,
    plan: Option<String>,
    session: Option<String>,
}

// ---- formatting helpers -----------------------------------------------------

fn money(v: f64) -> String {
    if v.fract().abs() < 1e-9 {
        format!("${}", v as i64)
    } else {
        format!("${:.2}", v)
    }
}

fn frac_of(m: &Meter) -> f32 {
    match m.percent {
        Some(p) => (p / 100.0) as f32,
        None => match (m.curr, m.max) {
            (Some(c), Some(mx)) if mx > 0.0 => (c / mx) as f32,
            _ => 0.0,
        },
    }
}

fn rel_age_secs(ts: &str) -> Option<i64> {
    let when = chrono::DateTime::parse_from_rfc3339(ts).ok()?;
    Some(chrono::Utc::now().timestamp() - when.timestamp())
}

/// Relative for the first hour ("30s ago", "5m ago"), then local clock time.
fn ago(ts: &str) -> String {
    match rel_age_secs(ts) {
        Some(s) if s < 5 => "just now".into(),
        Some(s) if s < 60 => format!("{s}s ago"),
        Some(s) if s < 3600 => format!("{}m ago", s / 60),
        Some(_) => chrono::DateTime::parse_from_rfc3339(ts)
            .map(|d| d.with_timezone(&chrono::Local).format("%I:%M %p").to_string())
            .unwrap_or_else(|_| ts.into()),
        None => ts.into(),
    }
}

/// Compact "resets 2h5m" for mini mode.
fn resets_compact(reset_at: &str) -> Option<String> {
    let when = chrono::DateTime::parse_from_rfc3339(reset_at).ok()?;
    let secs = when.timestamp() - chrono::Utc::now().timestamp();
    if secs <= 0 {
        return Some("resets now".into());
    }
    let (d, h, m) = (secs / 86400, (secs % 86400) / 3600, (secs % 3600) / 60);
    Some(if d > 0 {
        format!("resets {d}d{h}h")
    } else if h > 0 {
        format!("resets {h}h{m}m")
    } else {
        format!("resets {}m", m.max(1))
    })
}

/// Live "Resets in 2h 5m" from an RFC3339 timestamp.
fn resets_in(reset_at: &str) -> Option<String> {
    let when = chrono::DateTime::parse_from_rfc3339(reset_at).ok()?;
    let secs = when.timestamp() - chrono::Utc::now().timestamp();
    if secs <= 0 {
        return Some("Resets now".into());
    }
    let (d, h, m) = (secs / 86400, (secs % 86400) / 3600, (secs % 3600) / 60);
    Some(if d > 0 {
        format!("Resets in {d}d {h}h")
    } else if h > 0 {
        format!("Resets in {h}h {m}m")
    } else {
        format!("Resets in {}m", m.max(1))
    })
}

// Compact label for mini mode: the configured `key` if any, else first word.
fn short_label(m: &Meter) -> String {
    match m.key.as_deref() {
        Some(k) if !k.is_empty() => k.to_string(),
        _ => m
            .label
            .as_deref()
            .unwrap_or("")
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string(),
    }
}

// ---- the bar: thin rounded pill, fill on a track, no text inside ------------

fn usage_bar_c(ui: &mut egui::Ui, width: f32, frac: f32, fill_c: egui::Color32, track_c: egui::Color32) {
    let height = 9.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let radius = egui::Rounding::same(height * 0.5);
    ui.painter().rect_filled(rect, radius, track_c);
    let w = rect.width() * frac.clamp(0.0, 1.0);
    if w > 1.0 {
        let fill = egui::Rect::from_min_size(rect.min, egui::vec2(w, height));
        ui.painter().rect_filled(fill, radius, fill_c);
    }
}

fn usage_bar(ui: &mut egui::Ui, width: f32, frac: f32) {
    usage_bar_c(ui, width, frac, ACCENT, TRACK);
}

/// One full row: label (+ resets) | uniform bar | value, as a 3-column grid.
fn meter_row(ui: &mut egui::Ui, m: &Meter) {
    let is_money = m.kind.as_deref() == Some("money");
    let detail = if is_money { None } else { m.resets_at.as_deref().and_then(resets_in) };
    let right = if is_money {
        match (m.curr, m.max) {
            (Some(c), Some(mx)) => format!("{} / {}", money(c), money(mx)),
            _ => m.percent.map(|p| format!("{:.0}%", p)).unwrap_or_default(),
        }
    } else {
        m.percent.map(|p| format!("{:.0}% used", p)).unwrap_or_else(|| "—".into())
    };
    let frac = frac_of(m);

    ui.horizontal(|ui| {
        let sp = ui.spacing().item_spacing.x;
        // column 1: label (+ resets), fixed width
        ui.vertical(|ui| {
            ui.set_width(LABEL_W);
            ui.label(egui::RichText::new(m.label.clone().unwrap_or_default()).color(BRIGHT).size(15.0));
            if let Some(d) = &detail {
                ui.label(egui::RichText::new(d).color(DIM).size(12.0));
            }
        });
        // column 2: bar — uniform across rows because both side columns are fixed
        let bar_w = (ui.available_width() - VALUE_W - 2.0 * sp).max(40.0);
        usage_bar(ui, bar_w, frac);
        // column 3: value, fixed width, right-aligned
        ui.allocate_ui_with_layout(
            egui::vec2(VALUE_W, 16.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| ui.label(egui::RichText::new(right).color(DIM).size(13.0)),
        );
    });
}

/// One mini-mode div: top line = label + bar + value, secondary line = reset.
fn mini_meter(ui: &mut egui::Ui, m: &Meter, text_c: egui::Color32, bar_c: egui::Color32, track_c: egui::Color32) {
    let sec = text_c.gamma_multiply(0.6);
    let val = if m.kind.as_deref() == Some("money") {
        match (m.curr, m.max) {
            (Some(c), Some(mx)) => format!("{}/{}", money(c), money(mx)),
            _ => m.percent.map(|p| format!("{:.0}%", p)).unwrap_or_default(),
        }
    } else {
        m.percent.map(|p| format!("{:.0}%", p)).unwrap_or_default()
    };
    // Secondary line: percent meters show their reset; money meters show % used,
    // so a money-only mini still has a balanced two-line div.
    let secondary = if m.kind.as_deref() == Some("money") {
        m.percent.map(|p| format!("{:.0}% used", p))
    } else {
        m.resets_at.as_deref().and_then(resets_compact)
    };
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(short_label(m)).color(sec).size(11.0));
            usage_bar_c(ui, 52.0, frac_of(m), bar_c, track_c);
            ui.label(egui::RichText::new(val).color(text_c).size(11.0));
        });
        if let Some(s) = secondary {
            ui.label(egui::RichText::new(s).color(sec).size(9.5));
        }
    });
}

// ---- app --------------------------------------------------------------------

struct UsageApp {
    config: Config,
    record: Option<Record>,
    count: usize,
    last_poll: Instant,
    status: String,
    editing: bool,
    mini: bool,
    applied_mini: Option<bool>,
}

impl UsageApp {
    fn new() -> Self {
        let config = load_config();
        if !config_path().exists() {
            let _ = save_config(&config);
        }
        // Embed the server so running just the viewer also serves the extension.
        // If a standalone server already holds the port, this thread logs and exits.
        {
            let port = config.port.parse::<u16>().unwrap_or(7777);
            let out = PathBuf::from(&config.out);
            std::thread::spawn(move || {
                if let Err(e) = local_ext_server::serve(port, out) {
                    eprintln!("embedded server not started ({e}); is one already running?");
                }
            });
        }
        let mut app = UsageApp {
            config,
            record: None,
            count: 0,
            last_poll: Instant::now() - Duration::from_secs(60),
            status: String::new(),
            editing: false,
            mini: false,
            applied_mini: Some(false), // matches the initial NativeOptions, so no startup resize
        };
        app.poll();
        app
    }

    fn poll(&mut self) {
        let path = PathBuf::from(&self.config.out);
        match fs::read_to_string(&path) {
            Ok(s) => match serde_json::from_str::<Vec<Record>>(&s) {
                Ok(arr) => {
                    self.count = arr.len();
                    self.record = arr.into_iter().last();
                    self.status = format!("read {} records", self.count);
                }
                Err(e) => self.status = format!("parse error: {e}"),
            },
            Err(_) => self.status = format!("no data file yet at {}", path.display()),
        }
        self.last_poll = Instant::now();
    }

    /// Which meters to actually draw, honoring the extra-usage toggles.
    fn display_meters(&self, r: &Record) -> Vec<Meter> {
        let meters = r.meters.clone().unwrap_or_default();
        if meters.is_empty() {
            if r.percent.is_some() || r.curr.is_some() {
                return vec![Meter {
                    key: None,
                    label: Some(r.session.clone().unwrap_or_else(|| "Current session".into())),
                    kind: Some(if r.curr.is_some() && r.max.is_some() { "money" } else { "percent" }.into()),
                    percent: r.percent,
                    curr: r.curr,
                    max: r.max,
                    resets_at: None,
                }];
            }
            return vec![];
        }
        // Usage meters are "percent" kind; the extra-usage meter is "money".
        let has_usage = meters.iter().any(|m| m.kind.as_deref() == Some("percent"));
        let show_extra = if has_usage { self.config.extra_when_usage } else { self.config.extra_when_no_usage };
        meters
            .into_iter()
            .filter(|m| m.kind.as_deref() != Some("money") || show_extra)
            .collect()
    }

    fn apply_window_mode(&self, ctx: &egui::Context) {
        use egui::ViewportCommand as V;
        if self.mini {
            ctx.send_viewport_cmd(V::Decorations(false));
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::AlwaysOnTop));
            // Drop the min first, or the strip can't shrink below the normal min height.
            ctx.send_viewport_cmd(V::MinInnerSize(egui::vec2(200.0, 28.0)));
            ctx.send_viewport_cmd(V::InnerSize(egui::vec2(560.0, 44.0)));
        } else {
            ctx.send_viewport_cmd(V::Decorations(true));
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::Normal));
            ctx.send_viewport_cmd(V::MinInnerSize(egui::vec2(360.0, 120.0)));
            ctx.send_viewport_cmd(V::InnerSize(egui::vec2(520.0, 340.0)));
        }
    }
}

impl eframe::App for UsageApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.last_poll.elapsed() >= Duration::from_secs(2) {
            self.poll();
        }
        if self.applied_mini != Some(self.mini) {
            self.apply_window_mode(ctx);
            self.applied_mini = Some(self.mini);
        }

        let margin = if self.mini { 4.0 } else { 20.0 };
        let fill = if self.mini { self.config.mini_bg } else { BG };
        let frame = egui::Frame::central_panel(&ctx.style()).fill(fill).inner_margin(margin);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            if self.mini {
                self.mini_ui(ui);
            } else {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.full_ui(ui));
            }
        });

        ctx.request_repaint_after(Duration::from_secs(1)); // keep relative times / resets fresh
    }
}

impl UsageApp {
    fn mini_ui(&mut self, ui: &mut egui::Ui) {
        // Whole strip is a drag handle (no title bar in mini); double-click exits.
        let bg = ui.interact(ui.max_rect(), egui::Id::new("mini-drag"), egui::Sense::click_and_drag());
        if bg.dragged() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            self.mini = false;
        }

        let r = self.record.clone().unwrap_or_default();
        let display = self.display_meters(&r);
        let text_c = self.config.mini_text;
        let bar_c = self.config.mini_bar;
        let track_c = self.config.mini_track;
        let sec = text_c.gamma_multiply(0.6);
        ui.horizontal(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.spacing_mut().item_spacing.x = 10.0;

            // Reserve the exit button on the right; meters scroll in what's left.
            let btn_w = 26.0;
            let content_w = (ui.available_width() - btn_w - 10.0).max(40.0);

            egui::ScrollArea::horizontal()
                .drag_to_scroll(false) // keep drag for moving the window; scroll via wheel/trackpad
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .auto_shrink([false, false])
                .max_width(content_w)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if display.is_empty() {
                            ui.label(egui::RichText::new("no usage data").color(sec).size(11.0));
                        }
                        for (i, m) in display.iter().enumerate() {
                            if i > 0 {
                                ui.separator(); // vertical bar between divs
                            }
                            mini_meter(ui, m, text_c, bar_c, track_c);
                        }
                        // info div: when it was last checked
                        if let Some(ts) = &r.ts {
                            ui.separator();
                            ui.vertical(|ui| {
                                ui.label(egui::RichText::new(ago(ts)).color(text_c).size(11.0));
                                ui.label(egui::RichText::new("checked").color(sec).size(9.5));
                            });
                        }
                    });
                });

            // exit button: pinned to the right, outside the scroll area, always visible
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("×").on_hover_text("exit mini (or double-click the strip)").clicked() {
                    self.mini = false;
                }
            });
        });
    }

    fn full_ui(&mut self, ui: &mut egui::Ui) {
        let r = self.record.clone().unwrap_or_default();

        // header: "Plan usage limits" + the plan label
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Plan usage limits").color(HEAD).size(19.0).strong());
            if let Some(plan) = &r.plan {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(plan).color(DIM).size(15.0));
            }
        });
        ui.add_space(10.0);

        self.extension_status(ui, &r);
        ui.add_space(12.0);

        let display = self.display_meters(&r);
        if display.is_empty() {
            ui.label(egui::RichText::new("no usage data").color(DIM).size(14.0));
        } else {
            for (i, m) in display.iter().enumerate() {
                if i > 0 {
                    ui.add_space(14.0);
                }
                meter_row(ui, m);
            }
        }

        ui.add_space(8.0);
        if let Some(ts) = &r.ts {
            ui.label(egui::RichText::new(format!("updated {}", ago(ts))).color(FAINT).size(11.0));
        }

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Open usage page").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(self.config.target_url.clone()));
            }
            if ui.button("Mini mode").clicked() {
                self.mini = true;
            }
        });

        ui.add_space(6.0);
        ui.separator();
        self.config_pane(ui);
    }

    /// Infer extension health from how fresh the latest record is.
    fn extension_status(&self, ui: &mut egui::Ui, r: &Record) {
        let ts = r.ts.as_deref();
        let age = ts.and_then(rel_age_secs);
        let agos = ts.map(ago).unwrap_or_default();
        let (txt, col, healthy) = match age {
            Some(s) if s < 180 => (format!("● extension active · scraped {agos}"), OK_C, true),
            Some(_) => (format!("● extension stale · last scrape {agos}"), WARN_C, false),
            None => ("● no data received yet".to_string(), WARN_C, false),
        };
        ui.label(egui::RichText::new(txt).color(col).size(12.0));
        if !healthy {
            ui.label(
                egui::RichText::new(format!(
                    "Load it at chrome://extensions (Developer mode → Load unpacked → the extension/ \
                     folder), set its Options 'server URL' to {}, then open the popup and press \
                     Scrape now.",
                    self.config.server_url
                ))
                .color(FAINT)
                .size(10.0),
            );
        }
    }

    fn config_pane(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Config / details")
            .default_open(false)
            .show(ui, |ui| {
                ui.label(egui::RichText::new(format!("config: {}", config_path().display())).color(FAINT).size(11.0));
                ui.label(egui::RichText::new(format!("server: {} (embedded)", self.config.server_url)).color(FAINT).size(11.0));
                ui.label(egui::RichText::new(&self.status).color(FAINT).size(11.0));
                ui.add_space(6.0);

                // Extra-usage toggles — live, and persisted immediately.
                if ui.checkbox(&mut self.config.extra_when_usage, "Show extra usage with session/weekly").changed() {
                    let _ = save_config(&self.config);
                }
                if ui.checkbox(&mut self.config.extra_when_no_usage, "Show extra usage when none detected").changed() {
                    let _ = save_config(&self.config);
                }
                ui.add_space(6.0);

                ui.label(egui::RichText::new("mini mode colors").color(FAINT).size(11.0));
                ui.horizontal(|ui| {
                    let mut changed = false;
                    ui.label(egui::RichText::new("bg").color(FAINT).size(11.0));
                    changed |= ui.color_edit_button_srgba(&mut self.config.mini_bg).changed();
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("bar").color(FAINT).size(11.0));
                    changed |= ui.color_edit_button_srgba(&mut self.config.mini_bar).changed();
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("text").color(FAINT).size(11.0));
                    changed |= ui.color_edit_button_srgba(&mut self.config.mini_text).changed();
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("track").color(FAINT).size(11.0));
                    changed |= ui.color_edit_button_srgba(&mut self.config.mini_track).changed();
                    if changed {
                        let _ = save_config(&self.config);
                    }
                });
                ui.add_space(6.0);

                let full = ui.available_width();
                let editing = self.editing; // copy out so the closure need not borrow self
                egui::Grid::new("cfg").num_columns(2).show(ui, |ui| {
                    let field = |ui: &mut egui::Ui, label: &str, val: &mut String, w: f32| {
                        ui.label(label);
                        ui.add_enabled(editing, egui::TextEdit::singleline(val).desired_width(w));
                        ui.end_row();
                    };
                    let wide = (full - 130.0).max(120.0);
                    field(ui, "data file (out)", &mut self.config.out, wide);
                    field(ui, "server url", &mut self.config.server_url, wide);
                    field(ui, "target url", &mut self.config.target_url, wide);
                    field(ui, "port", &mut self.config.port, 80.0);
                    field(ui, "interval (min)", &mut self.config.interval_minutes, 80.0);
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if !self.editing {
                        if ui.button("Edit").clicked() {
                            self.editing = true;
                        }
                    } else {
                        if ui.button("Save").clicked() {
                            match save_config(&self.config) {
                                Ok(_) => {
                                    self.status = "saved (restart to apply port/out)".into();
                                    self.editing = false;
                                    self.poll();
                                }
                                Err(e) => self.status = format!("save error: {e}"),
                            }
                        }
                        if ui.button("Cancel").clicked() {
                            self.config = load_config();
                            self.editing = false;
                        }
                    }
                    if ui.button("Reload data").clicked() {
                        self.poll();
                    }
                    if ui.button("Defaults").on_hover_text("reset config.conf to defaults").clicked() {
                        self.config = Config::default();
                        let _ = save_config(&self.config);
                        self.editing = false;
                        self.status = "reset to defaults".into();
                        self.poll();
                    }
                });
                ui.label(
                    egui::RichText::new(
                        "The Chrome extension keeps its own copy of target/server/interval in \
                         chrome.storage (set in the extension Options). This file is what the \
                         server and this viewer read.",
                    )
                    .color(FAINT)
                    .size(10.0),
                );
            });
    }
}

fn claude_visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = BG;
    v.extreme_bg_color = egui::Color32::from_rgb(30, 30, 28);
    v
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([520.0, 340.0])
            .with_min_inner_size([360.0, 120.0])
            .with_resizable(true)
            .with_title("Local Ext — Claude Usage"),
        ..Default::default()
    };
    eframe::run_native(
        "Local Ext — Claude Usage",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(claude_visuals());
            Ok(Box::new(UsageApp::new()))
        }),
    )
}
