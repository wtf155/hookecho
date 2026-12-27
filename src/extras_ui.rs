//! Saved places, lightning, storm tracks and the drawings laid over the 3D view.

use crate::analysis::Level;
use crate::lightning::Seen;
use crate::volume3d::{Grid, Orbit, TOP_KM};
use crate::{App, geo, places, radar, tracks};
use chrono::Utc;
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use nexrad_model::meta::registry;

/// The installed voices, listed once in the background because it can take a few seconds.
#[derive(Default)]
pub struct Voices {
    list: Vec<String>,
    pending: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    asked: bool,
}

impl Voices {
    fn get_or_load(&mut self, ctx: &egui::Context) -> &[String] {
        if !self.asked {
            self.asked = true;
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(crate::sound::voices());
                ctx.request_repaint();
            });
            self.pending = Some(rx);
        }
        if let Some(list) = self.pending.as_ref().and_then(|p| p.try_recv().ok()) {
            (self.list, self.pending) = (list, None);
        }
        &self.list
    }
}

/// A small zigzag; newer flashes are whiter.
pub fn bolt(painter: &Painter, at: Pos2, age_s: i64) {
    let colour = match age_s {
        ..60 => Color32::WHITE,
        60..180 => Color32::from_rgb(255, 240, 60),
        180..420 => Color32::from_rgb(255, 160, 30),
        _ => Color32::from_rgb(220, 70, 40),
    };
    let points = [(2.0, -8.0), (-3.0, 1.0), (1.0, 0.0), (-2.0, 8.0), (4.0, -2.0), (0.0, -1.0), (2.0, -8.0)];
    let line: Vec<Pos2> = points.iter().map(|(x, y)| at + vec2(*x, *y)).collect();
    painter.add(Shape::line(line.clone(), Stroke::new(3.0, Color32::BLACK)));
    painter.add(Shape::line(line, Stroke::new(1.5, colour)));
}

impl App {
    /// Look at a place and load the radar closest to it.
    pub fn go_to(&mut self, ctx: &egui::Context, p: (f64, f64)) {
        let Some(site) = registry::nearest_site(p.0, p.1) else { return };
        let km = geo::distance_bearing(p, (site.latitude, site.longitude)).0;
        if km > 460.0 {
            self.storm_tools.location_note = format!("No radar in range (nearest is {km:.0} km away)");
        } else {
            self.storm_tools.location_note = format!("Nearest radar: {} ({km:.0} km)", site.id);
            self.choose(ctx, site);
            self.recenter = Some(p);
        }
        self.camera.center = geo::to_mercator(p);
    }

    /// The moment the screen is showing, and whether it is "now".
    fn shown_time(&self) -> (chrono::DateTime<Utc>, bool) {
        let newest = self.frame + 1 >= self.volumes.len();
        match self.volumes.get(self.frame).and_then(|v| radar::scan_time(&v.name)) {
            Some(time) if !(self.live && newest) => (time, false),
            _ => (Utc::now(), true),
        }
    }

    pub fn update_extras(&mut self, ctx: &egui::Context) {
        let (end, live) = self.shown_time();
        let longitude = geo::from_mercator(self.camera.center).1;
        self.storm_tools.lightning.poll(ctx, longitude, end, live);

        let tools = &mut self.storm_tools;
        if !tools.tracks_on || self.volumes.len() < 2 {
            tools.tracks.clear();
            tools.tracks_for = None;
            return;
        }
        let key = (self.generation, self.frame);
        if tools.tracks_for == Some(key) {
            return;
        }
        if tools.tracks_for.is_none_or(|old| old.0 != key.0) {
            tools.cell_cache.clear();
        }
        tools.tracks_for = Some(key);
        // Up to six scans ending at the one shown, without long gaps.
        let now = radar::scan_time(&self.volumes[self.frame].name);
        let mut frames = Vec::new();
        let mut later = 0.0;
        for i in (self.frame.saturating_sub(5)..=self.frame).rev() {
            let (Some(now), Some(then)) = (now, radar::scan_time(&self.volumes[i].name)) else { break };
            let t = (then - now).num_seconds() as f64;
            if later - t > 900.0 || self.volumes[i].position != self.volumes[self.frame].position {
                break;
            }
            later = t;
            let cells = tools.cell_cache.entry((key.0, i)).or_insert_with(|| tracks::cells(&self.volumes[i])).clone();
            frames.push((t, cells));
        }
        frames.reverse();
        tools.tracks = tracks::link(&frames);
    }

