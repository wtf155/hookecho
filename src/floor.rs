//! The ground picture under the 3D storm: street map, borders, highways and low-level radar.

use crate::geo;
use nexrad_model::data::MomentValue;
use crate::lines::Line;
use crate::radar::{self, Kind, Storm, Volume};
use crate::tiles::Tiles;
use std::collections::HashMap;

/// Pixels along each side of the ground picture.
pub const FLOOR: usize = 512;
const BARE: [u8; 3] = [34, 44, 40];
/// Background for the surface and cloud styles.
pub const DARK: [u8; 3] = [32, 32, 34];

/// Bright bands for the ground under the surface style.
fn bright(dbz: f32) -> Option<[u8; 3]> {
    const BANDS: [(f32, [u8; 3]); 8] = [
        (8.0, [150, 150, 235]), (16.0, [60, 120, 240]), (23.0, [0, 225, 0]), (30.0, [0, 140, 0]),
        (36.0, [255, 240, 0]), (42.0, [255, 150, 0]), (48.0, [235, 0, 0]), (58.0, [250, 0, 240]),
    ];
    BANDS.iter().rev().find(|(min, _)| dbz >= *min).map(|b| b.1)
}

/// (east, north) km from the centre -> (lat, lon).
pub fn point(centre: (f64, f64), east: f64, north: f64) -> (f64, f64) {
    geo::destination(centre, east.atan2(north).to_degrees(), east.hypot(north))
}

/// Tile zoom whose pixels are no finer than needed for a box this wide.
pub fn tile_zoom(lat: f64, half_km: f64) -> u8 {
    let metres_per_pixel = 2000.0 * half_km / FLOOR as f64;
    (156_543.0 * lat.to_radians().cos() / metres_per_pixel).log2().floor().clamp(5.0, 13.0) as u8
}

/// Row 0 is the south edge. Only the tiles under the box are asked for.
pub fn paint(
    vol: &Volume,
    lines: &[Line],
    tiles: Option<&mut Tiles>,
    centre: (f64, f64),
    half_km: f64,
    radar_on: bool,
    plain: bool,
) -> Vec<[u8; 3]> {
    let mut out = vec![if plain { DARK } else { BARE }; FLOOR * FLOOR];
    let rain = radar_on.then(|| radar::sweeps(&vol.scan, Kind::Reflectivity).into_iter().next()).flatten();
    let zoom = tile_zoom(centre.0, half_km).min(tiles.as_ref().map_or(19, |t| t.max_zoom()));
    let world = (1u32 << zoom) as f64;
    let mut tiles = tiles;
    let mut wanted = HashMap::new();
    let km = |i: usize| ((i as f64 + 0.5) / FLOOR as f64 * 2.0 - 1.0) * half_km;
    for j in 0..FLOOR {
        for i in 0..FLOOR {
            let at = point(centre, km(i), km(j));
            let pixel = &mut out[j * FLOOR + i];
            if let Some(tiles) = tiles.as_deref_mut() {
                let m = geo::to_mercator(at);
                let (x, y) = (m.0 * world, m.1 * world);
                let key = (zoom, x as u32, y as u32);
                if let Some(image) = wanted.entry(key).or_insert_with(|| tiles.pixels(key)) {
                    let [w, h] = image.resolution();
                    let px = (x.fract() * w as f64) as usize;
                    let py = (y.fract() * h as f64) as usize;
                    let c = image.pixels()[py.min(h - 1) * w + px.min(w - 1)];
                    // Dimmed so the storm stands out.
                    *pixel = [c.r(), c.g(), c.b()].map(|v| (v as u16 * 3 / 4) as u8);
                }
            }
            if let Some(sweep) = &rain {
                let (ground, azimuth) = geo::distance_bearing(vol.position, at);
                let value = sweep.at(Kind::Reflectivity, Storm { toward_deg: 0.0, speed_ms: 0.0 }, true, azimuth, ground, vol.altitude_km);
                if plain {
                    if let Some(c) = value.and_then(|v| match v {
                        MomentValue::Value(v) => bright(v),
                        _ => None,
                    }) {
                        *pixel = c;
                    }
                } else if let Some(c) = value.and_then(|v| Kind::Reflectivity.color(v)) {
                    for a in 0..3 {
                        pixel[a] = ((pixel[a] as u16 + c[a] as u16) / 2) as u8;
                    }
                }
            }
        }
    }
    // Borders and highways, so there is a map even without tiles.
    let to_pixel = |p: (f64, f64)| {
        let (d, bearing) = geo::distance_bearing(centre, p);
        let (s, c) = bearing.to_radians().sin_cos();
        let scale = FLOOR as f64 / (2.0 * half_km);
        ((d * s + half_km) * scale, (d * c + half_km) * scale)
    };
    let reach = half_km * 1.5;
    let (south_west, north_east) = (point(centre, -reach, -reach), point(centre, reach, reach));
    for line in lines {
        let colour = match line.layer {
            1 if plain => [150, 112, 30],
            0 => [235, 235, 235],
            1 => [150, 150, 150],
            _ => [255, 170, 60],
        };
        for pair in line.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.0.max(b.0) < south_west.0 || a.0.min(b.0) > north_east.0 || a.1.max(b.1) < south_west.1 || a.1.min(b.1) > north_east.1 {
                continue;
            }
            stroke(&mut out, to_pixel(a), to_pixel(b), colour);
        }
    }
    out
}

/// A two-pixel-wide straight line, clipped to the picture.
fn stroke(out: &mut [[u8; 3]], a: (f64, f64), b: (f64, f64), colour: [u8; 3]) {
    let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().clamp(1.0, 4.0 * FLOOR as f64) as usize;
    for n in 0..=steps {
        let t = n as f64 / steps as f64;
        let (x, y) = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
            let (x, y) = (x + dx, y + dy);
            if x >= 0.0 && y >= 0.0 && (x as usize) < FLOOR && (y as usize) < FLOOR {
                out[y as usize * FLOOR + x as usize] = colour;
            }
        }
    }
}

/// The square picked by dragging from one corner to another (mercator coordinates),
/// as its centre and half-width in km.
pub fn square(from: (f64, f64), to: (f64, f64)) -> ((f64, f64), f64) {
    let side = (to.0 - from.0).abs().max((to.1 - from.1).abs());
    let middle = (from.0 + side / 2.0 * (to.0 - from.0).signum(), from.1 + side / 2.0 * (to.1 - from.1).signum());
    let centre = geo::from_mercator(middle);
    let edge = geo::from_mercator((middle.0 + side / 2.0, middle.1));
    (centre, geo::distance_bearing(centre, edge).0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_from_drag_and_zoom() {
        let start = geo::to_mercator((41.8, -93.8));
        let end = geo::to_mercator((41.4, -93.2));
        let (centre, half) = square(start, end);
        // The longer side wins: 0.6 degrees of longitude is about 50 km at 41.6 N.
        assert!((half - 25.0).abs() < 1.0, "{half}");
        assert!(centre.1 > -93.8 && centre.0 < 41.8);
        assert_eq!(tile_zoom(41.6, 40.0), 9);
        assert!(tile_zoom(41.6, 10.0) > tile_zoom(41.6, 80.0));
    }
}
