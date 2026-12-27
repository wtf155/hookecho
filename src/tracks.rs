//! Storm cells (areas of heavy rain) followed through a loop, with a straight-line outlook.

use crate::analysis::slope;
use crate::geo;
use crate::radar::{self, Kind, Volume};
use nexrad_model::data::MomentValue;

const CORE_DBZ: f32 = 45.0;
/// Smallest area counted as a cell, in square km (grid points are 1 km apart).
const SMALLEST: usize = 15;
const REACH: usize = 230;

#[derive(Clone, Copy)]
pub struct Cell {
    /// East and north of the radar (km).
    pub at: (f64, f64),
    pub max_dbz: f32,
    pub area: usize,
}

/// Connected areas of at least CORE_DBZ on the lowest tilt, biggest first.
pub fn cells(vol: &Volume) -> Vec<Cell> {
    let Some(sweep) = radar::sweeps(&vol.scan, Kind::Reflectivity).into_iter().next() else { return Vec::new() };
    let side = 2 * REACH + 1;
    let mut grid = vec![0.0f32; side * side];
    for (i, value) in grid.iter_mut().enumerate() {
        let (east, north) = ((i % side) as f64 - REACH as f64, (i / side) as f64 - REACH as f64);
        let ground = east.hypot(north);
        if ground > REACH as f64 {
            continue;
        }
        let azimuth = east.atan2(north).to_degrees().rem_euclid(360.0);
        if let Some(MomentValue::Value(v)) = sweep.get(azimuth, sweep.slant(ground, vol.altitude_km)) {
            *value = v;
        }
    }
    find(&mut grid, side)
}

fn find(grid: &mut [f32], side: usize) -> Vec<Cell> {
    let mut out = Vec::new();
    for start in 0..grid.len() {
        if grid[start] < CORE_DBZ {
            continue;
        }
        let (mut stack, mut east, mut north, mut weight, mut area, mut max) = (vec![start], 0.0, 0.0, 0.0, 0, 0.0f32);
        let mut value = std::mem::take(&mut grid[start]);
        let mut values = vec![value];
        while let Some(i) = stack.pop() {
            value = values.pop().unwrap_or(CORE_DBZ);
            let (x, y) = (i % side, i / side);
            let w = value as f64;
            east += w * (x as f64 - (side / 2) as f64);
            north += w * (y as f64 - (side / 2) as f64);
            weight += w;
            area += 1;
            max = max.max(value);
            let around = [(x > 0).then(|| i - 1), (x + 1 < side).then(|| i + 1), i.checked_sub(side), Some(i + side)];
            for j in around.into_iter().flatten() {
                if j < grid.len() && grid[j] >= CORE_DBZ {
                    stack.push(j);
                    values.push(std::mem::take(&mut grid[j]));
                }
            }
        }
        if area >= SMALLEST {
            out.push(Cell { at: (east / weight, north / weight), max_dbz: max, area });
        }
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.area));
    out.truncate(25);
    out
}

pub struct Track {
    /// (seconds relative to the newest scan, cell), oldest first.
    pub history: Vec<(f64, Cell)>,
}

impl Track {
    pub fn latest(&self) -> Cell {
        self.history[self.history.len() - 1].1
    }

    /// Speed east and north in km per second, by least squares over the last few scans.
    pub fn velocity(&self) -> Option<(f64, f64)> {
        let recent = &self.history[self.history.len().saturating_sub(5)..];
        if recent.len() < 2 {
            return None;
        }
        let xs: Vec<_> = recent.iter().map(|(t, c)| (*t, c.at.0)).collect();
        let ys: Vec<_> = recent.iter().map(|(t, c)| (*t, c.at.1)).collect();
        Some((slope(&xs), slope(&ys)))
    }
}

/// Link cells from scan to scan. `frames` are (seconds, cells), oldest first.
pub fn link(frames: &[(f64, Vec<Cell>)]) -> Vec<Track> {
    let mut tracks: Vec<Track> = Vec::new();
    let mut previous = f64::MIN;
    for (time, cells) in frames {
        // Candidate (distance from where the track was heading, track, cell) pairs.
        let mut pairs = Vec::new();
        for (t, track) in tracks.iter().enumerate() {
            let (then, last) = track.history[track.history.len() - 1];
            if then != previous {
                continue;
            }
            let dt = time - then;
            let (vx, vy) = track.velocity().unwrap_or((0.0, 0.0));
            let guess = (last.at.0 + vx * dt, last.at.1 + vy * dt);
            // Storms rarely move faster than 35 m/s.
            let reach = 3.0 + 0.035 * dt;
            for (c, cell) in cells.iter().enumerate() {
                let miss = (cell.at.0 - guess.0).hypot(cell.at.1 - guess.1);
                if miss <= reach {
                    pairs.push((miss, t, c));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut used_track, mut used_cell) = (vec![false; tracks.len()], vec![false; cells.len()]);
        for (_, t, c) in pairs {
            if !used_track[t] && !used_cell[c] {
                (used_track[t], used_cell[c]) = (true, true);
                tracks[t].history.push((*time, cells[c]));
            }
        }
        for (c, cell) in cells.iter().enumerate() {
            if !used_cell[c] {
                tracks.push(Track { history: vec![(*time, *cell)] });
            }
        }
        previous = *time;
    }
    tracks.retain(|t| t.history.last().is_some_and(|h| h.0 == previous));
    tracks
}

/// (east, north) km from the radar -> (lat, lon).
pub fn position(radar: (f64, f64), at: (f64, f64)) -> (f64, f64) {
    geo::destination(radar, at.0.atan2(at.1).to_degrees(), at.0.hypot(at.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_follows_two_cells() {
        let side = 101;
        let frame = |shift: usize| {
            let mut grid = vec![0.0f32; side * side];
            for (cx, cy) in [(20 + shift, 30), (70 + shift, 60)] {
                for y in cy - 3..=cy + 3 {
                    for x in cx - 3..=cx + 3 {
                        grid[y * side + x] = 50.0;
                    }
                }
            }
            find(&mut grid, side)
        };
        assert_eq!(frame(0).len(), 2);
        let tracks = link(&[(-600.0, frame(0)), (-300.0, frame(6)), (0.0, frame(12))]);
        assert_eq!(tracks.len(), 2);
        for t in &tracks {
            assert_eq!(t.history.len(), 3);
            let (vx, vy) = t.velocity().unwrap();
            // 6 km every 300 s is 20 m/s east.
            assert!((vx - 0.02).abs() < 1e-9 && vy.abs() < 1e-9);
        }
    }
}
