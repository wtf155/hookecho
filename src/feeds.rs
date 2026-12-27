//! Public data feeds: NWS alerts, SPC storm reports and the SPC day 1 outlook.

use eframe::egui;
use serde_json::Value;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub type Ring = Vec<(f64, f64)>;

/// A warning or watch.
pub struct Alert {
    pub id: String,
    pub event: String,
    pub area: String,
    pub headline: String,
    pub description: String,
    pub instruction: String,
    pub until: String,
    /// Polygons from the alert itself. Empty for county-based alerts.
    pub rings: Vec<Ring>,
    pub counties: Vec<u32>,
}

impl Alert {
    pub fn is_watch(&self) -> bool {
        self.event.ends_with("Watch")
    }

    /// Lower is more urgent.
    fn rank(&self) -> usize {
        const ORDER: [&str; 5] =
            ["Tornado Warning", "Severe Thunderstorm Warning", "Flash Flood Warning", "Tornado Watch", "Severe Thunderstorm Watch"];
        ORDER.iter().position(|e| *e == self.event).unwrap_or(ORDER.len())
    }
}

pub struct Report {
    pub kind: &'static str,
    pub time: String,
    pub text: String,
    pub position: (f64, f64),
}

pub struct Outlook {
    pub label: String,
    pub color: [u8; 3],
    pub rings: Vec<Ring>,
}

fn get(url: &str) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).build().into();
    let mut response = agent.get(url).header("User-Agent", crate::tiles::USER_AGENT).call().map_err(|e| e.to_string())?;
    response.body_mut().with_config().limit(50_000_000).read_to_string().map_err(|e| e.to_string())
}

pub fn alerts() -> Result<Vec<Alert>, String> {
    parse_alerts(&get(concat!(
        "https://api.weather.gov/alerts/active?event=Tornado%20Warning,Severe%20Thunderstorm%20Warning,",
        "Flash%20Flood%20Warning,Tornado%20Watch,Severe%20Thunderstorm%20Watch"
    ))?)
}

pub fn reports() -> Result<Vec<Report>, String> {
    parse_reports(&get("https://www.spc.noaa.gov/climo/reports/today_filtered.csv")?)
}

pub fn outlook() -> Result<Vec<Outlook>, String> {
    parse_outlook(&get("https://www.spc.noaa.gov/products/outlook/day1otlk_cat.nolyr.geojson")?)
}

fn features(json: &str) -> Result<Vec<Value>, String> {
    let mut value: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    match value["features"].take() {
        Value::Array(list) => Ok(list),
        _ => Err("unexpected data from server".into()),
    }
}

/// Every ring of a Polygon or MultiPolygon. GeoJSON order is [lon, lat].
fn rings(geometry: &Value) -> Vec<Ring> {
    let ring = |v: &Value| -> Ring {
        v.as_array().into_iter().flatten().filter_map(|p| Some((p[1].as_f64()?, p[0].as_f64()?))).collect()
    };
    let coords = geometry["coordinates"].as_array();
    match geometry["type"].as_str() {
        Some("Polygon") => coords.into_iter().flatten().map(ring).collect(),
        Some("MultiPolygon") => coords.into_iter().flatten().filter_map(Value::as_array).flatten().map(ring).collect(),
        _ => Vec::new(),
    }
}

pub fn parse_alerts(json: &str) -> Result<Vec<Alert>, String> {
    let mut list: Vec<Alert> = features(json)?
        .iter()
        .filter_map(|f| {
            let p = &f["properties"];
            let text = |key: &str| p[key].as_str().unwrap_or_default().to_string();
            let until = p["ends"].as_str().or(p["expires"].as_str()).unwrap_or_default();
            let until = chrono::DateTime::parse_from_rfc3339(until)
                .map(|t| t.with_timezone(&chrono::Local).format("%a %H:%M").to_string())
                .unwrap_or_default();
            // SAME codes are 0SSCCC: state and county FIPS.
            let counties = p["geocode"]["SAME"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str()?.parse::<u32>().ok().map(|n| n % 100_000))
                .collect();
            Some(Alert {
                id: text("id"),
                event: p["event"].as_str()?.to_string(),
                area: text("areaDesc"),
                headline: text("headline"),
                description: text("description"),
                instruction: text("instruction"),
                until,
                rings: rings(&f["geometry"]),
                counties,
            })
        })
        .collect();
    list.sort_by_key(Alert::rank);
    Ok(list)
}

/// Three CSV tables in one file, each starting with its own header line.
pub fn parse_reports(csv: &str) -> Result<Vec<Report>, String> {
    if !csv.starts_with("Time,") {
        return Err("unexpected data from server".into());
    }
    let mut kind = "";
    let mut list = Vec::new();
    for line in csv.lines() {
        let f: Vec<&str> = line.splitn(8, ',').collect();
        if f.len() < 8 {
            continue;
        }
        if f[0] == "Time" {
            kind = match f[1] {
                "F_Scale" | "F-Scale" => "Tornado",
                "Speed" => "Wind",
                "Size" => "Hail",
                _ => "",
            };
            continue;
        }
        let (Ok(lat), Ok(lon)) = (f[5].parse(), f[6].parse()) else { continue };
        let size = match (kind, f[1].parse::<f32>()) {
            ("Hail", Ok(n)) => format!("{:.2} in", n / 100.0),
            ("Wind", Ok(n)) => format!("{n:.0} mph"),
            _ => f[1].to_string(),
        };
        let text = format!("{size}  {}, {} {}\n{}", f[2], f[3], f[4], f[7].trim_matches('"'));
        list.push(Report { kind, time: f[0].to_string(), text, position: (lat, lon) });
    }
    Ok(list)
}