    pub fn extras_panel(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(egui::RichText::new("Warning alarm").heading()).default_open(false).show(ui, |ui| {
            let status = self.watcher.status();
            let mut settings = status.settings;
            ui.checkbox(&mut settings.on, "Desktop notifications");
            if settings.on {
                ui.weak("Tornado warnings, and also:");
                ui.checkbox(&mut settings.severe, "Severe thunderstorm");
                ui.checkbox(&mut settings.flood, "Flash flood");
                ui.checkbox(&mut settings.watches, "Watches");
                ui.checkbox(&mut settings.saved_places, "Also watch saved places");
                match (status.places, &status.error, status.minutes_since_check) {
                    (0, _, _) => {
                        ui.colored_label(Color32::from_rgb(255, 180, 60), "NOT watching yet: type your city under My location, or press Find me.");
                    }
                    (_, Some(e), _) => {
                        ui.colored_label(Color32::from_rgb(255, 100, 80), format!("CANNOT check for warnings ({e})"));
                    }
                    (n, None, Some(min)) => {
                        ui.label(format!("Watching {n} place(s), checked {min} min ago"));
                    }
                    (_, None, None) => {
                        ui.label("Checking...");
                    }
                }
                if let Some(e) = &status.notify_error {
                    ui.colored_label(Color32::from_rgb(255, 100, 80), format!("The desktop would not show a notification: {e}"));
                }
                ui.collapsing("Notification not showing?", |ui| {
                    ui.weak(NOTIFICATION_HELP);
                });
                if status.elsewhere {
                    ui.weak("The background watcher is sounding the alarms.");
                }
                ui.separator();
                ui.checkbox(&mut settings.alarm, "Alarm: tone and spoken warning");
                if settings.alarm {
                    ui.checkbox(&mut settings.alarm_all, "Also for thunderstorm and flood");
                    ui.checkbox(&mut settings.minimize, "Minimise other windows");
                    let installed = self.voices.get_or_load(ui.ctx());
                    let shown = if settings.voice.is_empty() { "automatic".to_string() } else { settings.voice.clone() };
                    ui.horizontal(|ui| {
                        ui.label("Voice");
                        egui::ComboBox::from_id_salt("voice").selected_text(shown).width(150.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut settings.voice, String::new(), "automatic");
                            for name in installed {
                                ui.selectable_value(&mut settings.voice, name.clone(), name);
                            }
                        });
                    });
                }
                if ui.button("Test the whole alarm").clicked() {
                    let test = crate::alarm::Alarm::test(settings.minimize, settings.voice.clone());
                    self.alarm_note = crate::alarm::start(&test).err().unwrap_or_default();
                }
                if ui.button("Send a test notification").clicked() {
                    self.watcher.test();
                }
                ui.separator();
                let mut at_login = self.at_login;
                if ui.checkbox(&mut at_login, "Start watching when I log in").changed() {
                    match crate::desktop::set_start_at_login(at_login) {
                        Ok(()) => {
                            self.alarm_note.clear();
                            // Start it now as well, without waiting for the next login.
                            if at_login {
                                match crate::desktop::start_self("--watch") {
                                    Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
                                    Err(e) => self.alarm_note = e,
                                }
                            }
                        }
                        Err(e) => self.alarm_note = format!("Could not change the startup setting: {e}"),
                    }
                    self.at_login = crate::desktop::starts_at_login();
                }
                ui.weak("Runs quietly with no window. If you move the HookEcho program, tick this again.");
                if !self.alarm_note.is_empty() {
                    ui.colored_label(Color32::from_rgb(255, 100, 80), &self.alarm_note);
                }
                if let Some(e) = &status.notify_error {
                    ui.colored_label(Color32::from_rgb(255, 100, 80), format!("Notification failed: {e}"));
                }
                ui.weak("Your location is the last one found or set; update it if you travel.");
                ui.weak("Needs HookEcho open or started at login, and the computer awake and online. Keep phone alerts or a weather radio as well.");
            }
            self.watcher.set(settings);
        });

        egui::CollapsingHeader::new(egui::RichText::new("Saved places").heading()).default_open(false).show(ui, |ui| {
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.storm_tools.place_name).hint_text("name").desired_width(110.0));
                let name = self.storm_tools.place_name.trim().to_string();
                if ui.add_enabled(!name.is_empty(), egui::Button::new("Save map centre")).clicked() {
                    let position = geo::from_mercator(self.camera.center);
                    self.storm_tools.places.retain(|p| p.name != name);
                    self.storm_tools.places.push(places::Place { name, position });
                    self.storm_tools.place_name.clear();
                    changed = true;
                }
            });
            let (mut go, mut remove) = (None, None);
            for (i, place) in self.storm_tools.places.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button(&place.name).clicked() {
                        go = Some(place.position);
                    }
                    if ui.small_button("x").on_hover_text("Delete").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(p) = go {
                self.go_to(ui.ctx(), p);
            }
            if let Some(i) = remove {
                self.storm_tools.places.remove(i);
                changed = true;
            }
            if changed {
                if let Err(e) = places::save(&self.storm_tools.places) {
                    self.storm_tools.location_note = format!("Could not save: {e}");
                }
            }
        });

        egui::CollapsingHeader::new(egui::RichText::new("Lightning").heading()).default_open(false).show(ui, |ui| {
            let home = self.storm_tools.home;
            let lightning = &mut self.storm_tools.lightning;
            ui.checkbox(&mut lightning.on, "Show lightning");
            if !lightning.on {
                ui.weak("Free satellite data. Uses 1 to 2 MB a minute while on.");
                return;
            }
            ui.horizontal(|ui| {
                ui.label("Last");
                for m in [5, 10, 15] {
                    ui.selectable_value(&mut lightning.minutes, m, format!("{m} min"));
                }
            });
            let flashes = lightning.visible();
            if lightning.loading() {
                ui.weak("Downloading...");
            }
            match &lightning.error {
                Some(e) => {
                    ui.label(format!("Lightning UNAVAILABLE ({e}). This does not mean there is none."));
                }
                None if !lightning.has_data() => {
                    ui.label("No lightning data yet.");
                }
                None => {
                    let new = flashes.iter().filter(|s| s.age < 60).count();
                    ui.label(format!("{} flashes on the whole disk, {new} in the last minute", flashes.len()));
                }
            }
            if let Some(home) = home {
                // Only measure the ones roughly nearby first.
                let near = flashes
                    .iter()
                    .filter(|s| (s.flash.position.0 - home.0).abs() < 5.0 && (s.flash.position.1 - home.1).abs() < 7.0)
                    .map(|s| (geo::distance_bearing(home, s.flash.position).0, s.age));
                if let Some((km, age)) = near.min_by(|a, b| a.0.total_cmp(&b.0)) {
                    ui.label(format!("Nearest to you: {km:.0} km, {age} s before the time shown"));
                }
            }
            ui.weak("If you hear thunder, go indoors. Satellite positions are good to about 10 km and arrive late. Bolts in 3D are drawings at those positions; many stay inside the cloud.");
        });

        egui::CollapsingHeader::new(egui::RichText::new("Storm tracks").heading()).default_open(false).show(ui, |ui| {
            ui.checkbox(&mut self.storm_tools.tracks_on, "Show storm tracks");
            if !self.storm_tools.tracks_on {
                return;
            }
            if self.volumes.len() < 2 {
                ui.label("Press Load loop: tracks need several scans.");
                return;
            }
            ui.weak("Lines show where each heavy-rain core has been and, if it keeps going, the next 30 minutes.");
            let radar_at = self.volumes[self.frame].position;
            let mut jump = None;
            for t in self.storm_tools.tracks.iter().take(8) {
                let c = t.latest();
                let motion = t.velocity().map_or("new".into(), |(vx, vy)| {
                    let mph = vx.hypot(vy) * 2236.94;
                    if mph < 3.0 {
                        "barely moving".into()
                    } else {
                        format!("{} {mph:.0} mph", crate::storm_ui::compass(vx.atan2(vy).to_degrees()))
                    }
                });
                if ui.button(format!("{:.0} dBZ, {} km², {motion}", c.max_dbz, c.area)).clicked() {
                    jump = Some(tracks::position(radar_at, c.at));
                }
            }
            if let Some(p) = jump {
                self.camera.center = geo::to_mercator(p);
                self.camera.world_px = self.camera.world_px.max(256.0 * 256.0);
            }
        });
    }

    /// Lightning and storm tracks on the flat map.
    pub fn draw_extras(&self, painter: &Painter, rect: Rect) {
        let screen = |p: (f64, f64)| {
            let (x, y) = self.camera.project(p);
            rect.center() + vec2(x, y)
        };
        if let Some(vol) = self.volumes.get(self.frame) {
            for track in &self.storm_tools.tracks {
                let at = |c: (f64, f64)| screen(tracks::position(vol.position, c));
                let past: Vec<Pos2> = track.history.iter().map(|h| at(h.1.at)).collect();
                for p in &past {
                    painter.circle_filled(*p, 2.5, Color32::WHITE);
                }
                painter.add(Shape::line(past, Stroke::new(1.5, Color32::WHITE)));
                let now = track.latest();
                painter.circle_stroke(at(now.at), 6.0, Stroke::new(2.0, Color32::WHITE));
                let Some((vx, vy)) = track.velocity().filter(|v| v.0.hypot(v.1) > 0.002) else { continue };
                let ahead = |s: f64| at((now.at.0 + vx * s, now.at.1 + vy * s));
                painter.extend(Shape::dashed_line(&[at(now.at), ahead(1800.0)], Stroke::new(2.0, Color32::from_rgb(0, 255, 255)), 7.0, 5.0));
                for minutes in [15.0, 30.0] {
                    painter.circle_filled(ahead(minutes * 60.0), 3.0, Color32::from_rgb(0, 255, 255));
                    painter.text(ahead(minutes * 60.0) + vec2(4.0, -4.0), egui::Align2::LEFT_BOTTOM, format!("{minutes:.0}"), egui::FontId::proportional(10.0), Color32::from_rgb(0, 255, 255));
                }
            }
        }
        // One symbol per small square of screen, the newest, so thousands don't slow things.
        let mut spots: std::collections::HashMap<(i32, i32), (Pos2, i64)> = Default::default();
        for s in self.storm_tools.lightning.visible() {
            let at = screen(s.flash.position);
            if rect.contains(at) {
                let spot = spots.entry(((at.x / 9.0) as i32, (at.y / 9.0) as i32)).or_insert((at, s.age));
                if s.age < spot.1 {
                    *spot = (at, s.age);
                }
            }
        }
        let mut spots: Vec<_> = spots.into_values().collect();
        // Oldest first, so new ones end up on top.
        spots.sort_by_key(|s| std::cmp::Reverse(s.1));
        for (at, age) in spots {
            bolt(painter, at, age);
        }
    }
}

