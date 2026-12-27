//! Products computed from a whole volume scan.

use crate::geo;
use crate::radar::{self, Kind, Sweep, Volume};
use nexrad_model::data::MomentValue;

/// Echo top threshold in dBZ.
const TOP_DBZ: f32 = 18.0;

/// Velocity difference with folding removed: the smallest difference that is
/// consistent with both readings when speeds wrap every 2 x Nyquist.
pub fn unfold(difference: f32, nyquist: f32) -> f32 {
    if nyquist <= 0.0 {
        return difference;
    }
    difference - 2.0 * nyquist * (difference / (2.0 * nyquist)).round()
}

/// Change in velocity going clockwise from one radial to the next (m/s).
pub fn gate_to_gate(sweep: &Sweep, azimuth: f64, range: f64) -> Option<f32> {
    let half = sweep.spacing / 2.0;
    match (sweep.get(azimuth - half, range)?, sweep.get(azimuth + half, range)?) {
        (MomentValue::Value(a), MomentValue::Value(b)) => Some(unfold(b - a, sweep.nyquist)),
        _ => None,
    }
}

/// Vertically integrated liquid (Greene and Clark 1972) from (height m, dBZ) pairs,
/// lowest first. Each layer uses the average Z of its ends, as in the trapezoidal
/// rule. Z is linear (10^(dBZ/10)), capped at 56 dBZ to limit hail contamination.
pub fn vil(profile: &[(f64, f32)]) -> f64 {
    let z = |dbz: f32| 10f64.powf(dbz.min(56.0) as f64 / 10.0);
    profile.windows(2).map(|w| 3.44e-6 * ((z(w[0].1) + z(w[1].1)) / 2.0).powf(4.0 / 7.0) * (w[1].0 - w[0].0)).sum()
}

/// Hail heights above sea level (km): melting level and the -20 C level.
/// Typical warm-season values; real ones come from a nearby sounding.
pub const FREEZING_KM: f64 = 4.0;
pub const MINUS20_KM: f64 = 7.0;

/// Severe hail index (Witt et al. 1998) from (height m, dBZ) pairs, lowest first.
/// Hail kinetic energy flux E = 5e-6 * 10^(0.084 dBZ) * W(dBZ), where W rises from 0 at
/// 40 dBZ to 1 at 50 dBZ; it is weighted by height, 0 at the melting level to 1 at -20 C,
/// and summed up the column: SHI = 0.1 * integral of weight * E dH.
pub fn shi(profile: &[(f64, f32)], freezing_m: f64, minus20_m: f64) -> f64 {
    let flux = |dbz: f32| {
        let w = ((dbz as f64 - 40.0) / 10.0).clamp(0.0, 1.0);
        5e-6 * 10f64.powf(0.084 * dbz.min(75.0) as f64) * w
    };
    let weight = |h: f64| ((h - freezing_m) / (minus20_m - freezing_m)).clamp(0.0, 1.0);
    let f = |&(h, dbz): &(f64, f32)| if dbz.is_finite() { weight(h) * flux(dbz) } else { 0.0 };
    0.1 * profile.windows(2).map(|w| (f(&w[0]) + f(&w[1])) / 2.0 * (w[1].0 - w[0].0)).sum::<f64>()
}

/// Probability of severe hail (%): 29 ln(SHI / WT) + 50, with the warning threshold
/// WT = 57.5 H0 - 121 (H0 = melting level above the radar, km; WT at least 20).
pub fn posh(shi: f64, freezing_above_radar_km: f64) -> f64 {
    if shi <= 0.0 {
        return 0.0;
    }
    let wt = (57.5 * freezing_above_radar_km - 121.0).max(20.0);
    let p = (29.0 * (shi / wt).ln() + 50.0).clamp(0.0, 100.0);
    (p / 10.0).round() * 10.0
}

/// Maximum expected hail size (mm) = 2.54 * SHI^0.5.
pub fn mehs(shi: f64) -> f64 {
    2.54 * shi.max(0.0).sqrt()
}

