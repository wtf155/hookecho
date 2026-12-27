// A normal Windows program: no console window appears beside it or at login.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alarm;
mod city;
mod clean;
mod analysis;
mod dealias;
mod desktop;
mod extras_ui;
mod feeds;
mod floor;
mod geo;
mod lightning;
mod lines;
mod live;
mod notice;
mod location;
mod overlays;
mod places;
mod products;
mod radar;
mod rename;
mod sound;
mod switch;
mod stage;
mod storm_ui;
mod watch;
mod tiles;
mod towns;
mod tracks;
mod view;
mod volume3d;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke, pos2, vec2};
use nexrad_model::data::MomentValue;
use nexrad_model::meta::registry::{self, SiteEntry};
use radar::{Kind, Storm, Sweep, Volume};
use std::sync::Arc;
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use view::Camera;

/// How often live radar data is checked for a newer scan.
const REFRESH: Duration = Duration::from_secs(120);
const START: (f64, f64) = (35.333, -97.278); // KTLX
/// How long the view must hold still before the radar is redrawn sharp.
const SETTLE: Duration = Duration::from_millis(150);

struct Msg {
    /// Matches `App::ticket`, so replies to superseded requests are dropped.
    ticket: u64,
    result: Result<radar::Update, String>,
}

/// Everything that changes what the radar picture looks like.
#[derive(Clone, Copy, PartialEq)]
struct DrawKey {
    camera: Camera,
    size: [usize; 2],
    frame: usize,
    tilt: usize,
    kind: Kind,
    storm: Storm,
    opacity: u8,
    generation: u64,
    smooth: bool,
    unfold: bool,
}

struct App {
    smooth: bool,
    unfold: bool,
    /// Which tilts in `sweeps` have had their velocity unfolded.
    unfolded: Vec<bool>,
    /// Which tilts have had the noise clean-up.
    cleaned: Vec<bool>,
    two_panes: bool,
    /// The right-hand pane's product and its tilts. Swapped in while that pane draws.
    kind2: Kind,
    sweeps2: Vec<Sweep>,
    unfolded2: Vec<bool>,
    cleaned2: Vec<bool>,
    /// Strength used when the clean-up switch is turned on.
    clean_choice: clean::Level,
    sweeps2_for: Option<(u64, usize, Kind, bool)>,
    pane: usize,
    /// Pointer position, so the other pane can show a crosshair there.
    cursor: Option<(usize, (f64, f64))>,
    help: bool,
    /// Computed products already worked out, so loops of them play smoothly.
    derived: HashMap<(u64, usize, Kind), Vec<Sweep>>,
    watcher: watch::Watcher,
    voices: extras_ui::Voices,
    at_login: bool,
    alarm_note: String,
    /// Where to centre once the next download arrives, instead of on the radar.
    recenter: Option<(f64, f64)>,
    storm_tools: storm_ui::StormTools,
    site: String,
    filter: String,
    show_sites: bool,
    moved_to: Camera,
    moved_at: Instant,
    status: String,
    /// Shared so the 3D view can work on a scan in the background.
    volumes: Vec<Arc<Volume>>,
    frame: usize,
    playing: bool,
    last_step: Instant,
    kind: Kind,
    tilt: usize,
    storm: Storm,
    opacity: u8,
    /// Tilts for the current frame and product.
    sweeps: Vec<Sweep>,
    sweeps_for: Option<(u64, usize, Kind, bool)>,
    generation: u64,
    camera: Camera,
    /// Drawn radar picture for each loop frame.
    pictures: HashMap<(usize, usize), (DrawKey, egui::TextureHandle)>,
    tiles: tiles::Tiles,
    show_map: bool,
    layers: overlays::Layers,
    /// Current alerts and reports are only drawn over freshly downloaded data.
    live: bool,
    auto_refresh: bool,
    every: live::Every,
    /// The first-start notice, until it is accepted.
    notice: bool,
    /// When the last download of a fresh radar failed, so it can be tried again.
    load_failed: Option<(Instant, usize)>,
    feed: live::Live,
    loop_frames: usize,
    refreshed_at: Instant,
    ticket: u64,
    refreshing: bool,
    map_rect: Rect,
    measure: Option<((f64, f64), (f64, f64))>,
    section: Option<((f64, f64), (f64, f64))>,
    section_texture: Option<egui::TextureHandle>,
    section_key: Option<(u64, usize, Kind, Storm, (f64, f64), (f64, f64), usize, bool, bool)>,
    drag_start: Option<(f64, f64)>,
    loading: bool,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
}

impl App {
    fn new(ctx: &egui::Context, paths: Vec<String>) -> Self {
        clean::set_level(clean::Level::load());
        let (tx, rx) = mpsc::channel();
        let home = Camera { center: geo::to_mercator(START), world_px: 256.0 * 128.0 };
        let mut app = App {
            smooth: true,
            unfold: true,
            unfolded: Vec::new(),
            cleaned: Vec::new(),
            two_panes: false,
            kind2: Kind::Velocity,
            sweeps2: Vec::new(),
            unfolded2: Vec::new(),
            cleaned2: Vec::new(),
            clean_choice: match clean::Level::load() {
                clean::Level::Off => clean::Level::Light,
                l => l,
            },
            sweeps2_for: None,
            pane: 0,
            cursor: None,
            help: false,
            derived: HashMap::new(),
            watcher: watch::Watcher::new(ctx.clone()),
            voices: Default::default(),
            at_login: desktop::starts_at_login(),
            alarm_note: String::new(),
            recenter: None,
            storm_tools: storm_ui::StormTools::new(),
            site: "KTLX".into(),
            filter: String::new(),
            show_sites: true,
            moved_to: home,
            moved_at: Instant::now(),
            status: "Pick a radar from the list or click a blue dot".into(),
            volumes: Vec::new(),
            frame: 0,
            playing: false,
            last_step: Instant::now(),
            kind: Kind::Reflectivity,
            tilt: 0,
            storm: Storm { toward_deg: 45.0, speed_ms: 15.0 },
            opacity: 190,
            sweeps: Vec::new(),
            sweeps_for: None,
            generation: 0,
            camera: home,
            pictures: HashMap::new(),
            tiles: tiles::Tiles::new(ctx.clone()),
            show_map: true,
            layers: overlays::Layers::new(),
            live: false,
            auto_refresh: true,
            every: live::Every::load(),
            notice: !notice::accepted(),
            load_failed: None,
            feed: live::Live::new(ctx.clone()),
            loop_frames: 20,
            refreshed_at: Instant::now(),
            ticket: 0,
            refreshing: false,
            map_rect: Rect::NOTHING,
            measure: None,
            section: None,
            section_texture: None,
            section_key: None,
            drag_start: None,
            loading: false,
            tx,
            rx,
        };
        // Lightning files (.nc) can be opened alongside radar files.
        let (flash_files, paths): (Vec<String>, Vec<String>) = paths.into_iter().partition(|p| p.ends_with(".nc"));
        for path in flash_files {
            let name = path.rsplit(['/', '\\']).next().unwrap_or(&path);
            let read = std::fs::read(&path).map_err(|e| e.to_string());
            let time = lightning::file_time(name).unwrap_or_else(chrono::Utc::now);
            match read.and_then(|bytes| lightning::parse(bytes, time)) {
                Ok(flashes) => app.storm_tools.lightning.opened.extend(flashes),
                Err(e) => app.status = format!("{path}: {e}"),
            }
        }
        if !paths.is_empty() {
            let loaded: Result<Vec<_>, _> = paths.iter().map(|p| radar::open(p)).collect();
            app.set_volumes(loaded, false);
        } else {
            // Start at the user's own radar.
            app.locate(ctx);
        }
        app
    }

