//! State, county and highway lines compiled into the program (see tools/build_lines.py).

use crate::view::Camera;
use eframe::egui::{self, Color32, Rect, Stroke, vec2};

static DATA: &[u8] = include_bytes!("../assets/lines.bin");

pub struct Line {
    pub layer: u8,
    pub id: u32,
    pub points: Vec<(f64, f64)>,
    /// Mercator bounding box, for skipping what is off screen.
    min: (f64, f64),
    max: (f64, f64),
    mercator: Vec<(f64, f64)>,
}

pub fn load() -> Vec<Line> {
    let mut rest = DATA;
    let mut take = |n: usize| {
        let (head, tail) = rest.split_at_checked(n)?;
        rest = tail;
        Some(head)
    };
    let mut lines = Vec::new();
    while let Some(layer) = take(1) {
        let id = u32::from_le_bytes(take(4).unwrap().try_into().unwrap());
        let count = u32::from_le_bytes(take(4).unwrap().try_into().unwrap());
        let points: Vec<(f64, f64)> = take(count as usize * 8)
            .unwrap()
            .chunks_exact(8)
            .map(|c| {
                let part = |i: usize| i32::from_le_bytes(c[i..i + 4].try_into().unwrap()) as f64 / 1e4;
                (part(0), part(4))
            })
            .collect();
        let mercator: Vec<_> = points.iter().map(|p| crate::geo::to_mercator(*p)).collect();
        let fold = |start: f64, pick: fn(f64, f64) -> f64| {
            mercator.iter().fold((start, start), |a, m| (pick(a.0, m.0), pick(a.1, m.1)))
        };
        let (min, max) = (fold(f64::MAX, f64::min), fold(f64::MIN, f64::max));
        lines.push(Line { layer: layer[0], id, points, min, max, mercator });
    }
    lines.sort_by_key(|l| (l.layer, l.id));
    lines
}

/// Outlines of one county, by FIPS code.
pub fn county(lines: &[Line], fips: u32) -> impl Iterator<Item = &Line> {
    // The county layer is kept sorted by code, so this is a quick binary search.
    let start = lines.partition_point(|l| (l.layer, l.id) < (1, fips));
    lines[start..].iter().take_while(move |l| l.layer == 1 && l.id == fips)
}

pub fn draw(lines: &[Line], painter: &egui::Painter, rect: Rect, camera: Camera) {
    let half = (rect.width() as f64 / 2.0 / camera.world_px, rect.height() as f64 / 2.0 / camera.world_px);
    let zoom = camera.world_px / 256.0;
    // (layer, from this zoom factor, colour, width), drawn in this order.
    let styles = [
        (1u8, 48.0, Color32::from_white_alpha(70), 0.7),
        (2, 24.0, Color32::from_rgba_unmultiplied(255, 170, 60, 170), 1.2),
        (0, 0.0, Color32::from_white_alpha(170), 1.4),
    ];
    for (layer, from_zoom, color, width) in styles {
        if zoom < from_zoom {
            continue;
        }
        for line in lines.iter().filter(|l| l.layer == layer) {
            if line.max.0 < camera.center.0 - half.0
                || line.min.0 > camera.center.0 + half.0
                || line.max.1 < camera.center.1 - half.1
                || line.min.1 > camera.center.1 + half.1
            {
                continue;
            }
            let mut points = Vec::with_capacity(line.mercator.len());
            for (i, m) in line.mercator.iter().enumerate() {
                let p = rect.center()
                    + vec2(((m.0 - camera.center.0) * camera.world_px) as f32, ((m.1 - camera.center.1) * camera.world_px) as f32);
                // Points closer than a pixel add work and nothing to see.
                if i + 1 == line.mercator.len() || points.last().is_none_or(|q| p.distance(*q) > 1.0) {
                    points.push(p);
                }
            }
            painter.add(egui::Shape::line(points, Stroke::new(width, color)));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn built_in_lines_load() {
        let lines = super::load();
        // Polk County, Iowa (FIPS 19153) surrounds Des Moines.
        let polk: Vec<_> = super::county(&lines, 19153).collect();
        assert_eq!(polk.len(), 1);
        assert!(polk[0].points.iter().all(|p| (41.4..42.0).contains(&p.0) && (-94.0..-93.2).contains(&p.1)));
        assert!(lines.iter().any(|l| l.layer == 2));
    }
}