pub fn parse_outlook(json: &str) -> Result<Vec<Outlook>, String> {
    Ok(features(json)?
        .iter()
        .filter_map(|f| {
            let p = &f["properties"];
            let hex = p["stroke"].as_str()?.strip_prefix('#')?;
            let n = u32::from_str_radix(hex, 16).ok()?;
            let label = p["LABEL2"].as_str().or(p["LABEL"].as_str())?.to_string();
            Some(Outlook { label, color: [(n >> 16) as u8, (n >> 8) as u8, n as u8], rings: rings(&f["geometry"]) })
        })
        .filter(|o| !o.rings.is_empty())
        .collect())
}

/// Ray casting: is the point inside any ring (holes cancel out)?
pub fn inside<'a>(rings: impl IntoIterator<Item = &'a [(f64, f64)]>, p: (f64, f64)) -> bool {
    let mut hit = false;
    for ring in rings {
        for i in 0..ring.len() {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            if (a.0 > p.0) != (b.0 > p.0) && p.1 < a.1 + (p.0 - a.0) / (b.0 - a.0) * (b.1 - a.1) {
                hit = !hit;
            }
        }
    }
    hit
}

/// One feed, refreshed in the background.
pub struct Feed<T> {
    pub items: Vec<T>,
    pub error: Option<String>,
    updated: Option<Instant>,
    tried: Option<Instant>,
    pending: Option<mpsc::Receiver<Result<Vec<T>, String>>>,
}

impl<T: Send + 'static> Feed<T> {
    pub fn new() -> Self {
        Feed { items: Vec::new(), error: None, updated: None, tried: None, pending: None }
    }

    pub fn poll(&mut self, ctx: &egui::Context, every: Duration, fetch: fn() -> Result<Vec<T>, String>) {
        if let Some(result) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.pending = None;
            match result {
                Ok(items) => {
                    self.items = items;
                    self.error = None;
                    self.updated = Some(Instant::now());
                }
                // Keep the old list, but the error stays visible.
                Err(e) => self.error = Some(e),
            }
        }
        if self.pending.is_none() && self.tried.is_none_or(|t| t.elapsed() >= every) {
            self.tried = Some(Instant::now());
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            self.pending = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(fetch());
                ctx.request_repaint();
            });
        }
        ctx.request_repaint_after(every);
    }

    pub fn status(&self) -> String {
        let age = self.updated.map(|t| t.elapsed().as_secs() / 60);
        match (&self.error, age) {
            (Some(e), Some(min)) => format!("Update FAILED, showing data from {min} min ago ({e})"),
            (Some(e), None) => format!("UNAVAILABLE ({e}). This does not mean there is nothing active."),
            (None, Some(min)) => format!("Updated {min} min ago"),
            (None, None) => "Loading...".into(),
        }
    }

    pub fn loaded(&self) -> bool {
        self.updated.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_with_and_without_polygons() {
        let json = r#"{"features":[
          {"geometry":null,"properties":{"id":"w","event":"Tornado Watch","geocode":{"SAME":["019153","019049"]}}},
          {"geometry":{"type":"Polygon","coordinates":[[[-94,41],[-93,41],[-93,42],[-94,42],[-94,41]]]},
           "properties":{"id":"t","event":"Tornado Warning","headline":"H","ends":"2026-05-01T20:00:00-05:00"}}]}"#;
        let list = parse_alerts(json).unwrap();
        assert_eq!(list[0].id, "t", "warnings sort before watches");
        assert_eq!(list[1].counties, [19153, 19049]);
        let rings = || list[0].rings.iter().map(Vec::as_slice);
        assert!(inside(rings(), (41.5, -93.5)));
        assert!(!inside(rings(), (40.5, -93.5)));
        assert!(parse_alerts("{}").is_err());
    }

    #[test]
    fn storm_report_sections() {
        let csv = "Time,F_Scale,Location,County,State,Lat,Lon,Comments\n\
                   2222,UNK,4 SSW CLAREMONT,SULLIVAN,NH,43.32,-72.38,SEEN, ON CAMERA.\n\
                   Time,Speed,Location,County,State,Lat,Lon,Comments\n\
                   1337,62,6 E GEYSER,JUDITH BASIN,MT,47.28,-110.35,(TFX)\n\
                   Time,Size,Location,County,State,Lat,Lon,Comments\n\
                   1627,175,ALLENWOOD,UNION,PA,41.09,-76.9,(CTP)\n";
        let list = parse_reports(csv).unwrap();
        assert_eq!(list.len(), 3);
        assert!(list[0].text.ends_with("SEEN, ON CAMERA."));
        assert_eq!(list[2].kind, "Hail");
        assert!(list[2].text.starts_with("1.75 in"));
        assert!(parse_reports("<html>blocked</html>").is_err());
    }

    #[test]
    fn outlook_colours_and_multipolygons() {
        let json = r##"{"features":[{"geometry":{"type":"MultiPolygon","coordinates":[[[[-99,35],[-97,35],[-97,37],[-99,35]]]]},
          "properties":{"LABEL":"SLGT","LABEL2":"Slight Risk","stroke":"#DDAA00"}}]}"##;
        let list = parse_outlook(json).unwrap();
        assert_eq!((list[0].label.as_str(), list[0].color), ("Slight Risk", [0xdd, 0xaa, 0x00]));
        assert_eq!(list[0].rings[0].len(), 4);
    }
}
