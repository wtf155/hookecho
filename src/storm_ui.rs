//! Storm tools panel, rotation and path drawing, the 3D view and "my location".

use crate::analysis::{self, Motion, Rotation};
use crate::radar::{Kind, Storm};
use crate::extras_ui::{Scene, strikes};
use crate::lightning::Lightning;
use crate::places::{self, Place};
use crate::tracks::{Cell, Track};
use crate::stage::{Stage, View};
use crate::volume3d::{Look, Orbit, Side, Style, TOP_KM};
use std::collections::HashMap;
use crate::{App, floor, geo, location, towns};
use eframe::egui::{self, Color32, Rect, Shape, Stroke, pos2, vec2};
use std::sync::mpsc;

pub struct StormTools {
    pub show_panel: bool,
    pub show_rotation: bool,
    pub show_towns: bool,
    pub show_3d: bool,
    pub towns: Vec<towns::Town>,
    pub home: Option<(f64, f64)>,
    pub city: String,
    pub city_online: Option<mpsc::Receiver<Result<Vec<crate::city::Match>, String>>>,
    pub city_found: Vec<crate::city::Match>,
    pub locating: Option<mpsc::Receiver<Result<(f64, f64), String>>>,
    pub location_note: String,
    /// The storm the user picked to follow.
    pub target: Option<(f64, f64)>,
    rotations: Vec<Rotation>,
    rotations_for: Option<(u64, usize)>,
    /// Searches running in the background.
    finding: Option<((u64, usize), mpsc::Receiver<Vec<Rotation>>)>,
    moving: Option<((u64, usize, u64, u64), mpsc::Receiver<Option<Motion>>)>,
    pub motion: Option<Motion>,
    orbit: Orbit,
    half_km: f64,
    /// dBZ, and mph for the two velocity products.
    threshold: f32,
    wind_threshold: f32,
    cut: f64,
    side: Side,
    solid: bool,
    /// Detection is slow enough to remember for each frame of a loop.
    rotation_cache: HashMap<(u64, usize), Vec<Rotation>>,
    motion_cache: HashMap<(u64, usize, u64, u64), Option<Motion>>,
    kind3d: Kind,
    stage: Stage,
    /// Map tiles used in the ground picture, and when it was last painted.
    floor_tiles: u64,
    floor_at: std::time::Instant,
    centre3d: (f64, f64),
    style: Style,
    funnel: bool,
    /// Rotating columns for the storm in the box, and what they were worked out for.
    columns: Vec<Vec<analysis::Level>>,
    columns_for: Option<(u64, usize)>,
    pub lightning: Lightning,
    pub places: Vec<Place>,
    pub place_name: String,
    pub tracks_on: bool,
    pub tracks: Vec<Track>,
    pub tracks_for: Option<(u64, usize)>,
    pub cell_cache: HashMap<(u64, usize), Vec<Cell>>,
    /// Waiting for the user to drag a box around a storm.
    pub picking: bool,
    /// The chosen box: centre and half-width in km.
    pub storm_box: Option<((f64, f64), f64)>,
    /// Mercator corner where the drag began.
    pub box_start: Option<(f64, f64)>,
    pub map_on_floor: bool,
    radar_on_floor: bool,
    floor_key: Option<(u64, usize, (f64, f64), u32, bool, bool, bool)>,
}

impl StormTools {
    pub fn new() -> Self {
        StormTools {
            show_panel: true,
            show_rotation: true,
            show_towns: true,
            show_3d: false,
            towns: towns::load(),
            home: location::saved(),
            city: String::new(),
            city_online: None,
            city_found: Vec::new(),
            locating: None,
            location_note: String::new(),
            target: None,
            rotations: Vec::new(),
            rotations_for: None,
            finding: None,
            moving: None,
            motion: None,
            orbit: Orbit { yaw: 20.0, pitch: 28.0, zoom: 1.0, eye: false },
            half_km: 40.0,
            threshold: 30.0,
            wind_threshold: 35.0,
            cut: 0.0,
            side: Side::South,
            solid: false,
            rotation_cache: HashMap::new(),
            motion_cache: HashMap::new(),
            kind3d: Kind::Reflectivity,
            stage: Stage::default(),
            floor_tiles: 0,
            floor_at: std::time::Instant::now(),
            centre3d: (0.0, 0.0),
            style: Style::Surfaces,
            funnel: true,
            columns: Vec::new(),
            columns_for: None,
            lightning: Lightning::new(),
            places: places::load(),
            place_name: String::new(),
            tracks_on: false,
            tracks: Vec::new(),
            tracks_for: None,
            cell_cache: HashMap::new(),
            picking: false,
            storm_box: None,
            box_start: None,
            map_on_floor: false,
            radar_on_floor: true,
            floor_key: None,
        }
    }
}