/// Lightning in the 3D box: a jagged bolt from the storm to the ground for new flashes,
/// which shrinks to a ground mark as it ages. The shape of each bolt is drawn, not measured.
pub fn strikes(ctx: &egui::Context, painter: &Painter, scene: &Scene, centre: (f64, f64), flashes: &[Seen]) {
    let h = scene.grid.half_km;
    let mut inside: Vec<(f64, f64, Seen)> = flashes
        .iter()
        .filter_map(|s| {
            let (km, bearing) = geo::distance_bearing(centre, s.flash.position);
            let (east, north) = (km * bearing.to_radians().sin(), km * bearing.to_radians().cos());
            (east.abs() < h && north.abs() < h).then_some((east, north, *s))
        })
        .collect();
    inside.sort_by_key(|f| f.2.age);
    inside.truncate(150);
    let time = ctx.input(|i| i.time);
    let mut moving = false;
    // Oldest first, so the newest are drawn over them.
    for (rank, (east, north, s)) in inside.iter().enumerate().rev() {
        let (east, north) = (*east, *north);
        if s.age > 90 || rank >= 30 {
            bolt(painter, scene.at([east, north, 0.0]), s.age);
            continue;
        }
        // The same flash always gets the same shape.
        let mut seed = (s.flash.position.0.to_bits() ^ s.flash.position.1.to_bits().rotate_left(17)) | 1;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 2001) as f64 / 1000.0 - 1.0
        };
        let top = scene.grid.echo_top(east, north).map_or(6.0, |t| (t * 0.6).clamp(2.5, 8.0));
        const PARTS: usize = 11;
        let points: Vec<[f64; 3]> = (0..=PARTS)
            .map(|n| {
                let down = n as f64 / PARTS as f64;
                // Wanders most in the middle and lands exactly on the reported spot.
                let wander = (1.0 - down) * 0.6 + (down * std::f64::consts::PI).sin() * 0.7;
                [east + random() * wander, north + random() * wander, top * (1.0 - down)]
            })
            .collect();
        let line: Vec<Pos2> = points.iter().map(|p| scene.at(*p)).collect();
        // A flash that has just arrived flickers.
        let just_in = s.known < 2.5 && s.age < 90;
        let flicker = if just_in && ((time * 14.0) as i64 + rank as i64) % 3 == 0 { 0.25 } else { 1.0 };
        let strength = (1.0 - s.age as f32 / 120.0).clamp(0.25, 1.0) * flicker;
        let tint = |r: u8, g: u8, b: u8, a: f32| Color32::from_rgba_unmultiplied(r, g, b, (a * strength) as u8);
        painter.add(Shape::line(line.clone(), Stroke::new(7.0, tint(130, 160, 255, 70.0))));
        painter.add(Shape::line(line.clone(), Stroke::new(3.0, tint(180, 200, 255, 170.0))));
        painter.add(Shape::line(line, Stroke::new(1.3, tint(255, 255, 255, 255.0))));
        // One side branch.
        let from = points[3 + (rank % 4)];
        let branch = [from, [from[0] + random(), from[1] + random(), from[2] * 0.75], [from[0] + random() * 1.6, from[1] + random() * 1.6, from[2] * 0.5]];
        painter.add(Shape::line(branch.iter().map(|p| scene.at(*p)).collect(), Stroke::new(1.0, tint(220, 230, 255, 200.0))));
        let ground = scene.at([east, north, 0.0]);
        painter.circle_filled(ground, 6.0, tint(190, 210, 255, 90.0));
        painter.circle_filled(ground, 2.5, tint(255, 255, 255, 255.0));
        moving |= just_in;
    }
    if moving {
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
    }
}

