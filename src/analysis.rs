//! Rotation detection, storm motion from a loop, and a straight-line path estimate.
//! These are simple aids, not a tornado warning system.

use crate::geo;
use crate::products::unfold;
use crate::radar::{self, Kind, Sweep, Volume};
use nexrad_model::data::MomentValue;

/// Minimum velocity change on the lowest tilt, and on the next one up (m/s).
const LOW_DELTA: f32 = 30.0;
const UPPER_DELTA: f32 = 22.0;
/// The widest arc the change is measured across (km).
const ACROSS_KM: f64 = 2.5;

#[derive(Clone)]
pub struct Rotation {
    pub position: (f64, f64),
    pub delta_ms: f32,
    /// Low correlation inside strong echo next to the rotation can mean lofted debris.
    pub debris: bool,
    pub beam_height_km: f64,
}

fn value(s: &Sweep, azimuth: f64, range: f64) -> Option<f32> {
    match s.get(azimuth, range) {
        Some(MomentValue::Value(v)) => Some(v),
        _ => None,
    }
}

/// Median of the 3 x 3 gates around a point, to knock out single noisy gates.
fn median(sweep: &Sweep, azimuth: f64, range: f64) -> Option<f32> {
    let centre = value(sweep, azimuth, range)?;
    let mut near = [0.0f32; 9];
    let mut n = 0;
    for a in [-1.0, 0.0, 1.0] {
        for r in [-0.25, 0.0, 0.25] {
            if let Some(v) = value(sweep, azimuth + a * sweep.spacing, range + r) {
                near[n] = centre + unfold(v - centre, sweep.nyquist);
                n += 1;
            }
        }
    }
    let near = &mut near[..n];
    near.sort_by(f32::total_cmp);
    // Isolated gates at the ragged edge of the data are not trustworthy.
    (n >= 6).then(|| near[n / 2])
}

/// Largest clockwise increase in velocity across a short arc centred here (m/s).
/// Neighbouring radials are unfolded one step at a time, so the total can exceed
/// the Nyquist velocity.
fn couplet(sweep: &Sweep, azimuth: f64, range: f64) -> Option<f32> {
    let arc = range * sweep.spacing.to_radians();
    let steps = ((ACROSS_KM / arc) as i32).clamp(1, 12);
    let start = azimuth - sweep.spacing * steps as f64 / 2.0;
    let mut previous = median(sweep, start, range)?;
    let (mut total, mut lowest, mut best, mut travelled) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for i in 1..=steps {
        let next = median(sweep, start + sweep.spacing * i as f64, range)?;
        let step = unfold(next - previous, sweep.nyquist);
        travelled += step.abs();
        total += step;
        previous = next;
        lowest = lowest.min(total);
        best = best.max(total - lowest);
    }
    // Real rotation rises fairly steadily; noise jumps up and down.
    Some(if travelled > 1.8 * best { 0.0 } else { best })
}

