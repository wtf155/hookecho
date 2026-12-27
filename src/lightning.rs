//! Lightning from the Geostationary Lightning Mapper (GLM) on NOAA's GOES satellites.
//! The files are public and free: https://registry.opendata.aws/noaa-goes/
//! GLM sees total lightning (in cloud and to ground) and places a flash to about 10 km.

use chrono::{DateTime, Datelike, Duration, Timelike, Utc};
use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Instant;

#[derive(Clone, Copy)]
pub struct Flash {
    pub position: (f64, f64),
    pub time: DateTime<Utc>,
}

/// The bucket that covered this longitude at this time. Satellites have been replaced
/// over the years, so old saved scans need the older one.
pub fn bucket(longitude: f64, time: DateTime<Utc>) -> &'static str {
    let day = (time.year(), time.ordinal());
    if longitude > -105.0 {
        // GOES-19 took over the eastern position on 7 April 2025.
        if day >= (2025, 97) { "noaa-goes19" } else { "noaa-goes16" }
    } else if day >= (2023, 4) {
        "noaa-goes18"
    } else {
        "noaa-goes17"
    }
}

/// Start time from a name such as OR_GLM-L2-LCFA_G16_s20181830433000_e..._c....nc
pub fn file_time(name: &str) -> Option<DateTime<Utc>> {
    let stamp = name.split("_s").nth(1)?.get(..13)?;
    let number = |from: usize, to: usize| stamp.get(from..to)?.parse::<u32>().ok();
    let date = chrono::NaiveDate::from_yo_opt(number(0, 4)? as i32, number(4, 7)?)?;
    Some(date.and_hms_opt(number(7, 9)?, number(9, 11)?, number(11, 13)?)?.and_utc())
}

pub fn parse(bytes: Vec<u8>, time: DateTime<Utc>) -> Result<Vec<Flash>, String> {
    let file = netcdf_reader::NcFile::from_vec(bytes).map_err(|e| e.to_string())?;
    let read = |name: &str| file.read_variable_as_f64(name).map_err(|e| e.to_string());
    let (lat, lon) = (read("flash_lat")?, read("flash_lon")?);
    Ok(lat
        .iter()
        .zip(lon.iter())
        .filter(|(a, o)| a.abs() <= 90.0 && o.abs() <= 180.0)
        .map(|(a, o)| Flash { position: (*a, *o), time })
        .collect())
}

/// File names inside an S3 listing.
fn keys(xml: &str) -> Vec<String> {
    xml.split("<Key>").skip(1).filter_map(|part| part.split("</Key>").next()).map(str::to_string).collect()
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(30))).build().into();
    let mut response = agent.get(url).header("User-Agent", crate::tiles::USER_AGENT).call().map_err(|e| e.to_string())?;
    response.body_mut().with_config().limit(20_000_000).read_to_vec().map_err(|e| e.to_string())
}

/// File names in the `minutes` before `end`.
fn list(bucket: &str, end: DateTime<Utc>, minutes: i64) -> Result<Vec<String>, String> {
    let start = end - Duration::minutes(minutes);
    let mut hours = vec![start];
    if start.hour() != end.hour() {
        hours.push(end);
    }
    let mut out = Vec::new();
    for h in hours {
        let url = format!(
            "https://{bucket}.s3.amazonaws.com/?list-type=2&prefix=GLM-L2-LCFA/{}/{:03}/{:02}/",
            h.year(),
            h.ordinal(),
            h.hour()
        );
        out.extend(keys(&String::from_utf8_lossy(&get(&url)?)));
    }
    out.retain(|k| file_time(k).is_some_and(|t| t >= start && t <= end));
    Ok(out)
}

/// A flash on screen.
#[derive(Clone, Copy)]
pub struct Seen {
    pub flash: Flash,
    /// Seconds between the flash and the time shown.
    pub age: i64,
    /// Seconds since this program received it.
    pub known: f32,
}

type Files = Vec<(String, Vec<Flash>)>;

/// Downloads in the background and remembers what it already has.
#[derive(Default)]
pub struct Lightning {
    pub on: bool,
    /// How far back to show.
    pub minutes: i64,
    /// File name -> when it arrived here, and its flashes.
    files: HashMap<String, (Instant, Vec<Flash>)>,
    pending: Option<mpsc::Receiver<Result<Files, String>>>,
    asked: Option<(&'static str, i64, i64)>,
    tried: Option<Instant>,
    pub error: Option<String>,
    /// Flashes from files opened by hand; shown whatever the time.
    pub opened: Vec<Flash>,
    /// End of the window on screen.
    pub end: Option<DateTime<Utc>>,
}

impl Lightning {
    pub fn new() -> Self {
        Lightning { minutes: 5, ..Default::default() }
    }