pub fn build(vol: &Volume, kind: Kind) -> Vec<Sweep> {
    // Tilts on screen are cleaned one at a time by the window (faster); computed products
    // are made from all tilts, so those are cleaned here.
    if !kind.is_derived() {
        return radar::sweeps(&vol.scan, kind);
    }
    let tilts = crate::clean::apply(&vol.scan, radar::sweeps(&vol.scan, kind), kind);
    if tilts.is_empty() {
        return Vec::new();
    }
    let mut values = vec![vec![MomentValue::BelowThreshold; 300]; 720];
    for (a, row) in values.iter_mut().enumerate() {
        let azimuth = a as f64 * 0.5 + 0.25;
        for (i, cell) in row.iter_mut().enumerate() {
            let ground = i as f64 + 0.5;
            let sample = |s: &Sweep| {
                let slant = s.slant(ground, vol.altitude_km);
                match s.get(azimuth, slant) {
                    Some(MomentValue::Value(v)) => Some((geo::beam_height(slant, s.elevation as f64, vol.altitude_km), v)),
                    _ => None,
                }
            };
            let result = match kind {
                Kind::Shear => gate_to_gate(&tilts[0], azimuth, tilts[0].slant(ground, vol.altitude_km)),
                Kind::Composite => tilts.iter().filter_map(sample).map(|p| p.1).reduce(f32::max),
                Kind::EchoTops => {
                    tilts.iter().filter_map(sample).filter(|p| p.1 >= TOP_DBZ).map(|p| p.0 as f32).reduce(f32::max)
                }
                _ => {
                    // Every beam counts: one with no echo is empty air (Z = 0), so a
                    // layer is never bridged across it.
                    let profile: Vec<_> = tilts
                        .iter()
                        .filter_map(|s| {
                            let slant = s.slant(ground, vol.altitude_km);
                            let dbz = match s.get(azimuth, slant)? {
                                MomentValue::Value(v) => v,
                                _ => f32::NEG_INFINITY,
                            };
                            Some((geo::beam_height(slant, s.elevation as f64, vol.altitude_km) * 1000.0, dbz))
                        })
                        .collect();
                    match kind {
                        Kind::Vil => Some(vil(&profile) as f32).filter(|v| *v >= 0.5),
                        // VIL density (Amburn and Wolf 1997): VIL / echo top height, in g/m3.
                        Kind::Vild => {
                            let top = profile.iter().filter(|p| p.1 >= TOP_DBZ).map(|p| p.0).reduce(f64::max);
                            let depth = top.map_or(0.0, |t| t - vol.altitude_km * 1000.0);
                            let v = vil(&profile);
                            (v >= 5.0 && depth > 500.0).then(|| (v / depth * 1000.0) as f32)
                        }
                        _ => {
                            let s = shi(&profile, FREEZING_KM * 1000.0, MINUS20_KM * 1000.0);
                            let value = if kind == Kind::Posh {
                                posh(s, FREEZING_KM - vol.altitude_km)
                            } else {
                                mehs(s)
                            };
                            Some(value as f32).filter(|v| *v >= 10.0)
                        }
                    }
                }
            };
            if let Some(v) = result {
                *cell = MomentValue::Value(v);
            }
        }
    }
    vec![Sweep::computed(values)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfolding_and_vil() {
        // +25 and -25 m/s with a 27 m/s Nyquist are really only 4 m/s apart.
        assert!((unfold(-50.0, 27.0) - 4.0).abs() < 1e-5);
        assert!((unfold(30.0, 0.0) - 30.0).abs() < 1e-5);
        // A uniform 40 dBZ layer 5 km deep: 3.44e-6 * (1e4)^(4/7) * 5000.
        let want = 3.44e-6 * 1e4f64.powf(4.0 / 7.0) * 5000.0;
        assert!((vil(&[(0.0, 40.0), (5000.0, 40.0)]) - want).abs() < 1e-9);
        // Two echoes with a clear beam between them hold less than a solid column.
        let gap = [(0.0, 40.0), (2500.0, f32::NEG_INFINITY), (5000.0, 40.0)];
        let solid = [(0.0, 40.0), (2500.0, 40.0), (5000.0, 40.0)];
        assert!(vil(&gap) < 0.75 * vil(&solid));
        assert_eq!(vil(&[(0.0, f32::NEG_INFINITY), (900.0, f32::NEG_INFINITY)]), 0.0);
    }

    #[test]
    fn hail_numbers() {
        // Nothing above the melting level, or nothing over 40 dBZ: no hail energy.
        assert_eq!(shi(&[(0.0, 60.0), (3000.0, 60.0)], 4000.0, 7000.0), 0.0);
        assert_eq!(shi(&[(5000.0, 39.0), (9000.0, 39.0)], 4000.0, 7000.0), 0.0);
        // 60 dBZ all the way from -20 C (weight 1) up 3 km: 0.1 * 5e-6 * 10^5.04 * 3000.
        let want = 0.1 * 5e-6 * 10f64.powf(0.084 * 60.0) * 3000.0;
        assert!((shi(&[(7000.0, 60.0), (10000.0, 60.0)], 4000.0, 7000.0) - want).abs() < 1e-6);
        // SHI equal to the threshold gives 50%; MEHS of SHI 100 is 25.4 mm (1 inch).
        assert_eq!(posh(57.5 * 4.0 - 121.0, 4.0), 50.0);
        assert_eq!(posh(0.0, 4.0), 0.0);
        assert!((mehs(100.0) - 25.4).abs() < 1e-9);
    }
}