/// Where the 3D drawings go: the grid, the camera and the part of the screen.
pub struct Scene<'a> {
    pub grid: &'a Grid,
    pub orbit: Orbit,
    pub rect: Rect,
}

/// Capital letters as line strokes on a 4 by 6 grid.
fn strokes(letter: char) -> &'static [&'static [(f64, f64)]] {
    match letter {
        'N' => &[&[(0., 0.), (0., 6.), (4., 0.), (4., 6.)]],
        'O' => &[&[(1., 0.), (0., 1.), (0., 5.), (1., 6.), (3., 6.), (4., 5.), (4., 1.), (3., 0.), (1., 0.)]],
        'R' => &[&[(0., 0.), (0., 6.), (3., 6.), (4., 5.), (4., 4.), (3., 3.), (0., 3.)], &[(2., 3.), (4., 0.)]],
        'T' => &[&[(0., 6.), (4., 6.)], &[(2., 6.), (2., 0.)]],
        'H' => &[&[(0., 0.), (0., 6.)], &[(4., 0.), (4., 6.)], &[(0., 3.), (4., 3.)]],
        'S' => &[&[(4., 5.), (3., 6.), (1., 6.), (0., 5.), (0., 4.), (1., 3.), (3., 3.), (4., 2.), (4., 1.), (3., 0.), (1., 0.), (0., 1.)]],
        'U' => &[&[(0., 6.), (0., 1.), (1., 0.), (3., 0.), (4., 1.), (4., 6.)]],
        'E' => &[&[(4., 6.), (0., 6.), (0., 0.), (4., 0.)], &[(0., 3.), (3., 3.)]],
        'A' => &[&[(0., 0.), (2., 6.), (4., 0.)], &[(0.8, 2.4), (3.2, 2.4)]],
        'W' => &[&[(0., 6.), (1., 0.), (2., 4.), (3., 0.), (4., 6.)]],
        _ => &[],
    }
}

