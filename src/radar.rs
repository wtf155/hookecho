//! NEXRAD Level II: loading, organising into tilts, colouring.

use crate::geo;
use nexrad_data::aws::archive;
use nexrad_data::volume::File;
use nexrad_model::data::{MomentData, MomentValue, Product, Scan};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Reflectivity,
    Velocity,
    StormRelative,
    SpectrumWidth,
    Zdr,
    Correlation,
    Phi,
    Composite,
    EchoTops,
    Vil,
    Shear,
    Vild,
    Posh,
    Mehs,
}

impl Kind {
    pub const ALL: [Kind; 14] = [
        Kind::Reflectivity, Kind::Velocity, Kind::StormRelative, Kind::SpectrumWidth, Kind::Zdr,
        Kind::Correlation, Kind::Phi, Kind::Composite, Kind::EchoTops, Kind::Vil, Kind::Shear,
        Kind::Vild, Kind::Posh, Kind::Mehs,
    ];

    /// Built from the whole volume (or neighbouring beams), not one raw tilt.
    pub fn is_derived(self) -> bool {
        matches!(self, Kind::Composite | Kind::EchoTops | Kind::Vil | Kind::Shear | Kind::Vild | Kind::Posh | Kind::Mehs)
    }

    pub fn short(self) -> &'static str {
        ["REF", "VEL", "SRV", "SW", "ZDR", "CC", "PHI", "COMP", "TOPS", "VIL", "SHEAR", "VILD", "POSH", "HAIL"][self as usize]
    }

    /// What the product shows, in plain words (hover text).
    pub fn long(self) -> &'static str {
        [
            "Reflectivity: how heavy the rain or hail is",
            "Velocity: wind toward (green) or away from (red) the radar",
            "Storm-relative velocity: wind with the storm's own motion removed; best for rotation",
            "Spectrum width: how mixed-up the winds are",
            "Differential reflectivity (ZDR): drop shape; big flat drops vs round hail",
            "Correlation coefficient (CC): low values in rain can mean tornado debris",
            "Differential phase (PHI)",
            "Composite: strongest echo at any height",
            "Echo tops: how tall the storms are",
            "VIL: total water and ice in the column",
            "Shear: wind change between neighbouring beams (spin)",
            "VIL density: how packed the storm is; high means hail",
            "POSH: chance of hail 1 inch or larger",
            "Hail: largest expected hail size",
        ][self as usize]
    }

    pub fn product(self) -> Product {
        match self {
            Kind::Reflectivity | Kind::Composite | Kind::EchoTops | Kind::Vil | Kind::Vild | Kind::Posh | Kind::Mehs => Product::Reflectivity,
            Kind::Velocity | Kind::StormRelative | Kind::Shear => Product::Velocity,
            Kind::Phi => Product::DifferentialPhase,
            Kind::SpectrumWidth => Product::SpectrumWidth,
            Kind::Zdr => Product::DifferentialReflectivity,
            Kind::Correlation => Product::CorrelationCoefficient,
        }
    }

    pub fn format(self, v: f32) -> String {
        match self {
            Kind::Reflectivity => format!("{v:.1} dBZ"),
            Kind::Velocity | Kind::StormRelative | Kind::SpectrumWidth => format!("{:.0} mph", v * 2.23694),
            Kind::Zdr => format!("{v:.2} dB"),
            Kind::Correlation => format!("{v:.3}"),
            Kind::Phi => format!("{v:.0} deg"),
            Kind::Composite => format!("{v:.1} dBZ"),
            Kind::EchoTops => format!("{:.0} kft", v * 3.28084),
            Kind::Vil => format!("{v:.0} kg/m2"),
            Kind::Shear => format!("{:.0} mph", v * 2.23694),
            Kind::Vild => format!("{v:.1} g/m3"),
            Kind::Posh => format!("{v:.0}% hail"),
            Kind::Mehs => format!("{:.2} in", v / 25.4),
        }
    }

    /// (lowest value, colour) steps, ascending.
    pub fn table(self) -> &'static [(f32, [u8; 3])] {
        match self {
            // g/m3; above about 3.5 large hail becomes likely
            Kind::Vild => &[
                (0.5, [90, 100, 120]), (1.5, [40, 140, 210]), (2.5, [40, 190, 70]),
                (3.5, [240, 220, 40]), (4.0, [240, 130, 20]), (4.5, [230, 30, 30]), (5.5, [240, 80, 240]),
            ],
            // percent chance of severe (1 inch or larger) hail
            Kind::Posh => &[
                (10.0, [60, 120, 200]), (30.0, [40, 190, 70]), (50.0, [240, 220, 40]),
                (70.0, [240, 130, 20]), (90.0, [230, 30, 30]),
            ],
            // millimetres: 0.5, 0.75, 1, 1.5, 2, 2.5, 3 inches
            Kind::Mehs => &[
                (12.7, [60, 140, 200]), (19.0, [40, 190, 70]), (25.4, [240, 220, 40]),
                (38.1, [240, 130, 20]), (50.8, [230, 30, 30]), (63.5, [240, 80, 240]), (76.2, [255, 255, 255]),
            ],
            Kind::Phi => &[
                (0.0, [60, 60, 120]), (30.0, [40, 130, 200]), (60.0, [40, 190, 90]),
                (90.0, [230, 220, 40]), (120.0, [240, 130, 20]), (180.0, [220, 40, 40]),
            ],
            // km above sea level
            Kind::EchoTops => &[
                (1.0, [90, 90, 110]), (3.0, [40, 130, 220]), (6.0, [40, 190, 90]),
                (9.0, [240, 220, 40]), (12.0, [240, 120, 20]), (15.0, [230, 40, 160]),
            ],
            Kind::Vil => &[
                (1.0, [90, 110, 120]), (10.0, [40, 160, 200]), (20.0, [40, 190, 60]),
                (30.0, [240, 220, 40]), (40.0, [240, 130, 20]), (55.0, [230, 30, 30]), (70.0, [240, 80, 240]),
            ],
            // gate-to-gate velocity change, m/s; positive is counterclockwise
            Kind::Shear => &[
                (-45.0, [60, 200, 255]), (-20.0, [30, 100, 160]), (-10.0, [40, 40, 50]),
                (10.0, [160, 100, 30]), (20.0, [250, 150, 20]), (30.0, [255, 40, 40]), (45.0, [255, 255, 255]),
            ],
            Kind::Reflectivity | Kind::Composite => &[
                (5.0, [60, 90, 110]), (15.0, [70, 160, 220]), (20.0, [40, 200, 60]),
                (30.0, [20, 120, 30]), (35.0, [250, 230, 40]), (45.0, [250, 140, 20]),
                (50.0, [230, 30, 30]), (60.0, [230, 60, 220]), (70.0, [255, 255, 255]),
            ],
            // m/s: green toward the radar, red away
            Kind::Velocity | Kind::StormRelative => &[
                (-64.0, [120, 255, 255]), (-35.0, [0, 255, 0]), (-20.0, [0, 170, 0]),
                (-10.0, [0, 100, 0]), (-1.0, [110, 110, 110]), (1.0, [110, 0, 0]),
                (10.0, [180, 0, 0]), (20.0, [255, 0, 0]), (35.0, [255, 180, 120]),
            ],
            Kind::SpectrumWidth => &[
                (0.0, [70, 70, 70]), (2.0, [110, 110, 150]), (4.0, [40, 160, 90]),
                (7.0, [230, 210, 40]), (10.0, [240, 110, 20]), (15.0, [230, 30, 30]),
            ],
            Kind::Zdr => &[
                (-8.0, [80, 80, 80]), (-1.0, [150, 150, 150]), (0.0, [60, 90, 200]),
                (1.0, [40, 200, 120]), (2.0, [240, 220, 40]), (3.0, [240, 110, 20]), (5.0, [220, 40, 160]),
            ],
            Kind::Correlation => &[
                (0.0, [40, 40, 90]), (0.6, [60, 90, 200]), (0.8, [40, 180, 90]),
                (0.9, [240, 220, 40]), (0.95, [230, 60, 40]), (0.99, [150, 30, 90]),
            ],
        }
    }

    pub fn color(self, value: MomentValue) -> Option<[u8; 3]> {
        match value {
            MomentValue::Value(v) => {
                // The first velocity, ZDR and CC bands are open-ended downward.
                let first = self.table()[0];
                let found = self.table().iter().rev().find(|(min, _)| v >= *min).map(|(_, c)| *c);
                let open = !matches!(self, Kind::Reflectivity | Kind::Composite | Kind::EchoTops | Kind::Vil | Kind::Vild | Kind::Posh | Kind::Mehs);
                // Weak shear is everywhere; leave it see-through.
                if self == Kind::Shear && v.abs() < 10.0 {
                    return None;
                }
                found.or(open.then_some(first.1))
            }
            MomentValue::RangeFolded => Some([125, 0, 140]),
            _ => None,
        }
    }
}