const WARNING_NOTE: &str = "Radar-only estimate, not a warning. Radar cannot see a tornado itself, \
    and this can miss one or flag one that is not there. Follow National Weather Service warnings.";

impl App {
    /// Ask the operating system where we are, without blocking the window.
    pub fn locate(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.storm_tools.locating = Some(rx);
        self.storm_tools.location_note = "Finding your location...".into();
        std::thread::spawn(move || {
            let _ = tx.send(location::system());
            ctx.request_repaint();
        });
    }

    /// Centre on where the user is and load the closest radar.
    pub fn go_home(&mut self, ctx: &egui::Context, p: (f64, f64)) {
        self.storm_tools.home = Some(p);
        self.go_to(ctx, p);
    }

    /// Type a city, pick it from the list.
    fn city_search(&mut self, ui: &mut egui::Ui) {
        if let Some(result) = self.storm_tools.city_online.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.storm_tools.city_online = None;
            match result {
                Ok(list) if list.is_empty() => self.storm_tools.location_note = "No such place found online.".into(),
                Ok(list) => self.storm_tools.city_found = list,
                Err(e) => self.storm_tools.location_note = format!("Online search failed: {e}"),
            }
        }
        let searching = self.storm_tools.city_online.is_some();
        let mut ask_online = false;
        ui.horizontal(|ui| {
            let edit = ui.add(egui::TextEdit::singleline(&mut self.storm_tools.city).hint_text("City, e.g. Moore, OK").desired_width(150.0));
            if edit.changed() {
                self.storm_tools.city_found.clear();
            }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.add_enabled(!searching, egui::Button::new(if searching { "..." } else { "Search" })).clicked() || enter {
                ask_online = true;
            }
        });
        let typed = self.storm_tools.city.clone();
        let mut list = crate::city::offline(&typed);
        for m in &self.storm_tools.city_found {
            if !list.iter().any(|l| l.label == m.label) {
                list.push(m.clone());
            }
        }
        if ask_online && !searching {
            let (tx, rx) = mpsc::channel();
            let ctx = ui.ctx().clone();
            self.storm_tools.city_online = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(crate::city::online(&typed));
                ctx.request_repaint();
            });
        }
        let mut chosen = None;
        for m in list.iter().take(10) {
            if ui.button(&m.label).clicked() {
                chosen = Some(m.clone());
            }
        }
        if let Some(m) = chosen {
            match location::save(m.position) {
                Ok(()) => {
                    self.storm_tools.location_note = format!("Location set to {}.", m.label);
                    self.storm_tools.city.clear();
                    self.storm_tools.city_found.clear();
                    self.go_home(ui.ctx(), m.position);
                }
                Err(e) => self.storm_tools.location_note = format!("Could not save: {e}"),
            }
        }
        if list.is_empty() && !self.storm_tools.city.trim().is_empty() && !searching {
            ui.weak("Not in the built-in list of 34,000 US places. Press Search to look online.");
        }
    }

    pub fn update_storm_tools(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.storm_tools.locating.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.storm_tools.locating = None;
            match result {
                Ok(p) => {
                    let _ = location::save(p);
                    self.go_home(ctx, p);
                }
                Err(e) => match self.storm_tools.home {
                    Some(p) => self.go_home(ctx, p),
                    None => self.storm_tools.location_note = format!("Location unavailable: {e}"),
                },
            }
        }
        let tools = &mut self.storm_tools;
        let Some(vol) = self.volumes.get(self.frame) else {
            tools.rotations.clear();
            tools.motion = None;
            return;
        };
        let key = (self.generation, self.frame);
        // Take in finished searches.
        if let Some(found) = tools.finding.as_ref().and_then(|f| f.1.try_recv().ok()) {
            if let Some((made_for, _)) = tools.finding.take() {
                tools.rotation_cache.insert(made_for, found);
            }
        }
        if let Some(found) = tools.moving.as_ref().and_then(|f| f.1.try_recv().ok()) {
            if let Some((made_for, _)) = tools.moving.take() {
                tools.motion_cache.insert(made_for, found);
            }
        }
        if tools.rotations_for != Some(key) {
            // New data makes everything remembered stale.
            if tools.rotation_cache.keys().any(|k| k.0 != key.0) {
                tools.rotation_cache.clear();
                tools.motion_cache.clear();
            }
            // Never show another scan's rotation while this one is being searched.
            tools.rotations.clear();
            tools.motion = None;
            match tools.rotation_cache.get(&key) {
                Some(found) => {
                    tools.rotations = found.clone();
                    tools.rotations_for = Some(key);
                }
                None if tools.finding.is_none() => {
                    let (tx, rx) = mpsc::channel();
                    let (vol, ctx) = (vol.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        let _ = tx.send(analysis::rotations(&vol));
                        ctx.request_repaint();
                    });
                    tools.finding = Some((key, rx));
                }
                None => {}
            }
        }
        // Follow the picked storm, or else the strongest rotation.
        let follow = tools.target.or_else(|| tools.rotations.first().map(|r| r.position));
        let Some(at) = follow else {
            tools.motion = None;
            return;
        };
        let remember = (key.0, key.1, at.0.to_bits(), at.1.to_bits());
        match tools.motion_cache.get(&remember) {
            Some(motion) => tools.motion = *motion,
            None => {
                tools.motion = None;
                if tools.moving.is_none() {
                    let (tx, rx) = mpsc::channel();
                    let (volumes, frame, ctx) = (self.volumes.clone(), self.frame, ctx.clone());
                    std::thread::spawn(move || {
                        let _ = tx.send(analysis::motion(&volumes, frame, at));
                        ctx.request_repaint();
                    });
                    tools.moving = Some((remember, rx));
                }
            }
        }
    }

    /// True once this scan has been searched for rotation.
    pub fn searched(&self) -> bool {
        self.storm_tools.rotations_for == Some((self.generation, self.frame))
    }

    fn followed(&self) -> Option<(f64, f64)> {
        self.storm_tools.target.or_else(|| self.storm_tools.rotations.first().map(|r| r.position))
    }

    pub fn storm_panel(&mut self, ui: &mut egui::Ui) {
        if !self.storm_tools.show_panel {
            return;
        }
        let centre = geo::from_mercator(self.camera.center);
        egui::Panel::left("storm").default_size(250.0).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                egui::CollapsingHeader::new(egui::RichText::new("My location").heading()).default_open(true).show(ui, |ui| {
                match self.storm_tools.home {
                    Some((lat, lon)) => ui.weak(format!("Saved: {lat:.3}, {lon:.3}")),
                    None => ui.colored_label(egui::Color32::from_rgb(255, 180, 60), "No location yet. Type your city below."),
                };
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.storm_tools.locating.is_none(), egui::Button::new("Find me")).clicked() {
                        self.locate(ui.ctx());
                    }
                    if ui.button("Use map centre").clicked() {
                        match location::save(centre) {
                            Ok(()) => self.go_home(ui.ctx(), centre),
                            Err(e) => self.storm_tools.location_note = format!("Could not save: {e}"),
                        }
                    }
                });
                ui.label(&self.storm_tools.location_note);
                self.city_search(ui);
                });
                ui.separator();
                egui::CollapsingHeader::new(egui::RichText::new("Storm analysis").heading()).default_open(true).show(ui, |ui| {
                ui.strong("Rotation");
                ui.weak(WARNING_NOTE);
                if self.volumes.is_empty() {
                    ui.label("Load a radar first.");
                    return;
                }
                if !self.searched() {
                    ui.label("Checking this scan...");
                } else if self.storm_tools.rotations.is_empty() {
                    ui.label("None picked up in this scan. This does not rule out a tornado.");
                }
                let mut jump = None;
                for r in &self.storm_tools.rotations {
                    let near = self.storm_tools.towns.iter().map(|t| (geo::distance_bearing(t.position, r.position), t))
                        .min_by(|a, b| a.0.0.total_cmp(&b.0.0));
                    let place = near.map_or_else(String::new, |((km, bearing), t)| format!("{km:.0} km {} of {}", compass(bearing), t.name));
                    let text = format!(
                        "{:.0} mph change{}\n{place}\nbeam {:.0} ft above radar",
                        r.delta_ms * 2.23694,
                        if r.debris { ", possible debris" } else { "" },
                        r.beam_height_km * 3280.84
                    );
                    if ui.button(text).clicked() {
                        jump = Some(r.position);
                    }
                }
                if let Some(p) = jump {
                    self.storm_tools.target = Some(p);
                    self.camera.center = geo::to_mercator(p);
                    self.camera.world_px = self.camera.world_px.max(256.0 * 512.0);
                }
                ui.separator();

                ui.strong("Where is it going?");
                ui.label("Double-click any storm on the map to follow it.");
                if self.storm_tools.target.is_some() && ui.button("Stop following").clicked() {
                    self.storm_tools.target = None;
                }
                let Some(from) = self.followed() else { return };
                let Some(m) = self.storm_tools.motion else {
                    ui.label("No motion estimate. Press Load loop: it needs at least two scans and a clear rain pattern.");
                    return;
                };
                ui.label(format!(
                    "Moving {} at {:.0} mph ({} scan pairs)",
                    compass(m.toward_deg), m.speed_ms * 2.23694, m.pairs
                ));
                if ui.button("Use for SRV").clicked() {
                    self.storm = Storm { toward_deg: m.toward_deg.round() % 360.0, speed_ms: m.speed_ms };
                }
                if let Some(home) = self.storm_tools.home {
                    match analysis::minutes_to(from, m, home) {
                        Some(min) => ui.colored_label(Color32::from_rgb(255, 120, 80), format!("Your location is in the path: about {min:.0} min")),
                        None => ui.label("Your location is outside this estimate. That is not an all-clear."),
                    };
                }
                let mut hits: Vec<_> = self.storm_tools.towns.iter()
                    .filter_map(|t| analysis::minutes_to(from, m, t.position).map(|min| (min, t)))
                    .collect();
                hits.sort_by(|a, b| a.0.total_cmp(&b.0));
                if !hits.is_empty() {
                    ui.label("Larger towns in the path (minutes after this scan):");
                    for (min, t) in hits.iter().take(10) {
                        ui.label(format!("{min:>3.0} min  {}, {}", t.name, t.state));
                    }
                }
                });
                ui.separator();
                self.extras_panel(ui);
            });
        });
    }

    /// Towns, your location, rotation markers and the path cone.
    pub fn draw_storm_overlay(&self, painter: &egui::Painter, rect: Rect) {
        let tools = &self.storm_tools;
        let screen = |p: (f64, f64)| {
            let (x, y) = self.camera.project(p);
            rect.center() + vec2(x, y)
        };
        let zoom = self.camera.world_px / 256.0;
        if tools.show_towns && zoom >= 64.0 {
            // Bigger places first; skip labels that would collide.
            let mut taken: Vec<Rect> = Vec::new();
            for town in tools.towns.iter().filter(|t| zoom >= 256.0 || t.population > 20_000) {
                let at = screen(town.position);
                if !rect.contains(at) {
                    continue;
                }
                let galley = painter.layout_no_wrap(town.name.into(), egui::FontId::proportional(12.0), Color32::WHITE);
                let area = Rect::from_min_size(at + vec2(4.0, -7.0), galley.size());
                if taken.iter().any(|r| r.intersects(area)) {
                    continue;
                }
                painter.circle_filled(at, 2.0, Color32::WHITE);
                painter.galley(area.min + vec2(1.0, 1.0), painter.layout_no_wrap(town.name.into(), egui::FontId::proportional(12.0), Color32::BLACK), Color32::BLACK);
                painter.galley(area.min, galley, Color32::WHITE);
                taken.push(area);
            }
        }
        if let (Some(from), Some(m)) = (self.followed(), tools.motion) {
            if m.speed_ms >= 2.0 {
                let (mut left, mut right) = (vec![screen(from)], Vec::new());
                for minutes in [15.0, 30.0, 45.0, 60.0] {
                    let seconds = minutes * 60.0;
                    let mid = analysis::position_after(from, m, seconds);
                    let half = analysis::cone_km(m, seconds);
                    left.push(screen(geo::destination(mid, m.toward_deg - 90.0, half)));
                    right.push(screen(geo::destination(mid, m.toward_deg + 90.0, half)));
                    painter.circle_filled(screen(mid), 3.0, Color32::WHITE);
                    painter.text(screen(mid) + vec2(5.0, 0.0), egui::Align2::LEFT_CENTER, format!("+{minutes:.0} min"), egui::FontId::proportional(12.0), Color32::WHITE);
                }
                left.extend(right.into_iter().rev());
                painter.add(Shape::closed_line(left, Stroke::new(1.5, Color32::WHITE)));
            }
        }
        if tools.show_rotation {
            for r in &tools.rotations {
                let at = screen(r.position);
                let c = if r.debris { Color32::from_rgb(255, 0, 255) } else { Color32::WHITE };
                painter.circle_stroke(at, 11.0, Stroke::new(3.0, Color32::BLACK));
                painter.circle_stroke(at, 11.0, Stroke::new(1.5, c));
                // Two arrow heads suggest counterclockwise turning.
                for (dx, dir) in [(11.0f32, -1.0f32), (-11.0, 1.0)] {
                    let tip = at + vec2(dx, 0.0);
                    painter.add(Shape::convex_polygon(vec![tip + vec2(-4.0, 0.0), tip + vec2(4.0, 0.0), tip + vec2(0.0, 6.0 * dir)], c, Stroke::NONE));
                }
            }
        }
        if let Some((centre, half)) = tools.storm_box {
            let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                .map(|(x, y)| screen(floor::point(centre, x * half, y * half)));
            painter.add(Shape::closed_line(corners.to_vec(), Stroke::new(3.0, Color32::BLACK)));
            painter.add(Shape::closed_line(corners.to_vec(), Stroke::new(1.5, Color32::YELLOW)));
        }
        if let Some(home) = tools.home {
            painter.circle(screen(home), 6.0, Color32::from_rgb(0, 200, 255), Stroke::new(2.0, Color32::WHITE));
        }
    }

    /// Open the 3D view of a freshly chosen box.
    pub fn choose_box(&mut self, centre: (f64, f64), half_km: f64) {
        let half = half_km.clamp(10.0, 100.0);
        self.storm_tools.storm_box = Some((centre, half));
        self.storm_tools.picking = false;
        self.open_3d();
    }

    /// Open the 3D view on the chosen box, else the followed storm, else the middle of the map.
    pub fn open_3d(&mut self) {
        let centre = geo::from_mercator(self.camera.center);
        match self.storm_tools.storm_box {
            Some((c, half)) => (self.storm_tools.centre3d, self.storm_tools.half_km) = (c, half),
            None => self.storm_tools.centre3d = self.followed().unwrap_or(centre),
        }
        self.storm_tools.show_3d = true;
    }

    pub fn view_3d(&mut self, ui: &mut egui::Ui) {
        let Some(vol) = self.volumes.get(self.frame) else {
            ui.label("Load a radar first.");
            return;
        };
        let tools = &mut self.storm_tools;
        ui.horizontal(|ui| {
            ui.label("3D style");
            let before = tools.style;
            ui.selectable_value(&mut tools.style, Style::Classic, "Classic");
            ui.selectable_value(&mut tools.style, Style::Surfaces, "Surfaces");
            ui.selectable_value(&mut tools.style, Style::Cloud, "Cloud");
            if before != tools.style {
                // The street map suits the classic view; the others use plain ground.
                tools.map_on_floor = tools.style == Style::Classic;
                // A cloud is drawn from rain, not from wind.
                if tools.style == Style::Cloud {
                    tools.kind3d = Kind::Reflectivity;
                }
            }
            ui.checkbox(&mut tools.funnel, "Rotation funnel");
        });
        // The cloud has no settings here: it is always drawn from all the rain.
        if tools.style != Style::Cloud {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut tools.kind3d, Kind::Reflectivity, "REF");
                ui.selectable_value(&mut tools.kind3d, Kind::Velocity, "VEL");
                ui.selectable_value(&mut tools.kind3d, Kind::StormRelative, "SRV");
                ui.separator();
                ui.label("Hide weaker than");
                if tools.kind3d == Kind::Reflectivity {
                    ui.add(egui::Slider::new(&mut tools.threshold, 5.0..=60.0).fixed_decimals(0).suffix(" dBZ"));
                } else {
                    ui.add(egui::Slider::new(&mut tools.wind_threshold, 0.0..=100.0).fixed_decimals(0).suffix(" mph"));
                }
                if tools.style == Style::Classic {
                    ui.checkbox(&mut tools.solid, "Solid");
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label("Look inside: cut from");
            let before = (tools.side, tools.cut > 0.0);
            egui::ComboBox::from_id_salt("side").selected_text(format!("{:?}", tools.side)).width(70.0).show_ui(ui, |ui| {
                for side in Side::ALL {
                    ui.selectable_value(&mut tools.side, side, format!("{side:?}"));
                }
            });
            ui.add(egui::Slider::new(&mut tools.cut, 0.0..=0.95).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
            // Turn to face a new cut.
            if tools.cut > 0.0 && before != (tools.side, true) {
                (tools.orbit.yaw, tools.orbit.pitch) = tools.side.view();
            }
            if tools.side == Side::Top && tools.cut > 0.0 {
                ui.label(format!("slice at {:.0} kft", TOP_KM * (1.0 - tools.cut) * 3.28084));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Box half-width");
            ui.add(egui::Slider::new(&mut tools.half_km, 10.0..=100.0).fixed_decimals(0).suffix(" km"));
            if ui.button("Pick another storm").clicked() {
                tools.show_3d = false;
                tools.picking = true;
            }
            ui.checkbox(&mut tools.map_on_floor, "Map");
            ui.checkbox(&mut tools.radar_on_floor, "Radar on ground");
            if ui.selectable_label(tools.orbit.eye, "Stand under the storm").on_hover_text("View from the ground, looking at the storm").clicked() {
                tools.orbit.eye = !tools.orbit.eye;
                if tools.orbit.eye {
                    (tools.orbit.pitch, tools.orbit.zoom, tools.cut) = (12.0, 1.0, 0.0);
                    tools.map_on_floor = true;
                    tools.radar_on_floor = false;
                } else {
                    tools.orbit.pitch = 28.0;
                }
            }
            if ui.button("Look from below").clicked() {
                (tools.orbit.eye, tools.orbit.pitch) = (false, -35.0);
            }
            if ui.button("Look from above").clicked() {
                (tools.orbit.eye, tools.orbit.pitch) = (false, 35.0);
            }
        });
        let taller = tools.stage.grid().map_or(1.0, |g| g.stretch());
        ui.weak(format!(
            "Drag to rotate, scroll to zoom. Heights are above the radar, drawn {taller:.1}x taller. Empty space under the storm may be below the beam.",
        ));
        ui.weak(match tools.style {
            Style::Cloud => "Illustration only: radar sees rain and hail, not cloud. White is weak echo, dark is strong.",
            Style::Surfaces => "Shells: green is the weakest level shown, orange stronger, magenta the strongest. The funnel marks radar rotation; it is not a picture of a tornado.",
            Style::Classic => "The funnel marks radar rotation; it is not a picture of a tornado.",
        });
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        if response.dragged() {
            let d = response.drag_delta();
            tools.orbit.yaw = (tools.orbit.yaw - d.x as f64 * 0.4).rem_euclid(360.0);
            tools.orbit.pitch = if tools.orbit.eye {
                // Drag up to look up at the storm.
                (tools.orbit.pitch - d.y as f64 * 0.2).clamp(0.0, 45.0)
            } else {
                (tools.orbit.pitch + d.y as f64 * 0.4).clamp(-80.0, 89.0)
            };
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y) as f64;
            tools.orbit.zoom = (tools.orbit.zoom * (scroll * 0.002).exp()).clamp(0.5, 5.0);
        }
        let key = (self.generation, self.frame, tools.kind3d, self.storm, tools.centre3d, tools.half_km.round() as u32, self.smooth);
        // Resizing the box with the slider resizes the outline on the map too.
        if let Some((_, half)) = &mut tools.storm_box {
            *half = tools.half_km.round();
        }
        self.tiles.receive(ui.ctx());
        let half = tools.half_km.round();
        let plain = tools.style != Style::Classic;
        let floor_key = (key.0, key.1, key.4, key.5, tools.map_on_floor, tools.radar_on_floor, plain);
        // Map tiles arrive one by one; repaint the ground at most twice a second for them.
        let new_tiles = tools.map_on_floor && tools.floor_tiles != self.tiles.version;
        if tools.floor_key != Some(floor_key) || (new_tiles && tools.floor_at.elapsed().as_millis() >= 500) {
            (tools.floor_key, tools.floor_tiles, tools.floor_at) = (Some(floor_key), self.tiles.version, std::time::Instant::now());
            let tiles = tools.map_on_floor.then_some(&mut self.tiles);
            let floor = floor::paint(vol, &self.layers.lines, tiles, tools.centre3d, half, tools.radar_on_floor, plain);
            tools.stage.set_floor(floor);
        } else if new_tiles {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        // Draw coarser while dragging so it keeps up with the mouse.
        let shrink = if response.dragged() { 3.0 } else { 1.5 };
        let size = [(rect.width() / shrink).max(2.0) as usize, (rect.height() / shrink).max(2.0) as usize];
        let threshold = if tools.kind3d == Kind::Reflectivity { tools.threshold } else { tools.wind_threshold / 2.23694 };
        let look = Look { style: tools.style, threshold, side: tools.side, cut: tools.cut, solid: tools.solid, smooth: self.smooth };
        let working = tools.stage.want(ui.ctx(), vol, key, View { orbit: tools.orbit, size, look });
        let painter = ui.painter_at(rect);
        let Some(picture) = &tools.stage.picture else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Building the 3D storm...", egui::FontId::proportional(16.0), Color32::WHITE);
            return;
        };
        // Everything drawn on top follows the picture on screen, not the one still coming.
        let grid = &picture.grid;
        let (orbit, look, centre3d) = (picture.view.orbit, picture.view.look, picture.key.4);
        let scene = Scene { grid, orbit, rect };
        let (sky, ground) = match tools.style {
            Style::Classic => (Color32::from_rgb(15, 18, 24), Color32::from_rgb(15, 18, 24)),
            Style::Surfaces => (Color32::from_rgb(32, 32, 34), Color32::from_rgb(32, 32, 34)),
            Style::Cloud => (Color32::from_rgb(36, 62, 108), Color32::from_rgb(112, 138, 170)),
        };
        let eye = orbit.eye;
        Scene::background(&painter, rect, sky, ground);
        if !eye {
            scene.back_walls(&painter);
            // Under the picture, so the storm can pass in front of the words.
            scene.compass_words(&painter);
        }
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(picture.texture.id(), rect, uv, Color32::WHITE);
        if working {
            painter.text(rect.left_top() + vec2(8.0, 6.0), egui::Align2::LEFT_TOP, "updating...", egui::FontId::proportional(12.0), Color32::from_white_alpha(150));
        }
        if !eye {
            scene.edges(&painter);
        }
        let at = |p: [f64; 3]| scene.at(p);
        let h = grid.half_km;
        let corners = [[-h, -h], [h, -h], [h, h], [-h, h]];
        // Outline of the cut face.
        if look.cut > 0.0 && !eye {
            let (low, high) = grid.bounds(look.side, look.cut);
            // `bounds` is in drawn units; `at` expects real height.
            let (z0, z1) = (low[2] / grid.stretch(), high[2] / grid.stretch());
            let face = match look.side {
                Side::South => [[low[0], low[1], z0], [high[0], low[1], z0], [high[0], low[1], z1], [low[0], low[1], z1]],
                Side::North => [[low[0], high[1], z0], [high[0], high[1], z0], [high[0], high[1], z1], [low[0], high[1], z1]],
                Side::West => [[low[0], low[1], z0], [low[0], high[1], z0], [low[0], high[1], z1], [low[0], low[1], z1]],
                Side::East => [[high[0], low[1], z0], [high[0], high[1], z0], [high[0], high[1], z1], [high[0], low[1], z1]],
                Side::Top => [[low[0], low[1], z1], [high[0], low[1], z1], [high[0], high[1], z1], [low[0], high[1], z1]],
            };
            painter.add(Shape::closed_line(face.iter().map(|p| at(*p)).collect(), Stroke::new(1.5, Color32::YELLOW)));
        }
        // Height marks go up the leftmost, nearest edge of what is left after cutting.
        let (low, high) = grid.bounds(look.side, look.cut);
        let left = [[low[0], low[1]], [high[0], low[1]], [high[0], high[1]], [low[0], high[1]]]
            .into_iter()
            .min_by(|a, b| {
                let (p, q) = (at([a[0], a[1], 0.0]), at([b[0], b[1], 0.0]));
                // Edges closer than a pixel across count as level; then take the lower one.
                (p.x.round(), -p.y).partial_cmp(&(q.x.round(), -q.y)).unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(corners[0]);
        for kft in [10.0, 20.0, 30.0, 40.0, 50.0] {
            let z = kft * 0.3048;
            if z <= high[2] / grid.stretch() && !eye {
                painter.text(at([left[0], left[1], z]), egui::Align2::RIGHT_CENTER, format!("{kft:.0} kft "), egui::FontId::proportional(12.0), Color32::WHITE);
            }
        }
        // Names of the biggest places in the box, standing on the ground.
        let inside = tools.towns.iter().filter_map(|t| {
            let (km, bearing) = geo::distance_bearing(centre3d, t.position);
            let (east, north) = (km * bearing.to_radians().sin(), km * bearing.to_radians().cos());
            (east.abs() < h && north.abs() < h).then_some((t.name, east, north))
        });
        for (name, east, north) in inside.take(12) {
            let p = at([east, north, 0.0]);
            painter.circle_filled(p, 2.5, Color32::WHITE);
            let font = egui::FontId::proportional(13.0);
            painter.text(p + vec2(6.0, 1.0), egui::Align2::LEFT_CENTER, name, font.clone(), Color32::BLACK);
            painter.text(p + vec2(5.0, 0.0), egui::Align2::LEFT_CENTER, name, font, Color32::WHITE);
        }
        // Rotation found by the radar: a funnel shape following each measured column.
        if tools.funnel {
            if tools.columns_for != Some((self.generation, self.frame)) && tools.rotations_for == Some((self.generation, self.frame)) {
                tools.columns = tools.rotations.iter().map(|r| analysis::column(vol, r.position)).collect();
                tools.columns_for = Some((self.generation, self.frame));
            }
            let time = ui.input(|i| i.time);
            for column in &tools.columns {
                scene.funnel(&painter, centre3d, vol.position, column, time, look.style == Style::Cloud);
            }
            if !tools.columns.is_empty() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
            }
        }
        strikes(ui.ctx(), &painter, &scene, centre3d, &tools.lightning.visible());
        // Required by the OpenStreetMap tile policy.
        if tools.map_on_floor {
            let corner = Rect::from_min_max(rect.right_bottom() - vec2(330.0, 20.0), rect.right_bottom());
            ui.painter().rect_filled(corner, 0.0, Color32::from_black_alpha(200));
            let (credit, url) = self.tiles.credit();
            if url.is_empty() {
                ui.put(corner, egui::Label::new(credit));
            } else {
                ui.put(corner, egui::Hyperlink::from_label_and_url(credit, url));
            }
        }
    }
}

pub fn compass(degrees: f64) -> &'static str {
    ["N", "NE", "E", "SE", "S", "SW", "W", "NW"][((degrees + 22.5).rem_euclid(360.0) / 45.0) as usize % 8]
}