    /// True once any download has succeeded.
    pub fn has_data(&self) -> bool {
        !self.files.is_empty() || !self.opened.is_empty()
    }

    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    /// `end` is now for live radar, or the time of a saved scan.
    pub fn poll(&mut self, ctx: &eframe::egui::Context, longitude: f64, end: DateTime<Utc>, live: bool) {
        if let Some(result) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.pending = None;
            match result {
                Ok(files) => {
                    let now = Instant::now();
                    self.files.extend(files.into_iter().map(|(k, f)| (k, (now, f))));
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
        self.end = Some(end);
        if !self.on {
            return;
        }
        let bucket = bucket(longitude, end);
        // Ask again every half minute while live, or whenever the time shown changes.
        let want = (bucket, if live { 0 } else { end.timestamp() }, self.minutes);
        let due = self.tried.is_none_or(|t| t.elapsed().as_secs() >= 20);
        if self.pending.is_none() && (self.asked != Some(want) || (due && (live || self.error.is_some()))) {
            self.asked = Some(want);
            self.tried = Some(Instant::now());
            let have: Vec<String> = self.files.keys().cloned().collect();
            let (tx, rx) = mpsc::channel();
            let (ctx, minutes) = (ctx.clone(), self.minutes);
            self.pending = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(download(bucket, end, minutes, &have));
                ctx.request_repaint();
            });
        }
        // Keep an hour at most, so memory stays small.
        if self.files.len() > 180 {
            self.files.retain(|k, _| file_time(k).is_some_and(|t| (end - t).num_minutes().abs() <= 30));
        }
        // Keeps new flashes coming and lets old ones drop off the screen.
        if live {
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
    }

    /// Flashes inside the time window. Older ones are left out, so they leave the screen.
    pub fn visible(&self) -> Vec<Seen> {
        let opened = self.opened.iter().map(|f| Seen { flash: *f, age: 0, known: 60.0 });
        let Some(end) = self.end.filter(|_| self.on) else { return opened.collect() };
        let window = self.minutes * 60;
        self.files
            .values()
            .flat_map(|(arrived, flashes)| {
                let known = arrived.elapsed().as_secs_f32();
                flashes.iter().map(move |f| Seen { flash: *f, age: (end - f.time).num_seconds(), known })
            })
            .filter(|s| (0..=window).contains(&s.age))
            .chain(opened)
            .collect()
    }
}

fn download(bucket: &str, end: DateTime<Utc>, minutes: i64, have: &[String]) -> Result<Files, String> {
    let listed = list(bucket, end, minutes)?;
    // The satellite sends a file every 20 seconds, so none at all means something is wrong.
    // Saying "0 flashes" then would be dangerous.
    if listed.is_empty() {
        return Err("no lightning files for this time".into());
    }
    let wanted: Vec<String> = listed.into_iter().filter(|k| !have.contains(k)).collect();
    let mut out = Vec::new();
    let mut last_error = None;
    // Four at a time.
    for batch in wanted.chunks(4) {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = batch
                .iter()
                .map(|key| {
                    scope.spawn(move || {
                        let time = file_time(key).ok_or("odd file name")?;
                        let flashes = parse(get(&format!("https://{bucket}.s3.amazonaws.com/{key}"))?, time)?;
                        Ok::<_, String>((key.clone(), flashes))
                    })
                })
                .collect();
            for job in jobs {
                match job.join() {
                    Ok(Ok(file)) => out.push(file),
                    Ok(Err(e)) => last_error = Some(e),
                    Err(_) => last_error = Some("a lightning file could not be read".into()),
                }
            }
        });
    }
    match last_error {
        Some(e) if out.is_empty() => Err(e),
        _ => Ok(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn names_listings_and_satellites() {
        let name = "GLM-L2-LCFA/2018/183/04/OR_GLM-L2-LCFA_G16_s20181830433000_e20181830433200_c20181830433231.nc";
        assert_eq!(file_time(name), Some(Utc.with_ymd_and_hms(2018, 7, 2, 4, 33, 0).unwrap()));
        assert_eq!(keys("<a><Key>x.nc</Key></a><b><Key>y.nc</Key></b>"), ["x.nc", "y.nc"]);
        let at = |y, m, d| Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap();
        assert_eq!(bucket(-93.0, at(2022, 3, 5)), "noaa-goes16");
        assert_eq!(bucket(-93.0, at(2026, 12, 14)), "noaa-goes19");
        assert_eq!(bucket(-122.0, at(2026, 12, 14)), "noaa-goes18");
    }

    /// Run with: GLM=path/to/file.nc cargo test
    #[test]
    fn sample_lightning_file() {
        let Ok(path) = std::env::var("GLM") else { return };
        let time = file_time(path.rsplit('/').next().unwrap()).unwrap();
        let flashes = parse(std::fs::read(&path).unwrap(), time).unwrap();
        println!("{} flashes, first at {:?}", flashes.len(), flashes.first().map(|f| f.position));
        assert!(flashes.len() > 50);
        // GOES-16 looked at the Americas.
        assert!(flashes.iter().all(|f| (-70.0..70.0).contains(&f.position.0) && (-160.0..-10.0).contains(&f.position.1)));
    }
}