/// Storm motion used by storm-relative velocity.
#[derive(Clone, Copy, PartialEq)]
pub struct Storm {
    pub toward_deg: f64,
    pub speed_ms: f64,
}

/// The same decoding as `MomentData::values`, for a single gate.
fn gate(data: &MomentData, i: usize) -> Option<MomentValue> {
    let bytes = data.raw_bytes();
    let raw = if data.data_word_size() == 16 {
        u16::from_be_bytes([*bytes.get(i * 2)?, *bytes.get(i * 2 + 1)?])
    } else {
        *bytes.get(i)? as u16
    };
    Some(match raw {
        0 => MomentValue::BelowThreshold,
        1 => MomentValue::RangeFolded,
        _ if data.scale() == 0.0 => MomentValue::Value(raw as f32),
        _ => MomentValue::Value((raw as f32 - data.offset()) / data.scale()),
    })
}

enum Gates {
    /// Raw gates, decoded one at a time when looked up.
    Raw(Vec<MomentData>),
    /// Computed products.
    Values(Vec<Vec<MomentValue>>),
}

/// One product on one tilt, indexed by azimuth.
pub struct Sweep {
    pub elevation: f32,
    /// Highest unambiguous speed (m/s) for velocity; faster winds wrap around.
    pub nyquist: f32,
    /// Degrees between neighbouring radials.
    pub spacing: f64,
    first_km: f64,
    step_km: f64,
    /// 0.5 degree azimuth bins -> radial index.
    bins: Vec<Option<usize>>,
    /// Centre azimuth of each radial.
    centres: Vec<f64>,
    gates: Gates,
    /// Ranges are already distances along the ground (computed products).
    ground_based: bool,
}