/// Counterclockwise couplets inside rain, seen on the two lowest velocity tilts.
pub fn rotations(vol: &Volume) -> Vec<Rotation> {
    let velocity = radar::sweeps(&vol.scan, Kind::Velocity);
    let reflectivity = radar::sweeps(&vol.scan, Kind::Reflectivity);
    let cc = radar::sweeps(&vol.scan, Kind::Correlation);
    let (Some(low), Some(upper), Some(rain)) = (velocity.first(), velocity.get(1), reflectivity.first()) else {
        return Vec::new();
    };
    let offset = |p: (f64, f64), east: f64, north: f64| {
        let (x, y) = (p.0 + east, p.1 + north);
        ((x.atan2(y).to_degrees()).rem_euclid(360.0), x.hypot(y))
    };
    let mut hits: Vec<((f64, f64), f32)> = Vec::new();
    for a in 0..(360.0 / low.spacing) as usize {
        let azimuth = a as f64 * low.spacing;
        let mut range = 5.0;
        while range < 150.0 {
            // The cheap rain test first: the velocity search is the slow part.
            if value(rain, azimuth, range).is_some_and(|z| z >= 30.0) {
                if let Some(delta) = couplet(low, azimuth, range).filter(|d| *d >= LOW_DELTA) {
                    let r = azimuth.to_radians();
                    hits.push(((range * r.sin(), range * r.cos()), delta));
                }
            }
            range += 0.25;
        }
    }
    // Strongest first; gather neighbours within 3 km into one rotation.
    hits.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut used = vec![false; hits.len()];
    let mut out = Vec::new();
    for i in 0..hits.len() {
        if used[i] {
            continue;
        }
        let (centre, delta) = hits[i];
        let mut size = 0;
        for j in i..hits.len() {
            if !used[j] && (hits[j].0.0 - centre.0).hypot(hits[j].0.1 - centre.1) < 3.0 {
                used[j] = true;
                size += 1;
            }
        }
        // One or two odd gates are usually noise.
        if size < 3 {
            continue;
        }
        let stacked = (-12..=12).any(|x| {
            (-12..=12).any(|y| {
                let (az, range) = offset(centre, x as f64 * 0.25, y as f64 * 0.25);
                couplet(upper, az, range).is_some_and(|d| d >= UPPER_DELTA)
            })
        });
        if !stacked {
            continue;
        }
        let debris_gates = cc.first().map_or(0, |cc| {
            (-6..=6)
                .flat_map(|x| (-6..=6).map(move |y| (x, y)))
                .filter(|(x, y)| {
                    let (az, range) = offset(centre, *x as f64 * 0.25, *y as f64 * 0.25);
                    value(cc, az, range).is_some_and(|c| c < 0.8) && value(rain, az, range).is_some_and(|z| z >= 35.0)
                })
                .count()
        });
        let (azimuth, range) = offset(centre, 0.0, 0.0);
        let e = low.elevation as f64;
        out.push(Rotation {
            position: geo::destination(vol.position, azimuth, geo::ground_range(range, e, vol.altitude_km)),
            delta_ms: delta,
            debris: debris_gates >= 6,
            beam_height_km: geo::beam_height(range, e, vol.altitude_km) - vol.altitude_km,
        });
    }
    out.truncate(8);
    out
}

/// One level of a rotating column: (height above the radar km, east km, north km, change m/s).
pub type Level = (f64, f64, f64, f32);

/// Follow a detected rotation up through the velocity tilts, as far as it continues.
pub fn column(vol: &Volume, start: (f64, f64)) -> Vec<Level> {
    let mut out: Vec<Level> = Vec::new();
    let mut around = start;
    for sweep in radar::sweeps(&vol.scan, Kind::Velocity) {
        let e = sweep.elevation as f64;
        let (ground, azimuth) = geo::distance_bearing(vol.position, around);
        let (x, y) = (ground * azimuth.to_radians().sin(), ground * azimuth.to_radians().cos());
        // The strongest couplet within 2 km of the level below.
        let mut best: Option<(f32, f64, f64)> = None;
        for i in -8..=8 {
            for j in -8..=8 {
                let (px, py) = (x + i as f64 * 0.25, y + j as f64 * 0.25);
                let range = sweep.slant(px.hypot(py), vol.altitude_km);
                let delta = couplet(&sweep, px.atan2(py).to_degrees().rem_euclid(360.0), range);
                if let Some(d) = delta.filter(|d| *d >= UPPER_DELTA && best.is_none_or(|b| *d > b.0)) {
                    best = Some((d, px, py));
                }
            }
        }
        let Some((delta, px, py)) = best else { break };
        around = geo::destination(vol.position, px.atan2(py).to_degrees(), px.hypot(py));
        let height = geo::beam_height(sweep.slant(px.hypot(py), vol.altitude_km), e, vol.altitude_km) - vol.altitude_km;
        out.push((height, px, py, delta));
        if height > 9.0 {
            break;
        }
    }
    out
}

/// Least squares slope of y against x (mathsisfun.com/data/least-squares-regression.html).
pub fn slope(points: &[(f64, f64)]) -> f64 {
    let n = points.len() as f64;
    let (sx, sy): (f64, f64) = points.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let sxy: f64 = points.iter().map(|p| p.0 * p.1).sum();
    let sxx: f64 = points.iter().map(|p| p.0 * p.0).sum();
    (n * sxy - sx * sy) / (n * sxx - sx * sx)
}

const HALF: i64 = 40;
const SIDE: usize = (2 * HALF + 1) as usize;

/// Lowest-tilt reflectivity on a 1 km east/north grid around `centre`.
fn patch(vol: &Volume, sweep: &Sweep, centre: (f64, f64), half: i64) -> Vec<f32> {
    let side = 2 * half + 1;
    (0..side * side)
        .map(|i| {
            let (east, north) = ((i % side - half) as f64, (i / side - half) as f64);
            let point = geo::destination(centre, east.atan2(north).to_degrees(), east.hypot(north));
            let (ground, azimuth) = geo::distance_bearing(vol.position, point);
            value(sweep, azimuth, sweep.slant(ground, vol.altitude_km)).map_or(0.0, |v| v.max(0.0))
        })
        .collect()
}