    fn set_volumes(&mut self, result: Result<Vec<Volume>, String>, live: bool) {
        match result {
            Ok(volumes) => {
                let moved = self.volumes.first().map(|v| v.position) != volumes.first().map(|v| v.position);
                if moved {
                    self.camera.center = geo::to_mercator(self.recenter.take().unwrap_or(volumes[0].position));
                    // A box drawn around another radar's storm would show nothing.
                    self.storm_tools.show_3d = false;
                    self.measure = None;
                    self.section = None;
                    self.storm_tools.target = None;
                    self.storm_tools.storm_box = None;
                }
                let (lat, lon) = volumes[0].position;
                if let Some(site) = registry::nearest_site(lat, lon) {
                    self.site = site.id.to_string();
                }
                self.frame = volumes.len() - 1;
                self.volumes = volumes.into_iter().map(Arc::new).collect();
                self.generation += 1;
                self.pictures.clear();
                self.live = live;
                self.status.clear();
            }
            Err(e) => self.status = format!("Error: {e}"),
        }
    }

    fn request(&mut self, ctx: &egui::Context, count: usize, have: Vec<String>) {
        self.ticket += 1;
        self.refreshed_at = Instant::now();
        let (site, ticket, tx, ctx) = (self.site.trim().to_uppercase(), self.ticket, self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg { ticket, result: radar::download_recent(&site, count, &have) });
            ctx.request_repaint();
        });
    }

    fn load(&mut self, ctx: &egui::Context, count: usize) {
        self.status = format!("Downloading {}...", self.site);
        self.loading = true;
        self.refreshing = false;
        self.request(ctx, count, Vec::new());
    }

    /// Fetch newer scans without disturbing what is on screen.
    fn refresh(&mut self, ctx: &egui::Context) {
        self.refreshing = true;
        let have = self.volumes.iter().map(|v| v.name.clone()).collect();
        self.request(ctx, self.volumes.len(), have);
    }

    /// Put the scan in progress at the end of the loop, replacing its earlier picture.
    fn show_live(&mut self, scan: radar::Volume) {
        let at_newest = self.frame + 1 >= self.volumes.len();
        // Another radar's scan (the site was just changed) does not belong in this loop.
        if self.volumes.last().is_some_and(|v| v.name.get(..4) != scan.name.get(..4)) {
            return;
        }
        match self.volumes.iter().position(|v| v.name == scan.name) {
            Some(i) => self.volumes[i] = Arc::new(scan),
            None => {
                self.volumes.push(Arc::new(scan));
                self.volumes.sort_by(|a, b| a.name.cmp(&b.name));
                // Same length of loop as asked for.
                let extra = self.volumes.len().saturating_sub(self.loop_frames.max(1));
                if self.volumes.len() > 1 && extra > 0 {
                    self.volumes.drain(..extra);
                }
            }
        }
        if at_newest {
            self.frame = self.volumes.len() - 1;
        }
        self.generation += 1;
        self.pictures.clear();
    }

    fn apply_refresh(&mut self, update: radar::Update) {
        let at_newest = self.frame + 1 >= self.volumes.len();
        let showing = self.volumes.get(self.frame).map(|v| v.name.clone());
        let mut pool = std::mem::take(&mut self.volumes);
        let changed = !update.new.is_empty();
        pool.extend(update.new.into_iter().map(Arc::new));
        // Keep the scan in progress too, until its finished file is listed.
        let newest = update.wanted.last().cloned().unwrap_or_default();
        pool.retain(|v| update.wanted.contains(&v.name) || v.name > newest);
        pool.sort_by(|a, b| a.name.cmp(&b.name));
        self.volumes = pool;
        if changed {
            let last = self.volumes.len().saturating_sub(1);
            let same = self.volumes.iter().position(|v| Some(&v.name) == showing.as_ref());
            self.frame = if at_newest { last } else { same.unwrap_or(0) };
            self.generation += 1;
            self.pictures.clear();
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            if msg.ticket != self.ticket {
                continue;
            }
            let was_refresh = std::mem::take(&mut self.refreshing);
            self.loading = false;
            match msg.result {
                Ok(update) if was_refresh => {
                    self.apply_refresh(update);
                    self.status.clear();
                }
                Ok(update) => {
                    self.load_failed = None;
                    self.set_volumes(Ok(update.new).and_then(|v| if v.is_empty() { Err("no readable scans".into()) } else { Ok(v) }), true)
                }
                Err(e) if was_refresh => self.status = format!("Auto-refresh failed: {e}"),
                Err(e) => {
                    let tries = self.load_failed.map_or(1, |f| f.1 + 1);
                    self.load_failed = Some((Instant::now(), tries));
                    self.status = format!("Could not download ({e}). Trying again by itself; check your internet.");
                }
            }
        }
        // Live pieces of the scan in progress.
        let minimised = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let every = if self.live && !self.volumes.is_empty() { self.every } else { live::Every::Off };
        self.feed.want(&self.site, every, minimised);
        if let Some(scan) = self.feed.take() {
            self.show_live(scan);
        }
        // Nothing on screen because the download failed (no internet at start): keep trying,
        // quickly at first and then every minute, until it works.
        if let Some((at, tries)) = self.load_failed {
            let wait = live::backoff(tries as u32).max(Duration::from_secs(10));
            if self.volumes.is_empty() && !self.loading && at.elapsed() >= wait {
                self.load(ctx, 1);
            }
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        // Back online: fetch the finished scans that were missed while offline.
        if std::mem::take(&mut self.feed.reconnected) && self.live && !self.loading && !self.refreshing {
            self.status = "Connection is back.".into();
            self.refresh(ctx);
        }
        self.auto_refresh = self.every != live::Every::Off;
        if self.live && self.auto_refresh && !self.volumes.is_empty() {
            if !self.loading && !self.refreshing && self.refreshed_at.elapsed() >= REFRESH {
                self.refresh(ctx);
            }
            ctx.request_repaint_after(Duration::from_secs(30));
        }
        self.layers.poll(ctx);
        if self.playing && self.volumes.len() > 1 {
            // Hold the newest frame longer.
            let hold = if self.frame + 1 == self.volumes.len() { 1200 } else { 400 };
            if self.last_step.elapsed() >= Duration::from_millis(hold) {
                self.frame = (self.frame + 1) % self.volumes.len();
                self.last_step = Instant::now();
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Must run after the toolbar, which can change product or frame, and before drawing.
    fn update_sweeps(&mut self) {
        self.build_sweeps();
        if self.two_panes {
            self.swap_pane();
            self.build_sweeps();
            self.swap_pane();
        }
    }

    fn swap_pane(&mut self) {
        std::mem::swap(&mut self.kind, &mut self.kind2);
        std::mem::swap(&mut self.sweeps, &mut self.sweeps2);
        std::mem::swap(&mut self.unfolded, &mut self.unfolded2);
        std::mem::swap(&mut self.cleaned, &mut self.cleaned2);
        std::mem::swap(&mut self.sweeps_for, &mut self.sweeps2_for);
    }

    fn build_sweeps(&mut self) {
        let want = (self.generation, self.frame, self.kind, self.unfold);
        if self.sweeps_for != Some(want) {
            if let Some(vol) = self.volumes.get(self.frame) {
                let old = std::mem::take(&mut self.sweeps);
                if let Some((generation, frame, kind, _)) = self.sweeps_for.filter(|k| k.0 == self.generation && k.2.is_derived()) {
                    self.derived.insert((generation, frame, kind), old);
                }
                self.derived.retain(|k, _| k.0 == self.generation);
                self.sweeps = self
                    .derived
                    .remove(&(self.generation, self.frame, self.kind))
                    .unwrap_or_else(|| products::build(vol, self.kind));
                self.unfolded = vec![false; self.sweeps.len()];
                self.cleaned = vec![self.kind.is_derived(); self.sweeps.len()];
                self.sweeps_for = Some(want);
            }
        }
        self.tilt = self.tilt.min(self.sweeps.len().saturating_sub(1));
        // Unfolding takes a moment, so only do the tilts that are looked at.
        if self.unfold && matches!(self.kind, Kind::Velocity | Kind::StormRelative) {
            for i in 0..self.sweeps.len() {
                if (i == self.tilt || self.section.is_some()) && !self.unfolded[i] {
                    self.sweeps[i] = self.sweeps[i].unfolded();
                    self.unfolded[i] = true;
                }
            }
        }
        // Noise clean-up after unfolding: unfolding follows the wind from gate to gate and loses
        // its way across the gaps the clean-up leaves.
        if let Some(vol) = self.volumes.get(self.frame) {
            for i in 0..self.sweeps.len() {
                if (i == self.tilt || self.section.is_some()) && !self.cleaned[i] {
                    if let Some(clean) = clean::one(&vol.scan, &self.sweeps[i], self.kind) {
                        self.sweeps[i] = clean;
                    }
                    self.cleaned[i] = true;
                }
            }
        }
    }

    /// A red bar while a warning is active for a watched place.
    fn warning_banner(&mut self, ui: &mut egui::Ui) {
        self.watcher.watch(self.storm_tools.home, &self.storm_tools.places);
        if self.watcher.take_ring() {
            let kind = egui::UserAttentionType::Critical;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(kind));
        }
        let status = self.watcher.status();
        if status.active.is_empty() {
            return;
        }
        egui::Panel::top("warnings").show(ui, |ui| {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
            for w in status.active.iter().take(4) {
                let (fill, accent) = alarm::palette(&w.title, w.level);
                let until = w.until.map_or(String::new(), |t| format!("until {}", t.with_timezone(&chrono::Local).format("%-I:%M %p")));
                let left = alarm::remaining(w.until.map_or(0, |t| t.timestamp()));
                egui::Frame::new().fill(fill).stroke(egui::Stroke::new(1.5, accent)).corner_radius(6.0).inner_margin(7.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new("⚠").size(22.0).color(accent));
                        ui.label(egui::RichText::new(w.title.to_uppercase()).color(Color32::WHITE).strong().size(18.0));
                        ui.label(egui::RichText::new(format!("for {}", w.places.join(", "))).color(accent).size(16.0));
                        ui.label(egui::RichText::new(format!("{until}  {left}")).color(Color32::WHITE).size(15.0));
                    });
                    if !w.instruction.is_empty() && !w.title.ends_with("Watch") {
                        let short: String = w.instruction.chars().take(160).collect();
                        ui.label(egui::RichText::new(short).color(Color32::from_gray(235)).size(13.0));
                    }
                })
                .response
                .on_hover_text(&w.text);
            }
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        use egui::Key;
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        let frames = self.volumes.len();
        if pressed(Key::Space) && frames > 1 {
            self.playing = !self.playing;
        }
        if pressed(Key::ArrowLeft) && frames > 1 {
            (self.frame, self.playing) = (self.frame.saturating_sub(1), false);
        }
        if pressed(Key::ArrowRight) && frames > 1 {
            (self.frame, self.playing) = ((self.frame + 1).min(frames - 1), false);
        }
        if pressed(Key::ArrowUp) {
            self.tilt = (self.tilt + 1).min(self.sweeps.len().saturating_sub(1));
        }
        if pressed(Key::ArrowDown) {
            self.tilt = self.tilt.saturating_sub(1);
        }
        let numbers = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6];
        for (key, kind) in numbers.into_iter().zip(Kind::ALL) {
            if pressed(key) {
                self.kind = kind;
            }
        }
        if pressed(Key::L) {
            self.storm_tools.lightning.on = !self.storm_tools.lightning.on;
        }
        if pressed(Key::D) {
            if self.storm_tools.show_3d {
                self.storm_tools.show_3d = false;
            } else {
                self.open_3d();
            }
        }
        if pressed(Key::B) {
            self.storm_tools.picking = !self.storm_tools.picking;
            self.storm_tools.box_start = None;
            self.storm_tools.show_3d = false;
        }
        if pressed(Key::H) || pressed(Key::F1) {
            self.help = !self.help;
        }
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        egui::Window::new("Help").open(&mut self.help).collapsible(false).show(ctx, |ui| {
            ui.label("HookEcho is free. No account and no subscription.");
            ui.colored_label(Color32::from_rgb(255, 190, 90), "Not an official warning service: keep phone alerts or a NOAA Weather Radio on.");
            ui.weak("Terms and privacy: DISCLAIMER.md and PRIVACY.md come with HookEcho. It collects no personal data.");
            ui.separator();
            egui::Grid::new("keys").striped(true).show(ui, |ui| {
                for (key, what) in [
                    ("Load latest / Load loop", "get radar for the chosen site"),
                    ("Drag, scroll", "move and zoom the map"),
                    ("Right-drag", "measure"),
                    ("Shift-drag", "vertical cross section"),
                    ("Double-click", "follow a storm"),
                    ("B", "storm box: drag around a storm for 3D"),
                    ("D", "3D view on and off"),
                    ("L", "lightning on and off"),
                    ("Space, left, right", "play and step the loop"),
                    ("Up, down", "higher or lower tilt"),
                    ("1 to 6", "REF, VEL, SRV, SW, ZDR, CC"),
                    ("H or F1", "this help"),
                ] {
                    ui.strong(key);
                    ui.label(what);
                    ui.end_row();
                }
            });
            ui.separator();
            ui.label("For warnings, always follow the National Weather Service.");
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        // Row 1: what radar, when, and playback.
        ui.horizontal_wrapped(|ui| {
            self.site_picker(ui);
            let idle = !self.loading;
            if ui.add_enabled(idle, egui::Button::new("Latest scan")).on_hover_text("Download the newest scan").clicked() {
                self.load(ui.ctx(), 1);
            }
            if ui.add_enabled(idle, egui::Button::new("Loop")).on_hover_text("Download recent scans to animate").clicked() {
                self.load(ui.ctx(), self.loop_frames);
            }
            egui::ComboBox::from_id_salt("frames").selected_text(format!("{} scans", self.loop_frames)).width(70.0).show_ui(ui, |ui| {
                for n in [6, 10, 20] {
                    ui.selectable_value(&mut self.loop_frames, n, format!("{n} scans"));
                }
            });
            let before = self.every;
            egui::ComboBox::from_id_salt("every").selected_text(format!("Updates: {}", self.every.label())).show_ui(ui, |ui| {
                for e in live::Every::ALL {
                    ui.selectable_value(&mut self.every, e, e.label());
                }
            }).response.on_hover_text("How often to check for new radar data. Faster uses a little more internet.");
            if self.every != before {
                self.every.save();
            }
            if self.live && self.every != live::Every::Off {
                let age = self.feed.updated.map(|t| t.elapsed().as_secs());
                let offline = self.feed.offline_since.map(|t| t.elapsed().as_secs());
                let text = match (offline, age) {
                    (Some(lost), _) => {
                        let lost = if lost < 90 { format!("{lost} s") } else { format!("{} min", lost / 60) };
                        match self.feed.retry_in() {
                            Some(0) | None => format!("● OFFLINE {lost}: trying..."),
                            Some(n) => format!("● OFFLINE {lost}: retry in {n} s"),
                        }
                    }
                    (None, Some(s)) => format!("● LIVE  {s} s ago"),
                    (None, None) => "● LIVE: connecting".to_string(),
                };
                let colour = if self.feed.problem.is_some() { Color32::from_rgb(230, 170, 60) } else { Color32::from_rgb(80, 220, 110) };
                let tip = format!(
                    "Showing the scan in progress as the radar sends it.\nDownloaded this session: {:.1} MB{}\nLog: {}",
                    self.feed.megabytes(),
                    self.feed.problem.as_ref().map_or(String::new(), |e| format!("\nLast problem: {e}")),
                    dirs::config_dir().unwrap_or_default().join("hookecho/live-log.txt").display()
                );
                ui.colored_label(colour, text).on_hover_text(tip);
                if self.feed.offline_since.is_some() && ui.small_button("Retry now").clicked() {
                    self.feed.retry_now();
                }
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
            ui.separator();
            if self.volumes.len() > 1 {
                let last = self.volumes.len() - 1;
                if ui.button("⏮").on_hover_text("First scan").clicked() {
                    (self.frame, self.playing) = (0, false);
                }
                if ui.button("◀").on_hover_text("Previous scan (Left arrow)").clicked() {
                    (self.frame, self.playing) = (self.frame.saturating_sub(1), false);
                }
                if ui.button(if self.playing { "⏸" } else { "▶ Play" }).clicked() {
                    self.playing = !self.playing;
                }
                if ui.button("▶").on_hover_text("Next scan (Right arrow)").clicked() {
                    (self.frame, self.playing) = ((self.frame + 1).min(last), false);
                }
                if ui.button("⏭").on_hover_text("Newest scan").clicked() {
                    (self.frame, self.playing) = (last, false);
                }
                ui.add(egui::Slider::new(&mut self.frame, 0..=last).show_value(false));
            }
            if let Some(vol) = self.volumes.get(self.frame) {
                if let Some(time) = radar::scan_time(&vol.name) {
                    let local = time.with_timezone(&chrono::Local).format("%b %-d, %-I:%M %p");
                    if self.live {
                        let age = (chrono::Utc::now() - time).num_minutes();
                        ui.strong(format!("{local}  ({age} min ago)"));
                    } else {
                        ui.colored_label(Color32::from_rgb(255, 200, 90), format!("Saved file: {local}"));
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Help").clicked() {
                    self.help = !self.help;
                }
                ui.menu_button("Display ▾", |ui| {
                    ui.checkbox(&mut self.smooth, "Smooth the radar picture");
                    ui.checkbox(&mut self.unfold, "Unfold velocity (fix folded winds)");
                    let before = clean::level();
                    let mut level = before;
                    ui.label("Clean up radar noise");
                    for l in clean::Level::ALL {
                        ui.radio_value(&mut level, l, l.label());
                    }
                    if level != before {
                        if level != clean::Level::Off {
                            self.clean_choice = level;
                        }
                        clean::set_level(level);
                        level.save();
                        // Everything already drawn is redrawn with the new setting.
                        self.generation += 1;
                        self.pictures.clear();
                    }
                    ui.add(egui::Slider::new(&mut self.opacity, 40..=255).show_value(false).text("Radar opacity"));
                    ui.separator();
                    ui.checkbox(&mut self.two_panes, "Two panes side by side");
                    ui.checkbox(&mut self.storm_tools.show_panel, "Side panel");
                });
                ui.menu_button("Layers ▾", |ui| {
                    use switch::switch;
                    ui.add(switch(&mut self.show_map, "Map"));
                    self.map_choice(ui);
                    ui.separator();
                    // Noise clean-up on or off; the strength is chosen under Display.
                    let level = clean::level();
                    let mut on = level != clean::Level::Off;
                    if ui.add(switch(&mut on, "Clean up radar noise")).changed() {
                        let next = if on { self.clean_choice } else { clean::Level::Off };
                        clean::set_level(next);
                        next.save();
                        self.generation += 1;
                        self.pictures.clear();
                    }
                    ui.separator();
                    ui.add(switch(&mut self.show_sites, "Radar sites"));
                    ui.add(switch(&mut self.storm_tools.show_towns, "Towns"));
                    ui.add(switch(&mut self.storm_tools.show_rotation, "Rotation markers"));
                    self.layers.toggles(ui);
                });
            });
        });
        ui.separator();
        // Row 2: what to look at.
        ui.horizontal_wrapped(|ui| {
            let groups: [(&str, &[Kind]); 4] = [
                ("Base", &[Kind::Reflectivity, Kind::Velocity, Kind::StormRelative, Kind::SpectrumWidth]),
                ("Dual-pol", &[Kind::Zdr, Kind::Correlation, Kind::Phi]),
                ("Storm", &[Kind::Composite, Kind::EchoTops, Kind::Vil, Kind::Shear]),
                ("Hail", &[Kind::Vild, Kind::Posh, Kind::Mehs]),
            ];
            for (i, (name, kinds)) in groups.iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                ui.weak(*name);
                for &kind in *kinds {
                    ui.selectable_value(&mut self.kind, kind, kind.short()).on_hover_text(kind.long());
                }
            }
            ui.separator();
            if self.kind.is_derived() {
                ui.weak("all tilts combined");
            } else if let Some(sweep) = self.sweeps.get(self.tilt) {
                ui.weak("Tilt");
                egui::ComboBox::from_id_salt("tilt").selected_text(format!("{:.1}°", sweep.elevation)).width(60.0).show_ui(ui, |ui| {
                    for (i, s) in self.sweeps.iter().enumerate() {
                        ui.selectable_value(&mut self.tilt, i, format!("{:.1}°", s.elevation));
                    }
                }).response.on_hover_text("Beam angle above the ground (Up/Down arrows)");
            }
            if self.two_panes {
                ui.separator();
                egui::ComboBox::from_id_salt("right").selected_text(format!("Right pane: {}", self.kind2.short())).show_ui(ui, |ui| {
                    for kind in Kind::ALL {
                        ui.selectable_value(&mut self.kind2, kind, kind.short()).on_hover_text(kind.long());
                    }
                });
            }
            if self.kind == Kind::StormRelative {
                ui.separator();
                ui.label("Storm toward");
                ui.add(egui::DragValue::new(&mut self.storm.toward_deg).range(0.0..=359.0).suffix("°"));
                ui.label("at");
                ui.add(egui::DragValue::new(&mut self.storm.speed_ms).range(0.0..=60.0).suffix(" m/s"));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.selectable_label(self.storm_tools.show_3d, "3D view").on_hover_text("Look inside the storm in the box (D)").clicked() {
                    if self.storm_tools.show_3d {
                        self.storm_tools.show_3d = false;
                    } else {
                        self.open_3d();
                    }
                }
                if self.storm_tools.storm_box.is_some() && ui.button("Clear box").clicked() {
                    self.storm_tools.storm_box = None;
                    self.storm_tools.show_3d = false;
                }
                if ui.selectable_label(self.storm_tools.picking, "Storm box").on_hover_text("Then drag a box around a storm on the map").clicked() {
                    self.storm_tools.picking = !self.storm_tools.picking;
                    self.storm_tools.box_start = None;
                    self.storm_tools.show_3d = false;
                }
            });
        });
    }

    /// Which map to draw under the radar, with key boxes where a map needs one.
    fn map_choice(&mut self, ui: &mut egui::Ui) {
        let mut want = self.tiles.settings.clone();
        ui.menu_button(format!("Map style: {}  ▸", want.name()), |ui| {
            for (i, p) in tiles::PROVIDERS.iter().enumerate() {
                ui.selectable_value(&mut want.choice, i, p.name);
            }
            ui.selectable_value(&mut want.choice, tiles::PROVIDERS.len(), "Custom address...");
        });
        let mut apply = false;
        match tiles::PROVIDERS.get(want.choice).map(|p| p.key) {
            Some("carto") => {
                ui.horizontal(|ui| {
                    ui.label("CARTO key");
                    apply |= ui.add(egui::TextEdit::singleline(&mut want.carto_key).password(true).desired_width(160.0)).lost_focus();
                });
                ui.hyperlink_to("Get a free CARTO key", "https://carto.com/basemaps/apikey/");
            }
            Some("google") => {
                ui.horizontal(|ui| {
                    ui.label("Google key");
                    apply |= ui.add(egui::TextEdit::singleline(&mut want.google_key).password(true).desired_width(160.0)).lost_focus();
                });
                ui.weak("Needs billing on your Google Cloud account; Google may charge you.");
            }
            None => {
                ui.label("Tile address with {z}, {x} and {y}:");
                apply |= ui.add(egui::TextEdit::singleline(&mut want.custom_url).hint_text("https://.../{z}/{x}/{y}.png").desired_width(260.0)).lost_focus();
                ui.weak("Only use maps whose rules allow it.");
            }
            _ => {}
        }
        // A new choice applies at once; typed keys when the box is left.
        if want.choice != self.tiles.settings.choice || (apply && want != self.tiles.settings) {
            if let Err(e) = want.save() {
                self.status = format!("Could not save the map choice: {e}");
            }
            self.tiles.use_map(want, ui.ctx());
        } else {
            // Keep what is being typed.
            self.tiles.settings = want;
        }
        if let Some(problem) = self.tiles.problem.lock().unwrap().clone() {
            ui.colored_label(Color32::from_rgb(255, 170, 80), problem);
        }
    }

    /// Bottom line: what is happening, and how to use the map.
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if !self.status.is_empty() {
                ui.label(&self.status);
                ui.separator();
            }
            if let Some(vol) = self.volumes.get(self.frame) {
                ui.weak(&vol.name);
                ui.separator();
            }
            ui.weak("Scroll: zoom   Drag: move   Right-drag: measure   Shift-drag: cross section   Double-click: follow a storm");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("−").on_hover_text("Zoom out").clicked() {
                    self.camera.world_px = (self.camera.world_px / 1.6).max(256.0 * 16.0);
                }
                if ui.small_button("+").on_hover_text("Zoom in").clicked() {
                    self.camera.world_px = (self.camera.world_px * 1.6).min(256.0 * 16384.0);
                }
            });
        });
    }

    /// Zoom, pan, measure (right drag) and cross section (shift drag).
    fn handle_input(&mut self, ui: &egui::Ui, response: &egui::Response, rect: Rect) {
        let under = |camera: &Camera, p: Pos2| camera.unproject((p.x - rect.center().x) as f64, (p.y - rect.center().y) as f64);
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if let (Some(pointer), true) = (response.hover_pos(), scroll != 0.0) {
                // Zoom about the pointer.
                let before = geo::to_mercator(under(&self.camera, pointer));
                self.camera.world_px = (self.camera.world_px * (scroll as f64 * 0.002).exp()).clamp(256.0 * 16.0, 256.0 * 16384.0);
                let offset = pointer - rect.center();
                self.camera.center = (before.0 - offset.x as f64 / self.camera.world_px, before.1 - offset.y as f64 / self.camera.world_px);
            }
        }
        if self.storm_tools.picking {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.storm_tools.picking = false;
                self.storm_tools.box_start = None;
                return;
            }
            let mouse = |p: Pos2| geo::to_mercator(under(&self.camera, p));
            let pointer = response.interact_pointer_pos();
            if response.drag_started_by(egui::PointerButton::Primary) {
                let origin = ui.input(|i| i.pointer.press_origin()).or(pointer);
                self.storm_tools.box_start = origin.map(mouse);
            }
            let here = pointer.map(mouse);
            if let (Some(start), Some(here)) = (self.storm_tools.box_start, here) {
                let (centre, half) = floor::square(start, here);
                if response.drag_stopped() {
                    self.storm_tools.box_start = None;
                    self.choose_box(centre, half);
                } else {
                    self.storm_tools.storm_box = Some((centre, half));
                }
            } else if let (true, Some(here)) = (response.clicked(), here) {
                // A plain click takes a 60 km wide box around that spot.
                self.choose_box(geo::from_mercator(here), 30.0);
            }
            return;
        }
        let shift = ui.input(|i| i.modifiers.shift);
        let measuring = response.dragged_by(egui::PointerButton::Secondary);
        if let Some(pointer) = response.interact_pointer_pos() {
            if measuring || (shift && response.dragged_by(egui::PointerButton::Primary)) {
                let here = under(&self.camera, pointer);
                let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pointer);
                let start = *self.drag_start.get_or_insert(under(&self.camera, origin));
                if measuring {
                    self.measure = Some((start, here));
                } else {
                    self.section = Some((start, here));
                }
            } else if response.dragged_by(egui::PointerButton::Primary) {
                let d = response.drag_delta();
                self.camera.center.0 -= d.x as f64 / self.camera.world_px;
                self.camera.center.1 -= d.y as f64 / self.camera.world_px;
            }
        }
        if response.drag_stopped() {
            self.drag_start = None;
        }
        if response.clicked() || response.secondary_clicked() {
            self.measure = None;
        }
        if let (true, Some(p)) = (response.double_clicked(), response.interact_pointer_pos()) {
            self.storm_tools.target = Some(under(&self.camera, p));
        }
    }

    fn draw_map(&mut self, ui: &egui::Ui, painter: &egui::Painter, rect: Rect) {
        self.tiles.receive(ui.ctx());
        let zoom = ((self.camera.world_px / 256.0).log2().round().clamp(0.0, 19.0) as u8).min(self.tiles.max_zoom());
        let n = 1i64 << zoom;
        let side = (self.camera.world_px / n as f64) as f32;
        let left = (self.camera.center.0 - rect.width() as f64 / 2.0 / self.camera.world_px) * n as f64;
        let top = (self.camera.center.1 - rect.height() as f64 / 2.0 / self.camera.world_px) * n as f64;
        // Dim the map so radar colours stand out.
        let tint = Color32::from_gray(170);
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        for x in left.floor() as i64..=(left + (rect.width() / side) as f64).floor() as i64 {
            for y in top.floor() as i64..=(top + (rect.height() / side) as f64).floor() as i64 {
                if x < 0 || y < 0 || x >= n || y >= n {
                    continue;
                }
                let corner = rect.min + vec2(((x as f64 - left) as f32) * side, ((y as f64 - top) as f32) * side);
                let area = Rect::from_min_size(corner, vec2(side, side));
                let (x, y) = (x as u32, y as u32);
                if let Some(id) = self.tiles.get((zoom, x, y)) {
                    painter.image(id, area, whole, tint);
                    continue;
                }
                // Still loading: stretch part of a coarser tile (zooming in)...
                for up in 1..=zoom.min(6) {
                    if let Some(id) = self.tiles.peek((zoom - up, x >> up, y >> up)) {
                        let part = 1.0 / (1u32 << up) as f32;
                        let at = pos2((x % (1 << up)) as f32 * part, (y % (1 << up)) as f32 * part);
                        painter.image(id, area, Rect::from_min_size(at, vec2(part, part)), tint);
                        break;
                    }
                }
                // ...and lay any finer tiles we already have on top (zooming out).
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    if let Some(id) = self.tiles.peek((zoom + 1, x * 2 + dx, y * 2 + dy)) {
                        let half = side / 2.0;
                        let min = corner + vec2(dx as f32 * half, dy as f32 * half);
                        painter.image(id, Rect::from_min_size(min, vec2(half, half)), whole, tint);
                    }
                }
            }
        }
    }

    /// Dots for every radar; clicking one loads it.
    fn draw_sites(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect, click: Option<Pos2>) {
        let mut chosen = None;
        for site in registry::sites() {
            let (x, y) = self.camera.project((site.latitude, site.longitude));
            let at = rect.center() + vec2(x, y);
            if !rect.contains(at) {
                continue;
            }
            painter.circle(at, 4.0, Color32::from_rgb(40, 120, 220), Stroke::new(1.0, Color32::WHITE));
            if self.camera.world_px > 256.0 * 48.0 {
                painter.text(at + vec2(0.0, 6.0), egui::Align2::CENTER_TOP, site.id, egui::FontId::proportional(11.0), Color32::WHITE);
            }
            if click.is_some_and(|p| p.distance(at) < 9.0) {
                chosen = Some(site);
            }
        }
        if let Some(site) = chosen {
            self.choose(ctx, site);
        }
    }

    fn choose(&mut self, ctx: &egui::Context, site: &SiteEntry) {
        if self.loading {
            return;
        }
        self.site = site.id.to_string();
        self.recenter = None;
        self.camera.center = geo::to_mercator((site.latitude, site.longitude));
        self.load(ctx, 1);
    }

    /// Searchable list of the built-in radar sites.
    fn site_picker(&mut self, ui: &mut egui::Ui) {
        let name = |s: &SiteEntry| format!("{}  {} ({})", s.state.unwrap_or("--"), s.city, s.id);
        let current = registry::site_by_id(&self.site).map_or_else(|| self.site.clone(), &name);
        let mut picked = None;
        egui::ComboBox::from_id_salt("site")
            .selected_text(current)
            .width(230.0)
            .height(420.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("search city, state or ID"));
                let want = self.filter.to_lowercase();
                let mut sites: Vec<_> = registry::sites().iter().filter(|s| name(s).to_lowercase().contains(&want)).collect();
                sites.sort_by_key(|s| (s.state, s.city));
                for site in sites {
                    if ui.selectable_label(site.id == self.site, name(site)).clicked() {
                        picked = Some(site);
                        ui.close();
                    }
                }
            });
        if let Some(site) = picked {
            self.filter.clear();
            self.choose(ui.ctx(), site);
        }
    }

    fn map(&mut self, ui: &mut egui::Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        self.map_rect = rect;
        let painter = ui.painter_at(rect);
        // A click that picks a storm box must not also open a radar or a warning.
        let picking = self.storm_tools.picking;
        self.handle_input(ui, &response, rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(15, 18, 24));
        if self.show_map {
            self.draw_map(ui, &painter, rect);
        }
        let camera = self.camera;
        let screen = |p: (f64, f64)| {
            let (x, y) = camera.project(p);
            rect.center() + vec2(x, y)
        };

        if let (Some(vol), Some(sweep)) = (self.volumes.get(self.frame), self.sweeps.get(self.tilt)) {
            let key = DrawKey {
                camera,
                size: [rect.width().max(1.0) as usize, rect.height().max(1.0) as usize],
                frame: self.frame,
                tilt: self.tilt,
                kind: self.kind,
                storm: self.storm,
                opacity: self.opacity,
                generation: self.generation,
                smooth: self.smooth,
                unfold: self.unfold,
            };
            if self.moved_to != camera {
                self.moved_to = camera;
                self.moved_at = Instant::now();
            }
            // While panning or zooming, stretch the last picture instead of recomputing it.
            let slot = (self.pane, self.frame);
            let old = self.pictures.get(&slot).map(|p| p.0);
            let only_view_changed = old.is_some_and(|d| DrawKey { camera: d.camera, size: d.size, ..key } == d);
            let settling = self.moved_at.elapsed() < SETTLE;
            if old != Some(key) && !(only_view_changed && settling) {
                let [w, h] = key.size;
                let rgba = view::overlay(vol, sweep, self.kind, self.storm, self.smooth, camera, w, h, self.opacity);
                let image = egui::ColorImage::from_rgba_unmultiplied(key.size, &rgba);
                let texture = ui.ctx().load_texture("radar", image, egui::TextureOptions::NEAREST);
                self.pictures.insert(slot, (key, texture));
            } else if old != Some(key) {
                ui.ctx().request_repaint_after(SETTLE);
            }
            if let Some((drawn, texture)) = self.pictures.get(&slot) {
                let scale = (camera.world_px / drawn.camera.world_px) as f32;
                let (dx, dy) = camera.project(geo::from_mercator(drawn.camera.center));
                let size = vec2(drawn.size[0] as f32, drawn.size[1] as f32) * scale;
                let area = Rect::from_center_size(rect.center() + vec2(dx, dy), size);
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(texture.id(), area, uv, Color32::WHITE);
            }

            // Range rings: true circles on the ground.
            let faint = Color32::from_white_alpha(70);
            for km in [50.0, 100.0, 150.0, 200.0] {
                let ring = (0..90).map(|i| screen(geo::destination(vol.position, i as f64 * 4.0, km))).collect();
                painter.add(egui::Shape::closed_line(ring, Stroke::new(1.0, faint)));
                let label = screen(geo::destination(vol.position, 0.0, km));
                painter.text(label, egui::Align2::CENTER_BOTTOM, format!("{km:.0} km"), egui::FontId::proportional(11.0), faint);
            }
            painter.circle_filled(screen(vol.position), 3.0, Color32::WHITE);
        }

        // Current alerts do not belong on top of an old saved file.
        let current = self.live || self.volumes.is_empty();
        self.layers.draw(&painter, rect, camera, current);

        self.draw_storm_overlay(&painter, rect);
        self.draw_extras(&painter, rect);
        match response.hover_pos() {
            Some(p) => {
                let at = camera.unproject((p.x - rect.center().x) as f64, (p.y - rect.center().y) as f64);
                self.cursor = Some((self.pane, at));
            }
            None if self.cursor.is_some_and(|c| c.0 == self.pane) => self.cursor = None,
            None => {}
        }
        if let Some((_, at)) = self.cursor.filter(|c| self.two_panes && c.0 != self.pane) {
            let p = screen(at);
            let line = Stroke::new(1.0, Color32::WHITE);
            painter.line_segment([p - vec2(9.0, 0.0), p + vec2(9.0, 0.0)], line);
            painter.line_segment([p - vec2(0.0, 9.0), p + vec2(0.0, 9.0)], line);
        }
        if self.two_panes {
            painter.text(rect.left_top() + vec2(8.0, 6.0), egui::Align2::LEFT_TOP, self.kind.short(), egui::FontId::proportional(18.0), Color32::WHITE);
        }

        let white = Color32::WHITE;
        let mono = egui::FontId::monospace(13.0);
        let label = |at: Pos2, align: egui::Align2, text: String| {
            let galley = painter.layout_no_wrap(text, mono.clone(), white);
            let area = align.anchor_size(at, galley.size());
            painter.rect_filled(area.expand(3.0), 3.0, Color32::from_black_alpha(180));
            painter.galley(area.min, galley, white);
        };

        if let Some((a, b)) = self.measure {
            painter.line_segment([screen(a), screen(b)], Stroke::new(2.0, white));
            let (d, bearing) = geo::distance_bearing(a, b);
            label(screen(b), egui::Align2::LEFT_BOTTOM, format!("{d:.1} km ({:.1} mi) at {bearing:.0}°", d * 0.621371));
        }
        if let Some((a, b)) = self.section {
            painter.line_segment([screen(a), screen(b)], Stroke::new(2.0, Color32::from_rgb(0, 255, 255)));
            label(screen(a), egui::Align2::RIGHT_BOTTOM, "A".into());
            label(screen(b), egui::Align2::LEFT_BOTTOM, "B".into());
        }

        if self.show_sites {
            let click = (response.clicked() && !picking).then(|| response.interact_pointer_pos()).flatten();
            self.draw_sites(ui.ctx(), &painter, rect, click);
        }
        if current {
            let pointer = response.hover_pos();
            let click = (response.clicked() && !picking).then(|| response.interact_pointer_pos()).flatten();
            self.layers.pointer(&painter, rect, camera, pointer, click);
        }

        // Cursor readout.
        if let (Some(pos), Some(vol)) = (response.hover_pos(), self.volumes.get(self.frame)) {
            let at = camera.unproject((pos.x - rect.center().x) as f64, (pos.y - rect.center().y) as f64);
            let (ground, azimuth) = geo::distance_bearing(vol.position, at);
            let mut text = format!("{:.3}, {:.3}  {ground:.0} km at {azimuth:.0}°", at.0, at.1);
            if let Some(sweep) = self.sweeps.get(self.tilt) {
                let value = match sweep.at(self.kind, self.storm, false, azimuth, ground, vol.altitude_km) {
                    Some(MomentValue::Value(v)) => self.kind.format(v),
                    Some(MomentValue::RangeFolded) => "range folded".into(),
                    _ => "-".into(),
                };
                let e = sweep.elevation as f64;
                let height = geo::beam_height(geo::slant_range(ground, e, vol.altitude_km), e, vol.altitude_km);
                text = if self.kind.is_derived() {
                    format!("{value}  {text}")
                } else {
                    format!("{value}  beam {:.1} kft MSL  {text}", height * 3.28084)
                };
            }
            label(rect.left_bottom() + vec2(6.0, -6.0), egui::Align2::LEFT_BOTTOM, text);
        }

        // Colour legend.
        let table = self.kind.table();
        for (i, (min, c)) in table.iter().enumerate() {
            let top = rect.right_top() + vec2(-96.0, 8.0 + (table.len() - 1 - i) as f32 * 16.0);
            let color = Color32::from_rgb(c[0], c[1], c[2]);
            painter.rect_filled(Rect::from_min_size(top, vec2(14.0, 16.0)), 0.0, color);
            label(top + vec2(20.0, 8.0), egui::Align2::LEFT_CENTER, self.kind.format(*min));
        }

        // Required by the OpenStreetMap tile policy.
        if self.show_map {
            let corner = Rect::from_min_max(rect.right_bottom() - vec2(330.0, 20.0), rect.right_bottom());
            painter.rect_filled(corner, 0.0, Color32::from_black_alpha(200));
            let (credit, url) = self.tiles.credit();
            if url.is_empty() {
                ui.put(corner, egui::Label::new(credit));
            } else {
                ui.put(corner, egui::Hyperlink::from_label_and_url(credit, url));
            }
        }
    }

    fn section_panel(&mut self, ui: &mut egui::Ui) {
        let Some((a, b)) = self.section else { return };
        let Some(vol) = self.volumes.get(self.frame) else { return };
        ui.horizontal(|ui| {
            ui.label(format!("Cross section A to B, {:.0} km, 0-{:.0} km above sea level", geo::distance_bearing(a, b).0, view::SECTION_TOP_KM));
            if ui.button("Close").clicked() {
                self.section = None;
            }
        });
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 180.0), egui::Sense::hover());
        let w = rect.width().max(1.0) as usize;
        let key = (self.generation, self.frame, self.kind, self.storm, a, b, w, self.smooth, self.unfold);
        if self.section_key != Some(key) {
            let rgba = view::cross_section(vol, &self.sweeps, self.kind, self.storm, self.smooth, a, b, w, 180);
            let image = egui::ColorImage::from_rgba_unmultiplied([w, 180], &rgba);
            self.section_texture = Some(ui.ctx().load_texture("section", image, egui::TextureOptions::NEAREST));
            self.section_key = Some(key);
        }
        let painter = ui.painter_at(rect);
        if let Some(texture) = &self.section_texture {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(texture.id(), rect, uv, Color32::WHITE);
        }
        for km in [3.0, 6.0, 9.0, 12.0, 15.0] {
            let y = rect.bottom() - rect.height() * (km / view::SECTION_TOP_KM) as f32;
            painter.hline(rect.x_range(), y, Stroke::new(1.0, Color32::from_white_alpha(40)));
            painter.text(pos2(rect.left() + 4.0, y), egui::Align2::LEFT_BOTTOM, format!("{km} km"), egui::FontId::proportional(11.0), Color32::WHITE);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.receive(ui.ctx());
        self.shortcuts(ui.ctx());
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        self.warning_banner(ui);
        self.update_sweeps();
        if self.section.is_some() && !self.kind.is_derived() {
            egui::Panel::bottom("section").show(ui, |ui| self.section_panel(ui));
        }
        self.update_storm_tools(ui.ctx());
        self.update_extras(ui.ctx());
        self.storm_panel(ui);
        self.alert_panel(ui);
        egui::CentralPanel::default().show(ui, |ui| {
            if self.storm_tools.show_3d {
                self.view_3d(ui);
            } else if self.two_panes {
                ui.columns(2, |columns| {
                    self.pane = 0;
                    self.map(&mut columns[0]);
                    self.pane = 1;
                    self.swap_pane();
                    self.map(&mut columns[1]);
                    self.swap_pane();
                    self.pane = 0;
                });
            } else {
                self.map(ui);
            }
        });
        self.help_window(ui.ctx());
        notice::show(ui.ctx(), &mut self.notice);
    }
}

fn main() -> eframe::Result {
    // Settings from when this program was called MiniScope.
    rename::carry_over();
    let mut paths: Vec<String> = std::env::args().skip(1).collect();
    // Jobs other than the main window.
    let done = match paths.first().map(String::as_str) {
        Some("--watch") => {
            watch::background();
            Some(Ok(()))
        }
        Some("--alarm") => Some(alarm::run_from_stdin()),
        Some("--startup") => Some(match paths.get(1).map(String::as_str) {
            Some(choice @ ("on" | "off")) => desktop::set_start_at_login(choice == "on")
                .map(|()| println!("Start watching at login: {choice}")),
            _ => Err("use: hookecho --startup on|off".to_string()),
        }),
        Some("--test-alarm") => {
            let settings = watch::Settings::load();
            Some(alarm::show(alarm::Alarm::test(settings.minimize, settings.voice)))
        }
        _ => None,
    };
    if let Some(result) = done {
        if let Err(e) = result {
            eprintln!("hookecho: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    // Several files make a loop, oldest first.
    paths.sort();
    eframe::run_native(
        "HookEcho",
        eframe::NativeOptions::default(),
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, paths)))),
    )
}