impl Sweep {
    /// A computed product on a 720-radial polar grid of 1 km ground cells.
    pub fn computed(values: Vec<Vec<MomentValue>>) -> Sweep {
        Sweep {
            elevation: 0.0,
            nyquist: 0.0,
            spacing: 0.5,
            first_km: 0.5,
            step_km: 1.0,
            bins: (0..720).map(Some).collect(),
            centres: (0..720).map(|i| i as f64 * 0.5 + 0.25).collect(),
            gates: Gates::Values(values),
            ground_based: true,
        }
    }

    fn radial(&self, azimuth: f64) -> Option<usize> {
        self.bins[(azimuth.rem_euclid(360.0) * 2.0) as usize % 720]
    }

    fn cell(&self, radial: usize, gate_index: i64) -> Option<MomentValue> {
        let i = usize::try_from(gate_index).ok()?;
        match &self.gates {
            Gates::Raw(list) => gate(list.get(radial)?, i),
            Gates::Values(list) => list.get(radial)?.get(i).copied(),
        }
    }

    /// Every gate decoded into plain values, for filtering. Same geometry.
    pub fn values(&self) -> Vec<Vec<MomentValue>> {
        match &self.gates {
            Gates::Values(list) => list.clone(),
            Gates::Raw(list) => list.iter().map(|d| (0..d.gate_count()).filter_map(|i| gate(d, i)).collect()).collect(),
        }
    }

    /// The same sweep with new values (from `values`, changed).
    pub fn with_values(&self, values: Vec<Vec<MomentValue>>) -> Sweep {
        Sweep {
            elevation: self.elevation,
            nyquist: self.nyquist,
            spacing: self.spacing,
            first_km: self.first_km,
            step_km: self.step_km,
            bins: self.bins.clone(),
            centres: self.centres.clone(),
            gates: Gates::Values(values),
            ground_based: self.ground_based,
        }
    }

    pub fn is_ground_based(&self) -> bool {
        self.ground_based
    }

    /// Centre azimuth of a radial and slant range of a gate.
    pub fn place(&self, radial: usize, gate: usize) -> (f64, f64) {
        (self.centres[radial], self.first_km + gate as f64 * self.step_km)
    }

    /// The gate that contains the point.
    pub fn get(&self, azimuth: f64, range_km: f64) -> Option<MomentValue> {
        let i = ((range_km - self.first_km) / self.step_km).round() as i64;
        self.cell(self.radial(azimuth)?, i)
    }

