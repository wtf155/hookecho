//! CPU rendering of the radar overlay and the vertical cross section.

use crate::geo;
use crate::radar::{Kind, Storm, Sweep, Volume};

#[derive(Clone, Copy, PartialEq)]
pub struct Camera {
    /// Web Mercator position at the centre of the view.
    pub center: (f64, f64),
    /// Screen pixels across the whole world.
    pub world_px: f64,
}

impl Camera {
    /// Pixel offset from the view centre -> (lat, lon).
    pub fn unproject(&self, dx: f64, dy: f64) -> (f64, f64) {
        geo::from_mercator((self.center.0 + dx / self.world_px, self.center.1 + dy / self.world_px))
    }

    /// (lat, lon) -> pixel offset from the view centre.
    pub fn project(&self, p: (f64, f64)) -> (f32, f32) {
        let m = geo::to_mercator(p);
        (((m.0 - self.center.0) * self.world_px) as f32, ((m.1 - self.center.1) * self.world_px) as f32)
    }
}

/// Transparent RGBA image of one sweep, so the map shows through.
pub fn overlay(vol: &Volume, sweep: &Sweep, kind: Kind, storm: Storm, smooth: bool, cam: Camera, w: usize, h: usize, alpha: u8) -> Vec<u8> {
    let mut rgba = vec![0u8; w * h * 4];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let rows = h.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (band, chunk) in rgba.chunks_mut(rows * w * 4).enumerate() {
            scope.spawn(move || {
                for (i, px) in chunk.chunks_exact_mut(4).enumerate() {
                    let (x, y) = (i % w, band * rows + i / w);
                    let at = cam.unproject(x as f64 + 0.5 - w as f64 / 2.0, y as f64 + 0.5 - h as f64 / 2.0);
                    let (ground, azimuth) = geo::distance_bearing(vol.position, at);
                    if ground > 470.0 {
                        continue;
                    }
                    let value = sweep.at(kind, storm, smooth, azimuth, ground, vol.altitude_km);
                    if let Some(c) = value.and_then(|v| kind.color(v)) {
                        px.copy_from_slice(&[c[0], c[1], c[2], alpha]);
                    }
                }
            });
        }
    });
    rgba
}

pub const SECTION_TOP_KM: f64 = 18.0;

/// Vertical slice from `a` to `b`: columns are distance, rows are height above sea level.
/// Each pixel takes the tilt whose beam centre passes closest. Gaps are left blank
/// where no beam (about 0.95 degrees wide) actually sampled the air.
pub fn cross_section(vol: &Volume, sweeps: &[Sweep], kind: Kind, storm: Storm, smooth: bool, a: (f64, f64), b: (f64, f64), w: usize, h: usize) -> Vec<u8> {
    let mut rgba = [15u8, 18, 24, 255].repeat(w * h);
    let (length, bearing) = geo::distance_bearing(a, b);
    let half_width = 0.475f64.to_radians().tan();
    for x in 0..w {
        let point = geo::destination(a, bearing, length * (x as f64 + 0.5) / w as f64);
        let (ground, azimuth) = geo::distance_bearing(vol.position, point);
        let beams: Vec<(f64, f64, &Sweep)> = sweeps
            .iter()
            .map(|s| {
                let slant = geo::slant_range(ground, s.elevation as f64, vol.altitude_km);
                (geo::beam_height(slant, s.elevation as f64, vol.altitude_km), slant * half_width, s)
            })
            .collect();
        for y in 0..h {
            let height = SECTION_TOP_KM * ((h - y) as f64 - 0.5) / h as f64;
            let nearest = beams.iter().min_by(|p, q| (p.0 - height).abs().total_cmp(&(q.0 - height).abs()));
            let Some(&(center, half, sweep)) = nearest else { continue };
            if (center - height).abs() > half.max(0.15) {
                continue;
            }
            let value = sweep.at(kind, storm, smooth, azimuth, ground, vol.altitude_km);
            if let Some(c) = value.and_then(|v| kind.color(v)) {
                rgba[(y * w + x) * 4..][..3].copy_from_slice(&c);
            }
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{products, radar};

    /// Run with: SAMPLE=path/to/file cargo test -- --nocapture
    #[test]
    fn sample_file_draws_every_product() {
        let Ok(path) = std::env::var("SAMPLE") else { return };
        let vol = radar::open(&path).unwrap();
        let cam = Camera { center: geo::to_mercator(vol.position), world_px: 256.0 * 128.0 };
        let storm = Storm { toward_deg: 45.0, speed_ms: 15.0 };
        let a = geo::destination(vol.position, 225.0, 120.0);
        let b = geo::destination(vol.position, 45.0, 120.0);
        for kind in Kind::ALL {
            let sweeps = products::build(&vol, kind);
            // Older scans lack some products.
            let Some(first) = sweeps.first() else { continue };
            let image = overlay(&vol, first, kind, storm, true, cam, 400, 400, 200);
            let lit = image.chunks_exact(4).filter(|p| p[3] != 0).count();
            let slice = cross_section(&vol, &sweeps, kind, storm, true, a, b, 200, 100);
            let cut = slice.chunks_exact(4).filter(|p| p[..3] != [15, 18, 24]).count();
            println!("{}: {} tilts, {lit} map pixels, {cut} section pixels", kind.short(), sweeps.len());
        }
    }
}
