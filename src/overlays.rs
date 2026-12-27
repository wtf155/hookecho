//! Map lines, alerts, storm reports and the outlook: toggles, drawing and the alert list.

use crate::feeds::{self, Alert, Feed, Outlook, Report};
use crate::view::Camera;
use crate::{App, geo, lines};
use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, vec2};
use std::time::Duration;

pub struct Layers {
    pub lines: Vec<lines::Line>,
    show_lines: bool,
    show_warnings: bool,
    show_watches: bool,
    show_reports: bool,
    show_outlook: bool,
    show_list: bool,
    near_only: bool,
    alerts: Feed<Alert>,
    reports: Feed<Report>,
    outlook: Feed<Outlook>,
    /// Alert picked on the map; its entry in the list is opened once.
    selected: Option<String>,
}

fn color(event: &str) -> Color32 {
    match event {
        "Tornado Warning" => Color32::from_rgb(255, 40, 40),
        "Severe Thunderstorm Warning" => Color32::from_rgb(255, 220, 0),
        "Flash Flood Warning" => Color32::from_rgb(0, 230, 0),
        "Tornado Watch" => Color32::from_rgb(255, 120, 190),
        _ => Color32::from_rgb(190, 130, 255),
    }
}

fn screen(camera: Camera, rect: Rect, p: (f64, f64)) -> Pos2 {
    let (x, y) = camera.project(p);
    rect.center() + vec2(x, y)
}