    /// Bilinear interpolation between the two nearest radials and two nearest gates.
    /// Only real values are blended, so echo edges stay where the radar put them.
    pub fn smooth(&self, azimuth: f64, range_km: f64) -> Option<MomentValue> {
        let here = self.get(azimuth, range_km)?;
        let MomentValue::Value(centre) = here else { return Some(here) };
        let a = self.radial(azimuth)?;
        let offset = (azimuth - self.centres[a] + 540.0).rem_euclid(360.0) - 180.0;
        let b = self.radial(self.centres[a] + self.spacing.copysign(offset)).unwrap_or(a);
        let across = (offset.abs() / self.spacing).min(1.0);
        let along = (range_km - self.first_km) / self.step_km;
        let (i, t) = (along.floor() as i64, along - along.floor());
        let (mut sum, mut weight) = (0.0, 0.0);
        for (radial, wa) in [(a, 1.0 - across), (b, across)] {
            for (index, wr) in [(i, 1.0 - t), (i + 1, t)] {
                if let Some(MomentValue::Value(v)) = self.cell(radial, index) {
                    // A huge jump is a velocity fold or a real edge; do not average across it.
                    if (v - centre).abs() < 30.0 {
                        sum += v as f64 * wa * wr;
                        weight += wa * wr;
                    }
                }
            }
        }
        Some(MomentValue::Value(if weight > 0.0 { (sum / weight) as f32 } else { centre }))
    }

    /// A copy of this velocity tilt with folded speeds unwrapped. Works on raw radar data
    /// and on already-processed values (after the noise clean-up) alike.
    pub fn unfolded(&self) -> Sweep {
        let grid = self.values();
        let gates = grid.iter().map(Vec::len).max().unwrap_or(0);
        let mut values = vec![f32::NAN; grid.len() * gates];
        for (r, row) in grid.iter().enumerate() {
            for (g, v) in row.iter().enumerate() {
                if let MomentValue::Value(v) = v {
                    values[r * gates + g] = *v;
                }
            }
        }
        crate::dealias::unfold_grid(&mut values, grid.len(), gates, self.nyquist);
        let out = grid
            .into_iter()
            .enumerate()
            .map(|(r, row)| {
                row.into_iter()
                    .enumerate()
                    .map(|(g, v)| match v {
                        MomentValue::Value(_) => MomentValue::Value(values[r * gates + g]),
                        other => other,
                    })
                    .collect()
            })
            .collect();
        self.copy_with(out)
    }

    fn copy_with(&self, values: Vec<Vec<MomentValue>>) -> Sweep {
        Sweep {
            elevation: self.elevation,
            nyquist: self.nyquist,
            spacing: self.spacing,
            first_km: self.first_km,
            step_km: self.step_km,
            bins: self.bins.clone(),
            centres: self.centres.clone(),
            gates: Gates::Values(values),
            ground_based: self.ground_based,
        }
    }

    /// Distance along the beam for a distance along the ground.
    pub fn slant(&self, ground_km: f64, radar_alt: f64) -> f64 {
        if self.ground_based { ground_km } else { geo::slant_range(ground_km, self.elevation as f64, radar_alt) }
    }

    /// Value at a ground position, with storm motion removed for SRV.
    pub fn at(&self, kind: Kind, storm: Storm, smooth: bool, azimuth: f64, ground_km: f64, radar_alt: f64) -> Option<MomentValue> {
        let range = self.slant(ground_km, radar_alt);
        let value = if smooth { self.smooth(azimuth, range) } else { self.get(azimuth, range) }?;
        Some(match value {
            MomentValue::Value(v) if kind == Kind::StormRelative => {
                MomentValue::Value(v - geo::radial_part(storm.speed_ms, storm.toward_deg, azimuth) as f32)
            }
            other => other,
        })
    }
}

/// All tilts that carry the raw moment behind `kind`, lowest first, one per elevation angle.
pub fn sweeps(scan: &Scan, kind: Kind) -> Vec<Sweep> {
    let mut out: Vec<Sweep> = Vec::new();
    for sweep in scan.sweeps() {
        let Some(elevation) = sweep.elevation_angle_degrees() else { continue };
        // Repeated low-level scans share an angle; keep the first of each.
        if out.iter().any(|s| (s.elevation - elevation).abs() < 0.2) {
            continue;
        }
        let mut radials = Vec::new();
        let mut centres = Vec::new();
        let mut bins = vec![None; 720];
        let (mut first_km, mut step_km, mut spacing, mut nyquist) = (0.0, 0.25, 0.5, 0.0);
        for radial in sweep.radials() {
            let Some(data) = radial.moment(kind.product()) else { continue };
            first_km = data.first_gate_range_km();
            step_km = data.gate_interval_km();
            spacing = radial.azimuth_spacing_degrees() as f64;
            nyquist = radial.nyquist_velocity_mps().unwrap_or(nyquist);
            let half = radial.azimuth_spacing_degrees() / 2.0;
            let mut a = radial.azimuth_angle_degrees() - half;
            while a < radial.azimuth_angle_degrees() + half {
                bins[((a + 0.25).rem_euclid(360.0) * 2.0) as usize % 720] = Some(radials.len());
                a += 0.5;
            }
            centres.push(radial.azimuth_angle_degrees() as f64);
            radials.push(data.clone());
        }
        if !radials.is_empty() {
            let gates = Gates::Raw(radials);
            out.push(Sweep { elevation, nyquist, spacing, first_km, step_km, bins, centres, gates, ground_based: false });
        }
    }
    out.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
    out
}

