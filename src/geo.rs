//! All the geometry. OpenStax references are noted per function.
//! Sphere of radius 6371 km. Distances in km, angles in degrees at the API.

pub const EARTH_KM: f64 = 6371.0;
/// Standard-atmosphere refraction: pretend the Earth is 4/3 as big so the beam
/// can be drawn straight. This is a radar meteorology convention, NOT from OpenStax.
/// Real beams differ when the atmosphere is not "standard".
pub const BEAM_EARTH_KM: f64 = EARTH_KM * 4.0 / 3.0;

/// Height of the beam centre above sea level.
/// Law of Cosines (Precalculus 8.2) on the triangle Earth centre - radar - target;
/// the angle at the radar is 90 deg + elevation, and cos(90 + e) = -sin e.
pub fn beam_height(slant: f64, elev: f64, radar_alt: f64) -> f64 {
    let a = BEAM_EARTH_KM + radar_alt;
    (slant * slant + a * a + 2.0 * slant * a * elev.to_radians().sin()).sqrt() - BEAM_EARTH_KM
}

/// Distance along the ground under a gate: Law of Sines (Precalculus 8.1) gives the
/// angle at the Earth's centre, then arc length s = r*theta (Precalculus 5.1).
pub fn ground_range(slant: f64, elev: f64, radar_alt: f64) -> f64 {
    let top = BEAM_EARTH_KM + beam_height(slant, elev, radar_alt);
    BEAM_EARTH_KM * (slant * elev.to_radians().cos() / top).asin()
}

/// Inverse of `ground_range`, again by the Law of Sines: the triangle's angles are
/// theta (centre), 90 + e (radar) and 90 - e - theta (target).
pub fn slant_range(ground: f64, elev: f64, radar_alt: f64) -> f64 {
    let theta = ground / BEAM_EARTH_KM;
    (BEAM_EARTH_KM + radar_alt) * theta.sin() / (elev.to_radians() + theta).cos()
}

/// Great-circle distance and initial bearing (clockwise from north).
/// Haversine formula: spherical trigonometry, which OpenStax does not cover.
pub fn distance_bearing(from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
    let (p1, p2) = (from.0.to_radians(), to.0.to_radians());
    let dp = p2 - p1;
    let dl = (to.1 - from.1).to_radians();
    let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    let distance = 2.0 * EARTH_KM * h.sqrt().asin();
    let y = dl.sin() * p2.cos();
    let x = p1.cos() * p2.sin() - p1.sin() * p2.cos() * dl.cos();
    (distance, y.atan2(x).to_degrees().rem_euclid(360.0))
}

/// Point reached from `from` going `distance` km on `bearing` (same spherical geometry).
pub fn destination(from: (f64, f64), bearing: f64, distance: f64) -> (f64, f64) {
    let (p1, b, d) = (from.0.to_radians(), bearing.to_radians(), distance / EARTH_KM);
    let p2 = (p1.sin() * d.cos() + p1.cos() * d.sin() * b.cos()).asin();
    let dl = (b.sin() * d.sin() * p1.cos()).atan2(d.cos() - p1.sin() * p2.sin());
    (p2.to_degrees(), from.1 + dl.to_degrees())
}

/// (lat, lon) -> Web Mercator, both axes 0..1 (the layout of OpenStreetMap tiles).
/// y uses the integral of sec: ln|sec p + tan p| (Calculus Volume 2, 3.2).
pub fn to_mercator(p: (f64, f64)) -> (f64, f64) {
    let lat = p.0.to_radians();
    let y = (lat.tan() + 1.0 / lat.cos()).ln();
    ((p.1 + 180.0) / 360.0, 0.5 - y / std::f64::consts::TAU)
}

pub fn from_mercator(m: (f64, f64)) -> (f64, f64) {
    let y = (0.5 - m.1) * std::f64::consts::TAU;
    (y.sinh().atan().to_degrees(), m.0 * 360.0 - 180.0)
}

/// Part of a motion that lies along the beam: a dot product (Precalculus 8.8).
/// A Doppler radar only measures this radial part. Positive is away from the radar.
pub fn radial_part(speed: f64, toward_deg: f64, azimuth_deg: f64) -> f64 {
    speed * (toward_deg - azimuth_deg).to_radians().cos()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexrad_model::geo::RadarCoordinateSystem;
    use nexrad_model::meta::Site;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() < tol, "{a} != {b}");
    }

    /// Cross-check against the independent implementation in nexrad-model.
    #[test]
    fn beam_geometry_matches_library() {
        let site = Site::builder(*b"KTLX", 35.3331, -97.2778).site_elevation_meters(370).build().unwrap();
        let lib = RadarCoordinateSystem::new(&site);
        for e in [0.5, 2.4, 19.5] {
            for r in [1.0, 50.0, 230.0] {
                close(beam_height(r, e, 0.37), lib.beam_height_meters(r, e) / 1000.0, 0.02);
                close(ground_range(r, e, 0.37), lib.ground_range_km(r, e), 0.05);
                close(slant_range(ground_range(r, e, 0.37), e, 0.37), r, 1e-6);
            }
        }
    }

    #[test]
    fn map_math_round_trips() {
        let a = (35.0, -97.0);
        let b = destination(a, 63.0, 180.0);
        let (d, az) = distance_bearing(a, b);
        close(d, 180.0, 1e-6);
        close(az, 63.0, 1e-6);
        let back = from_mercator(to_mercator(a));
        close(back.0, a.0, 1e-9);
        close(back.1, a.1, 1e-9);
        // One degree of latitude is R * pi / 180.
        close(distance_bearing((0.0, 0.0), (1.0, 0.0)).0, 111.195, 0.001);
        close(radial_part(20.0, 90.0, 270.0), -20.0, 1e-9);
    }
}