/// Pearson correlation between `before` and `after` read at a shift of (dx, dy) km.
fn correlation(before: &[f32], after: &[f32], margin: i64, dx: i64, dy: i64) -> f64 {
    let wide = 2 * (HALF + margin) + 1;
    let n = (SIDE * SIDE) as f64;
    let (mut sa, mut sb, mut saa, mut sbb, mut sab) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (i, &a) in before.iter().enumerate() {
        let (x, y) = ((i % SIDE) as i64, (i / SIDE) as i64);
        let b = after[((y + margin + dy) * wide + x + margin + dx) as usize];
        let (a, b) = (a as f64, b as f64);
        sa += a;
        sb += b;
        saa += a * a;
        sbb += b * b;
        sab += a * b;
    }
    let spread = ((saa - sa * sa / n) * (sbb - sb * sb / n)).sqrt();
    if spread > 0.0 { (sab - sa * sb / n) / spread } else { 0.0 }
}

/// How far (east, north km) the pattern moved between two grids, if it can be matched.
pub fn best_shift(before: &[f32], after: &[f32], margin: i64) -> Option<(i64, i64)> {
    if before.iter().filter(|v| **v >= 30.0).count() < 40 {
        return None;
    }
    let shifts = (-margin..=margin).flat_map(|x| (-margin..=margin).map(move |y| (x, y)));
    let (score, shift) = shifts
        .map(|(x, y)| (correlation(before, after, margin, x, y), (x, y)))
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    // A weak match, or one at the edge of the search, is not trustworthy.
    (score > 0.4 && shift.0.abs() < margin && shift.1.abs() < margin).then_some(shift)
}

#[derive(Clone, Copy)]
pub struct Motion {
    pub toward_deg: f64,
    pub speed_ms: f64,
    /// How much the individual measurements disagree (m/s).
    pub spread_ms: f64,
    pub pairs: usize,
}

/// Motion of the echo pattern around `centre`, using up to the last six scans.
pub fn motion<V: std::borrow::Borrow<Volume>>(volumes: &[V], upto: usize, centre: (f64, f64)) -> Option<Motion> {
    let frames: Vec<&Volume> =
        volumes[upto.saturating_sub(5)..=upto.min(volumes.len().checked_sub(1)?)].iter().map(|v| v.borrow()).collect();
    let low: Vec<_> = frames.iter().map(|v| radar::sweeps(&v.scan, Kind::Reflectivity).into_iter().next()).collect();
    let (mut t, mut east, mut north) = (0.0, 0.0, 0.0);
    let (mut xs, mut ys, mut speeds) = (vec![(0.0, 0.0)], vec![(0.0, 0.0)], Vec::new());
    // Walk backwards from the newest scan, following the storm to where it was.
    let mut here = centre;
    for i in (1..frames.len()).rev() {
        let dt = (radar::scan_time(&frames[i].name)? - radar::scan_time(&frames[i - 1].name)?).num_seconds() as f64;
        if !(60.0..=900.0).contains(&dt) || frames[i].name.get(..4) != frames[i - 1].name.get(..4) {
            break;
        }
        // Search as far as 40 m/s could carry a storm.
        let margin = (0.04 * dt).ceil() as i64 + 1;
        let now = patch(frames[i], low[i].as_ref()?, here, HALF);
        let earlier = patch(frames[i - 1], low[i - 1].as_ref()?, here, HALF + margin);
        // Where today's pattern sits in the earlier grid is how far it has come, negated.
        let Some((dx, dy)) = best_shift(&now, &earlier, margin) else { break };
        let (mx, my) = (-dx as f64, -dy as f64);
        t -= dt;
        east -= mx;
        north -= my;
        xs.push((t, east));
        ys.push((t, north));
        speeds.push((mx * 1000.0 / dt, my * 1000.0 / dt));
        here = geo::destination(here, (-mx).atan2(-my).to_degrees(), mx.hypot(my));
    }
    if speeds.is_empty() {
        return None;
    }
    let (vx, vy) = (slope(&xs) * 1000.0, slope(&ys) * 1000.0);
    let spread = (speeds.iter().map(|s| (s.0 - vx).powi(2) + (s.1 - vy).powi(2)).sum::<f64>() / speeds.len() as f64).sqrt();
    Some(Motion {
        toward_deg: vx.atan2(vy).to_degrees().rem_euclid(360.0),
        speed_ms: vx.hypot(vy),
        spread_ms: spread,
        pairs: speeds.len(),
    })
}