impl Scene<'_> {
    pub fn at(&self, p: [f64; 3]) -> Pos2 {
        let (x, y) = self.grid.project(self.orbit, self.rect.width() as f64, self.rect.height() as f64, p);
        self.rect.center() + vec2(x, y)
    }

    fn line(&self, painter: &Painter, a: [f64; 3], b: [f64; 3], stroke: Stroke) {
        painter.line_segment([self.at(a), self.at(b)], stroke);
    }

    /// Height lines on the two walls facing the viewer. Drawn before the storm.
    pub fn back_walls(&self, painter: &Painter) {
        let h = self.grid.half_km;
        let (sy, cy) = self.orbit.yaw.to_radians().sin_cos();
        let faint = Stroke::new(1.0, Color32::from_white_alpha(70));
        // (outward direction, the wall's two ground corners)
        let walls = [
            ((0.0, -1.0), [-h, -h], [h, -h]),
            ((1.0, 0.0), [h, -h], [h, h]),
            ((0.0, 1.0), [h, h], [-h, h]),
            ((-1.0, 0.0), [-h, h], [-h, -h]),
        ];
        for ((nx, ny), a, b) in walls {
            if nx * sy + ny * cy <= 0.0 {
                continue;
            }
            for kft in [10.0, 20.0, 30.0, 40.0, 50.0] {
                let z = kft * 0.3048;
                self.line(painter, [a[0], a[1], z], [b[0], b[1], z], faint);
            }
        }
    }

    pub fn edges(&self, painter: &Painter) {
        let h = self.grid.half_km;
        let corners = [[-h, -h], [h, -h], [h, h], [-h, h]];
        let edge = Stroke::new(1.2, Color32::from_white_alpha(120));
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            self.line(painter, [a[0], a[1], 0.0], [b[0], b[1], 0.0], edge);
            self.line(painter, [a[0], a[1], TOP_KM], [b[0], b[1], TOP_KM], edge);
            self.line(painter, [a[0], a[1], 0.0], [a[0], a[1], TOP_KM], edge);
        }
    }

    /// NORTH, SOUTH, EAST and WEST lying flat on the ground outside each side.
    pub fn compass_words(&self, painter: &Painter) {
        let h = self.grid.half_km;
        for (word, n) in [("NORTH", (0.0, 1.0)), ("SOUTH", (0.0, -1.0)), ("EAST", (1.0, 0.0)), ("WEST", (-1.0, 0.0))] {
            // To someone outside looking in, "right" runs along the side.
            let right: (f64, f64) = (-n.1, n.0);
            let unit = h * 0.02;
            let width = word.len() as f64 * 5.5 - 1.5;
            for (i, letter) in word.chars().enumerate() {
                for stroke in strokes(letter) {
                    let points = stroke
                        .iter()
                        .map(|(x, y)| {
                            let along = (i as f64 * 5.5 + x - width / 2.0) * unit;
                            let out = h * 1.17 - (y - 3.0) * unit;
                            self.at([n.0 * out + right.0 * along, n.1 * out + right.1 * along, 0.0])
                        })
                        .collect();
                    painter.add(Shape::line(points, Stroke::new(2.5, Color32::from_white_alpha(230))));
                }
            }
        }
    }

    /// A twister shape where the radar measured rotation. `column` is measured level by
    /// level; the width is only for show. Dashed below the lowest beam: not seen.
    pub fn funnel(&self, painter: &Painter, centre: (f64, f64), radar_at: (f64, f64), column: &[Level], time: f64, dark: bool) {
        let Some(lowest) = column.first() else { return };
        // Column offsets are from the radar; the box has its own middle.
        let shift = |east: f64, north: f64| {
            let p = tracks::position(radar_at, (east, north));
            let (km, bearing) = geo::distance_bearing(centre, p);
            (km * bearing.to_radians().sin(), km * bearing.to_radians().cos())
        };
        let mut spine = vec![(0.0, shift(lowest.1, lowest.2))];
        spine.extend(column.iter().map(|l| (l.0.max(0.05), shift(l.1, l.2))));
        let top = spine[spine.len() - 1].0.max(3.5);
        if spine[spine.len() - 1].0 < top {
            spine.push((top, spine[spine.len() - 1].1));
        }
        let middle = |z: f64| {
            let i = spine.iter().position(|s| s.0 >= z).unwrap_or(spine.len() - 1).max(1);
            let (a, b) = (spine[i - 1], spine[i]);
            let t = ((z - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
            (a.1.0 + t * (b.1.0 - a.1.0), a.1.1 + t * (b.1.1 - a.1.1))
        };
        let h = self.grid.half_km;
        if middle(0.0).0.abs() > h || middle(0.0).1.abs() > h {
            return;
        }
        let width = |z: f64| 0.3 + (z / top).powf(1.6) * (h * 0.09).clamp(0.9, 4.0);
        let (sy, cy) = self.orbit.yaw.to_radians().sin_cos();
        const STEPS: usize = 24;
        let ring = |n: usize| {
            let z = top * n as f64 / STEPS as f64;
            let (x, y) = middle(z);
            let r = width(z);
            (self.at([x - r * cy, y + r * sy, z]), self.at([x + r * cy, y - r * sy, z]))
        };
        for n in 0..STEPS {
            let ((a, b), (c, d)) = (ring(n), ring(n + 1));
            let alpha = if (n as f64) < STEPS as f64 * lowest.0 / top { 110 } else { 185 };
            let shade = if dark { [112, 114, 128] } else { [205, 205, 215] };
            painter.add(Shape::convex_polygon(vec![a, b, d, c], Color32::from_rgba_unmultiplied(shade[0], shade[1], shade[2], alpha), Stroke::NONE));
        }
        for strand in 0..3 {
            let points: Vec<(f64, Pos2)> = (0..=90)
                .map(|n| {
                    let z = top * n as f64 / 90.0;
                    let (x, y) = middle(z);
                    // Angle grows with time: counterclockwise seen from above.
                    let angle = z / top * 14.0 + time * 5.0 + strand as f64 * std::f64::consts::TAU / 3.0;
                    let r = width(z);
                    (z, self.at([x + r * angle.cos(), y + r * angle.sin(), z]))
                })
                .collect();
            let stroke = Stroke::new(1.5, if dark { Color32::from_rgb(40, 40, 52) } else { Color32::WHITE });
            let under: Vec<Pos2> = points.iter().filter(|p| p.0 <= lowest.0).map(|p| p.1).collect();
            let seen: Vec<Pos2> = points.iter().filter(|p| p.0 >= lowest.0).map(|p| p.1).collect();
            if dark {
                // A pale edge keeps the dark funnel visible against dark cloud.
                painter.add(Shape::line(seen.clone(), Stroke::new(3.5, Color32::from_white_alpha(70))));
            }
            painter.extend(Shape::dashed_line(&under, stroke, 3.0, 3.0));
            painter.add(Shape::line(seen, stroke));
        }
        let (x, y) = middle(top);
        painter.text(self.at([x, y, top]) - vec2(0.0, 6.0), egui::Align2::CENTER_BOTTOM, "radar rotation", egui::FontId::proportional(12.0), Color32::WHITE);
    }

    /// Sky behind the cloud style, plain dark behind the others.
    pub fn background(painter: &Painter, rect: Rect, top: Color32, bottom: Color32) {
        let mut mesh = egui::Mesh::default();
        for (p, c) in [(rect.left_top(), top), (rect.right_top(), top), (rect.right_bottom(), bottom), (rect.left_bottom(), bottom)] {
            mesh.colored_vertex(pos2(p.x, p.y), c);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(mesh);
    }
}

const NOTIFICATION_HELP: &str = "1. Press \"Send a test notification\" above. The alarm window and sound work even when this does not.\n\
2. Linux Mint: click the bell in the panel. If it says Do Not Disturb, turn that off.\n\
3. Linux Mint: System Settings > Notifications. Make sure notifications are enabled.\n\
4. In a terminal run: notify-send hello. If that shows nothing either, the desktop's notification service is stuck: press Ctrl+Alt+Esc (restarts Cinnamon), or run: cinnamon --replace\n\
5. If the command is missing: sudo apt install libnotify-bin\n\
6. Notifications are hidden while a program is full screen.";