/// One volume scan plus where its radar is.
pub struct Volume {
    pub name: String,
    pub scan: Scan,
    pub position: (f64, f64),
    pub altitude_km: f64,
}

impl Volume {
    pub fn new(name: String, scan: Scan) -> Result<Self, String> {
        let site = scan.site().ok_or_else(|| format!("{name}: file has no radar location (very old format)"))?;
        let position = (site.latitude(), site.longitude());
        let altitude_km = (site.site_elevation_meters() as f64 + site.feedhorn_height_meters() as f64) / 1000.0;
        Ok(Volume { name, scan, position, altitude_km })
    }
}

pub fn open(path: &str) -> Result<Volume, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let scan = File::new(bytes).scan().map_err(|e| format!("{path}: {e}"))?;
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    Volume::new(name.to_string(), scan)
}

pub struct Update {
    /// Names of the scans that should now be in the loop, oldest first.
    pub wanted: Vec<String>,
    /// Only the ones not already loaded.
    pub new: Vec<Volume>,
}

/// The newest `count` volume scans for a site, skipping those in `have`.
pub fn download_recent(site: &str, count: usize, have: &[String]) -> Result<Update, String> {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let today = chrono::Utc::now().date_naive();
        let mut ids = Vec::new();
        // Just after 00:00 UTC today's folder is nearly empty, so include yesterday.
        for date in [today.pred_opt(), Some(today)].into_iter().flatten() {
            ids.extend(archive::list_files(site, date).await.map_err(|e| e.to_string())?);
        }
        ids.sort_by_key(|id| id.date_time());
        let newest = ids.split_off(ids.len().saturating_sub(count));
        if newest.is_empty() {
            return Err(format!("no recent data for {site}"));
        }
        let wanted: Vec<String> = newest.iter().map(|id| id.name().to_string()).collect();
        let missing: Vec<_> = newest.into_iter().filter(|id| !have.iter().any(|h| h == id.name())).collect();
        let mut new = Vec::new();
        // Four at a time.
        for batch in missing.chunks(4) {
            let tasks: Vec<_> = batch
                .iter()
                .cloned()
                .map(|id| {
                    tokio::spawn(async move {
                        let file = archive::download_file(&id).await.map_err(|e| e.to_string())?;
                        let scan = file.scan().map_err(|e| e.to_string())?;
                        Volume::new(id.name().into(), scan)
                    })
                })
                .collect();
            for task in tasks {
                // One bad file should not sink the whole loop.
                match task.await {
                    Ok(Ok(volume)) => new.push(volume),
                    Ok(Err(e)) if wanted.len() == 1 => return Err(e),
                    _ => {}
                }
            }
        }
        Ok(Update { wanted, new })
    })
}

/// When a scan was taken, from a name like KDMX20220305_232324_V06.
pub fn scan_time(name: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let stamp = name.get(4..19)?;
    chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d_%H%M%S").ok().map(|t| t.and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run with: SAMPLE=path/to/file cargo test
    #[test]
    fn single_gate_decoding_matches_library() {
        let Ok(path) = std::env::var("SAMPLE") else { return };
        let vol = open(&path).unwrap();
        let mut checked = 0;
        for sweep in vol.scan.sweeps() {
            for radial in sweep.radials().iter().step_by(90) {
                for kind in Kind::ALL {
                    let Some(data) = radial.moment(kind.product()) else { continue };
                    for (i, want) in data.values().into_iter().enumerate() {
                        assert_eq!(gate(data, i), Some(want));
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 10_000);
        assert!(scan_time("KDMX20220305_232324_V06").is_some());
    }
}