/// Half-width of the uncertainty cone after `seconds` (km). Never narrower than
/// 3 km plus a fifth of the distance travelled: storms turn, grow and die.
pub fn cone_km(m: Motion, seconds: f64) -> f64 {
    3.0 + m.spread_ms.max(0.2 * m.speed_ms) * seconds / 1000.0
}

pub fn position_after(start: (f64, f64), m: Motion, seconds: f64) -> (f64, f64) {
    geo::destination(start, m.toward_deg, m.speed_ms * seconds / 1000.0)
}

/// Minutes until the storm is closest to `place`, if it lies in the next hour's cone.
pub fn minutes_to(start: (f64, f64), m: Motion, place: (f64, f64)) -> Option<f64> {
    if m.speed_ms < 2.0 {
        return None;
    }
    let (distance, bearing) = geo::distance_bearing(start, place);
    let angle = (bearing - m.toward_deg).to_radians();
    let (along, across) = (distance * angle.cos(), distance * angle.sin().abs());
    let seconds = along * 1000.0 / m.speed_ms;
    (along > 0.0 && seconds <= 3600.0 && across <= cone_km(m, seconds)).then_some(seconds / 60.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_known_shift() {
        let margin = 8;
        let blob = |x: i64, y: i64| (55 - (x * x + 2 * y * y) / 6).max(0) as f32;
        let grid = |half: i64, cx: i64, cy: i64| -> Vec<f32> {
            let side = 2 * half + 1;
            (0..side * side).map(|i| blob(i % side - half - cx, i / side - half - cy)).collect()
        };
        assert_eq!(best_shift(&grid(HALF, 0, 0), &grid(HALF + margin, 5, -3), margin), Some((5, -3)));
    }

    #[test]
    fn path_estimate() {
        assert!((slope(&[(0.0, 1.0), (1.0, 3.0), (2.0, 5.0)]) - 2.0).abs() < 1e-12);
        let m = Motion { toward_deg: 90.0, speed_ms: 20.0, spread_ms: 2.0, pairs: 3 };
        let start = (41.0, -94.0);
        // 24 km downstream at 20 m/s is 20 minutes.
        let ahead = geo::destination(start, 90.0, 24.0);
        assert!((minutes_to(start, m, ahead).unwrap() - 20.0).abs() < 0.1);
        assert!(minutes_to(start, m, geo::destination(start, 270.0, 24.0)).is_none());
        assert!(minutes_to(start, m, geo::destination(start, 0.0, 30.0)).is_none());
    }

    /// The same real scan twice, five minutes apart, with the older copy placed 3 km
    /// west and 4 km south: the pattern must come out as moving north-east.
    #[test]
    fn sample_motion() {
        let Ok(path) = std::env::var("SAMPLE") else { return };
        // Needs the rain that is known to be at this spot in this one scan.
        if !path.contains("KDMX20220305_232324") {
            return;
        }
        let mut older = radar::open(&path).unwrap();
        let newer = radar::open(&path).unwrap();
        let centre = geo::destination(newer.position, 128.0, 29.0);
        older.position = geo::destination(older.position, 216.87, 5.0);
        older.name = "KDMX20220305_232324_V06".into();
        let mut newer = newer;
        newer.name = "KDMX20220305_232824_V06".into();
        let m = motion(&[older, newer], 1, centre).expect("no motion found");
        println!("motion {:.0} deg {:.1} m/s", m.toward_deg, m.speed_ms);
        assert!((m.toward_deg - 36.9).abs() < 10.0, "direction {}", m.toward_deg);
        assert!((m.speed_ms - 16.7).abs() < 3.0, "speed {}", m.speed_ms);
    }

    /// Run with: SAMPLE=path/to/file cargo test -- --nocapture
    #[test]
    fn sample_rotations() {
        let Ok(path) = std::env::var("SAMPLE") else { return };
        let vol = radar::open(&path).unwrap();
        for r in rotations(&vol) {
            let (d, b) = geo::distance_bearing(vol.position, r.position);
            println!("rotation {:.3},{:.3}  {d:.0} km at {b:.0} deg  delta {:.0} m/s  debris {}", r.position.0, r.position.1, r.delta_ms, r.debris);
        }
    }
}
