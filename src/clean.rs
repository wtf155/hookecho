//! Removing radar noise: thin spikes from the radar, lone specks, and (Strong) echo that
//! is not weather, such as birds, bugs and ground clutter.
//!
//! Weather has a correlation coefficient (CC) near 1; birds, bugs and clutter are much
//! lower. But a tornado's debris is also low CC, inside strong echo, so low CC is only
//! removed where the echo is weak. The CC product itself is never filtered.

use crate::radar::{self, Kind, Sweep};
use nexrad_model::data::{MomentValue, Scan};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    Off,
    Light,
    Strong,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Off, Level::Light, Level::Strong];

    pub fn label(self) -> &'static str {
        match self {
            Level::Off => "Off (raw data)",
            Level::Light => "Light: spikes and specks",
            Level::Strong => "Strong: also birds, bugs, clutter",
        }
    }

    fn file() -> std::path::PathBuf {
        dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("hookecho/cleanup.txt")
    }

    pub fn load() -> Level {
        let text = std::fs::read_to_string(Self::file()).unwrap_or_default();
        Level::ALL.into_iter().find(|l| text.trim() == format!("{l:?}")).unwrap_or(Level::Light)
    }

    pub fn save(self) {
        let path = Self::file();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, format!("{self:?}"));
    }
}

static LEVEL: AtomicU8 = AtomicU8::new(1);

pub fn level() -> Level {
    Level::ALL[LEVEL.load(Ordering::Relaxed) as usize % 3]
}

pub fn set_level(level: Level) {
    LEVEL.store(level as u8, Ordering::Relaxed);
}

/// Weaker than this (dBZ) is dropped by Light.
const FLOOR_DBZ: f32 = 5.0;
/// Strong drops weak echo (birds, bugs) with CC below this. Wet snow and the melting
/// layer can be as low as about 0.85, so the line is lower than that.
const LOW_CC: f32 = 0.80;
/// "Weak" for that purpose: birds and bugs rarely reach it.
const BUGS_DBZ: f32 = 25.0;
/// Very low CC (clutter) is dropped up to here; stronger echo is kept as possible tornado debris.
const CLUTTER_CC: f32 = 0.65;
const DEBRIS_DBZ: f32 = 35.0;

fn has(v: Option<&MomentValue>) -> bool {
    matches!(v, Some(MomentValue::Value(_)))
}

/// Gates that are noise in a polar grid of values (radials in order around the circle).
fn speckle_and_spikes(grid: &[Vec<MomentValue>]) -> Vec<Vec<bool>> {
    let n = grid.len();
    let at = |r: isize, g: isize| -> bool {
        if g < 0 || n == 0 {
            return false;
        }
        has(grid[r.rem_euclid(n as isize) as usize].get(g as usize))
    };
    grid.iter()
        .enumerate()
        .map(|(r, row)| {
            let r = r as isize;
            (0..row.len() as isize)
                .map(|g| {
                    if !at(r, g) {
                        return false;
                    }
                    // A lone speck: fewer than 3 of its 8 neighbours have echo.
                    let mut around = 0;
                    for dr in -1..=1 {
                        for dg in -1..=1 {
                            if (dr, dg) != (0, 0) && at(r + dr, g + dg) {
                                around += 1;
                            }
                        }
                    }
                    if around < 3 {
                        return true;
                    }
                    // A spike or streak: echo only one or two radials wide here.
                    // Real echo is wider than that.
                    let run = |step: isize| (1..=3).take_while(|k| (-1..=1).any(|dg| at(r + step * k, g + dg))).count();
                    1 + run(-1) + run(1) <= 2
                })
                .collect()
        })
        .collect()
}

/// The same elevation in another product.
fn matching<'a>(list: &'a [Sweep], elevation: f32) -> Option<&'a Sweep> {
    list.iter().filter(|s| (s.elevation - elevation).abs() < 0.3).min_by(|a, b| (a.elevation - elevation).abs().total_cmp(&(b.elevation - elevation).abs()))
}

/// Clean radar tilts of one product, at the current level.
pub fn apply(scan: &Scan, tilts: Vec<Sweep>, kind: Kind) -> Vec<Sweep> {
    if level() == Level::Off || kind == Kind::Correlation {
        return tilts;
    }
    let (reflectivity, cc) = references(scan, kind);
    tilts.iter().map(|t| clean_tilt(t, kind, &reflectivity, &cc)).collect()
}

/// Clean just one tilt (the one on screen), which is much quicker than all of them.
pub fn one(scan: &Scan, tilt: &Sweep, kind: Kind) -> Option<Sweep> {
    if level() == Level::Off || kind == Kind::Correlation || tilt.is_ground_based() {
        return None;
    }
    let (reflectivity, cc) = references(scan, kind);
    Some(clean_tilt(tilt, kind, &reflectivity, &cc))
}

fn references(scan: &Scan, kind: Kind) -> (Vec<Sweep>, Vec<Sweep>) {
    let reflectivity = if kind == Kind::Reflectivity { Vec::new() } else { radar::sweeps(scan, Kind::Reflectivity) };
    let cc = if level() == Level::Strong { radar::sweeps(scan, Kind::Correlation) } else { Vec::new() };
    (reflectivity, cc)
}