impl Layers {
    pub fn new() -> Self {
        Layers {
            lines: lines::load(),
            show_lines: true,
            show_warnings: true,
            show_watches: true,
            show_reports: false,
            show_outlook: false,
            show_list: true,
            near_only: false,
            alerts: Feed::new(),
            reports: Feed::new(),
            outlook: Feed::new(),
            selected: None,
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        self.alerts.poll(ctx, Duration::from_secs(60), feeds::alerts);
        if self.show_reports {
            self.reports.poll(ctx, Duration::from_secs(300), feeds::reports);
        }
        if self.show_outlook {
            self.outlook.poll(ctx, Duration::from_secs(1800), feeds::outlook);
        }
    }

    pub fn toggles(&mut self, ui: &mut egui::Ui) {
        use crate::switch::switch;
        ui.add(switch(&mut self.show_lines, "County/highway lines"));
        ui.add(switch(&mut self.show_warnings, "Warnings"));
        ui.add(switch(&mut self.show_watches, "Watches"));
        ui.add(switch(&mut self.show_reports, "Storm reports"));
        ui.add(switch(&mut self.show_outlook, "Outlook"));
        ui.add(switch(&mut self.show_list, "Alert list"));
        for (on, name, status) in [
            (self.show_reports, "Reports", self.reports.status()),
            (self.show_outlook, "Outlook", self.outlook.status()),
        ] {
            if on {
                ui.weak(format!("{name}: {status}"));
            }
        }
    }

    fn shown(&self, alert: &Alert) -> bool {
        if alert.is_watch() { self.show_watches } else { self.show_warnings }
    }

    /// The alert's own polygon, or else the outlines of the counties it names.
    fn outlines<'a>(&'a self, alert: &'a Alert) -> Vec<&'a [(f64, f64)]> {
        if alert.rings.is_empty() {
            alert.counties.iter().flat_map(|c| lines::county(&self.lines, *c)).map(|l| l.points.as_slice()).collect()
        } else {
            alert.rings.iter().map(Vec::as_slice).collect()
        }
    }

    pub fn draw(&self, painter: &egui::Painter, rect: Rect, camera: Camera, current: bool) {
        if self.show_lines {
            lines::draw(&self.lines, painter, rect, camera);
        }
        if !current {
            return;
        }
        let ring = |points: &[(f64, f64)], stroke: Stroke| {
            painter.add(Shape::closed_line(points.iter().map(|p| screen(camera, rect, *p)).collect(), stroke));
        };
        if self.show_outlook {
            for area in &self.outlook.items {
                let c = Color32::from_rgb(area.color[0], area.color[1], area.color[2]);
                area.rings.iter().for_each(|r| ring(r, Stroke::new(2.5, c)));
            }
        }
        // Least urgent first, so tornado warnings end up on top.
        for alert in self.alerts.items.iter().rev().filter(|a| self.shown(a)) {
            let width = if alert.is_watch() { 1.5 } else { 2.5 };
            self.outlines(alert).into_iter().for_each(|r| ring(r, Stroke::new(width, color(&alert.event))));
        }
    }

    /// Storm report markers, hover text and clicking on an alert.
    pub fn pointer(&mut self, painter: &egui::Painter, rect: Rect, camera: Camera, hover: Option<Pos2>, click: Option<Pos2>) {
        let mut tip = None;
        if self.show_reports {
            for report in &self.reports.items {
                let at = screen(camera, rect, report.position);
                if !rect.contains(at) {
                    continue;
                }
                let edge = Stroke::new(1.0, Color32::BLACK);
                match report.kind {
                    "Tornado" => {
                        let points = vec![at + vec2(-6.0, -5.0), at + vec2(6.0, -5.0), at + vec2(0.0, 7.0)];
                        painter.add(Shape::convex_polygon(points, Color32::RED, edge));
                    }
                    "Hail" => {
                        painter.circle(at, 4.5, Color32::GREEN, edge);
                    }
                    _ => {
                        painter.rect_filled(Rect::from_center_size(at, vec2(8.0, 8.0)), 0.0, Color32::from_rgb(80, 160, 255));
                    }
                }
                if hover.is_some_and(|p| p.distance(at) < 8.0) {
                    tip = Some((at, format!("{} report {}Z  {}", report.kind, report.time, report.text)));
                }
            }
        }
        if let (None, true, Some(pointer)) = (&tip, self.show_outlook, hover) {
            let here = camera.unproject((pointer.x - rect.center().x) as f64, (pointer.y - rect.center().y) as f64);
            // Areas are listed from lowest to highest risk.
            let risk = self.outlook.items.iter().rev().find(|o| feeds::inside(o.rings.iter().map(Vec::as_slice), here));
            if let Some(area) = risk {
                painter.text(rect.center_top() + vec2(0.0, 6.0), egui::Align2::CENTER_TOP, format!("Day 1 outlook here: {}", area.label), egui::FontId::proportional(14.0), Color32::WHITE);
            }
        }
        if let Some((at, text)) = tip {
            let galley = painter.layout(text, egui::FontId::proportional(13.0), Color32::WHITE, 320.0);
            let min = (at + vec2(10.0, 10.0)).min(rect.max - galley.size() - vec2(6.0, 6.0));
            let area = Rect::from_min_size(min, galley.size());
            painter.rect_filled(area.expand(5.0), 4.0, Color32::from_black_alpha(230));
            painter.galley(area.min, galley, Color32::WHITE);
        }
        if let Some(pointer) = click {
            let here = camera.unproject((pointer.x - rect.center().x) as f64, (pointer.y - rect.center().y) as f64);
            let hit = self.alerts.items.iter().find(|a| self.shown(a) && feeds::inside(self.outlines(a), here));
            if let Some(id) = hit.map(|a| a.id.clone()) {
                self.selected = Some(id);
                self.show_list = true;
            }
        }
    }
}

impl App {
    /// Side list of current warnings and watches with their full text.
    pub fn alert_panel(&mut self, ui: &mut egui::Ui) {
        if !self.layers.show_list {
            return;
        }
        let radar = self.volumes.get(self.frame).map(|v| v.position);
        let mut goto = None;
        egui::Panel::right("alerts").default_size(300.0).show(ui, |ui| {
            let layers = &mut self.layers;
            ui.heading("Warnings and watches");
            ui.label(layers.alerts.status());
            if radar.is_some() && !self.live {
                ui.strong("These are CURRENT alerts. They are not drawn over a saved file.");
            }
            ui.add_enabled(radar.is_some(), egui::Checkbox::new(&mut layers.near_only, "Only within 300 km of this radar"));
            ui.separator();
            let near = |layers: &Layers, alert: &Alert| {
                let Some(site) = radar.filter(|_| layers.near_only) else { return true };
                layers.outlines(alert).iter().any(|r| r.iter().any(|p| geo::distance_bearing(site, *p).0 < 300.0))
            };
            let list: Vec<usize> = (0..layers.alerts.items.len()).filter(|i| near(layers, &layers.alerts.items[*i])).collect();
            if layers.alerts.loaded() && list.is_empty() {
                ui.label("None active in this list.");
            }
            let open = layers.selected.take();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for i in list {
                    let alert = &layers.alerts.items[i];
                    let picked = open.as_ref() == Some(&alert.id);
                    let title = egui::RichText::new(format!("{} until {}\n{}", alert.event, alert.until, short(&alert.area)))
                        .color(color(&alert.event));
                    let response = egui::CollapsingHeader::new(title)
                        .id_salt(&alert.id)
                        .open(picked.then_some(true))
                        .show(ui, |ui| {
                            if ui.button("Show on map").clicked() {
                                goto = bounds(&layers.outlines(alert));
                            }
                            for text in [&alert.headline, &alert.area, &alert.description, &alert.instruction] {
                                if !text.is_empty() {
                                    ui.label(text);
                                    ui.add_space(6.0);
                                }
                            }
                        });
                    if picked {
                        response.header_response.scroll_to_me(Some(egui::Align::TOP));
                    }
                }
            });
        });
        if let Some((min, max)) = goto {
            let (a, b) = (geo::to_mercator(min), geo::to_mercator(max));
            let fit = |pixels: f32, span: f64| pixels as f64 * 0.6 / span.abs().max(1e-6);
            let world = fit(self.map_rect.width(), b.0 - a.0).min(fit(self.map_rect.height(), b.1 - a.1));
            self.camera.world_px = world.clamp(256.0 * 16.0, 256.0 * 2048.0);
            self.camera.center = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            ui.ctx().request_repaint();
        }
    }
}

fn short(area: &str) -> String {
    match area.char_indices().nth(60) {
        Some((end, _)) => format!("{}...", &area[..end]),
        None => area.to_string(),
    }
}

/// South-west and north-east corners.
fn bounds(rings: &[&[(f64, f64)]]) -> Option<((f64, f64), (f64, f64))> {
    let mut points = rings.iter().flat_map(|r| r.iter().copied());
    let first = points.next()?;
    Some(points.fold((first, first), |(lo, hi), p| ((lo.0.min(p.0), lo.1.min(p.1)), (hi.0.max(p.0), hi.1.max(p.1)))))
}