fn clean_tilt(tilt: &Sweep, kind: Kind, reflectivity: &[Sweep], cc: &[Sweep]) -> Sweep {
    if tilt.is_ground_based() {
        return tilt.with_values(tilt.values());
    }
    let mut grid = tilt.values();
    let z_tilt = if kind == Kind::Reflectivity { Some(tilt) } else { matching(reflectivity, tilt.elevation) };
    let cc_tilt = matching(cc, tilt.elevation);
    // Echo too weak or not weather.
    for (r, row) in grid.iter_mut().enumerate() {
        for (g, value) in row.iter_mut().enumerate() {
            let MomentValue::Value(own) = *value else { continue };
            let (azimuth, range) = tilt.place(r, g);
            let z = if kind == Kind::Reflectivity {
                Some(own)
            } else {
                z_tilt.and_then(|s| s.get(azimuth, range)).and_then(|v| match v {
                    MomentValue::Value(v) => Some(v),
                    _ => None,
                })
            };
            let weak = z.is_some_and(|z| z < FLOOR_DBZ);
            let not_weather = cc_tilt.and_then(|s| s.get(azimuth, range)).is_some_and(|c| match c {
                MomentValue::Value(c) => {
                    let z = z.unwrap_or(0.0);
                    (c < LOW_CC && z < BUGS_DBZ) || (c < CLUTTER_CC && z < DEBRIS_DBZ)
                }
                _ => false,
            });
            if weak || not_weather {
                *value = MomentValue::BelowThreshold;
            }
        }
    }
    // Then lone specks and streaks, including those left over by the step above.
    // Twice: removing some can leave others alone.
    for _ in 0..2 {
        let noise = speckle_and_spikes(&grid);
        for (row, marks) in grid.iter_mut().zip(noise) {
            for (value, noisy) in row.iter_mut().zip(marks) {
                if noisy {
                    *value = MomentValue::BelowThreshold;
                }
            }
        }
    }
    tilt.with_values(grid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use MomentValue::{BelowThreshold as E, Value as V};
    #[allow(unused_imports)]
    use super::Level;

    #[test]
    fn spikes_and_specks_go_but_storms_stay() {
        // 60 radials of 40 gates: a solid storm, a one-radial spike, a lone speck.
        let mut grid = vec![vec![E; 40]; 60];
        for row in grid.iter_mut().take(20).skip(10) {
            for v in row.iter_mut().take(25).skip(15) {
                *v = V(40.0);
            }
        }
        for v in grid[40].iter_mut().take(30).skip(2) {
            *v = V(20.0);
        }
        // A streak two radials wide.
        for r in [30, 31] {
            for v in grid[r].iter_mut().take(30).skip(5) {
                *v = V(20.0);
            }
        }
        grid[50][10] = V(30.0);
        let noise = speckle_and_spikes(&grid);
        assert!(noise[40][2..30].iter().all(|&n| n), "the spike is removed");
        assert!(noise[30][5..30].iter().all(|&n| n) && noise[31][5..30].iter().all(|&n| n), "the two-wide streak is removed");
        assert!(noise[50][10], "the speck is removed");
        assert!(noise[10..20].iter().all(|row| row[15..25].iter().all(|&n| !n)), "the whole storm stays, edges and corners included");
    }

    /// Velocity must survive unfolding and the clean-up together (once this gave an empty
    /// sweep that crashed the program, and cleaning first made unfolding go wrong).
    #[test]
    fn cleaned_velocity_unfolds() {
        let Ok(path) = std::env::var("SAMPLE") else { return };
        let vol = radar::open(&path).unwrap();
        let raw = radar::sweeps(&vol.scan, Kind::Velocity).remove(0);
        for level in [Level::Light, Level::Strong] {
            set_level(level);
            // The order the program uses: unfold the full data, then clean.
            let unfolded = one(&vol.scan, &raw.unfolded(), Kind::Velocity).unwrap();
            let count = |s: &Sweep| s.values().iter().flatten().filter(|v| matches!(v, V(_))).count();
            let wild = |s: &Sweep| s.values().iter().flatten().filter(|v| matches!(v, V(x) if x.abs() > 50.0)).count();
            assert_eq!(unfolded.values().len(), raw.values().len(), "{level:?}: same radials");
            assert!(count(&unfolded) > 0, "{level:?}: values kept");
            // Cleaning must not add unfolding mistakes (speeds over 50 m/s, 112 mph).
            assert!(wild(&unfolded) <= wild(&raw.unfolded()), "{level:?}: no new wild speeds");
            // Reading every radial of the result must not fail.
            for az in 0..720 {
                let _ = unfolded.get(az as f64 * 0.5, 30.0);
            }
        }
        set_level(Level::Light);
    }

    #[test]
    fn real_scan_loses_noise_not_storms() {
        let Ok(path) = std::env::var("SAMPLE") else { return };
        let vol = radar::open(&path).unwrap();
        let count = |tilts: &[Sweep], strong: bool| -> usize {
            tilts[0].values().iter().flatten().filter(|v| matches!(v, V(z) if !strong || *z >= 45.0)).count()
        };
        let raw = radar::sweeps(&vol.scan, Kind::Reflectivity);
        set_level(Level::Strong);
        let cleaned = apply(&vol.scan, radar::sweeps(&vol.scan, Kind::Reflectivity), Kind::Reflectivity);
        set_level(Level::Light);
        let removed = 1.0 - count(&cleaned, false) as f64 / count(&raw, false) as f64;
        let storms_kept = count(&cleaned, true) as f64 / count(&raw, true) as f64;
        eprintln!("CLEAN removed {:.1}% of echo, kept {:.1}% of 45+ dBZ", removed * 100.0, storms_kept * 100.0);
        assert!(removed > 0.005, "something is removed");
        // Only meaningful when the scan has storms at all.
        if count(&raw, true) >= 500 {
            assert!(storms_kept > 0.97, "storm cores are kept");
        }
    }
}

