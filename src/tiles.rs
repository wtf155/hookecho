//! Map tiles from a choice of providers. For OpenStreetMap this follows the tile usage
//! policy (https://operations.osmfoundation.org/policies/tiles/): identify the app, cache
//! for at least 7 days, only fetch what is on screen. Google tiles are not kept on disk.

use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime};

/// If you share this program, add your own contact address here.
pub const USER_AGENT: &str = concat!("HookEcho/", env!("CARGO_PKG_VERSION"), " (personal radar viewer)");
const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);

pub type Key = (u8, u32, u32);
/// (which map it was for, tile, picture)
type Reply = (u64, Key, Option<egui::ColorImage>);

pub struct Provider {
    pub name: &'static str,
    /// {z} {x} {y} and {key} are filled in.
    url: &'static str,
    pub credit: &'static str,
    pub credit_url: &'static str,
    pub max_zoom: u8,
    /// Which key box it needs: "carto", "google" or "".
    pub key: &'static str,
}

/// The built-in maps. The last choice after these is "Custom".
pub const PROVIDERS: [Provider; 8] = [
    Provider { name: "OpenStreetMap", url: "https://tile.openstreetmap.org/{z}/{x}/{y}.png", credit: "© OpenStreetMap contributors", credit_url: "https://www.openstreetmap.org/copyright", max_zoom: 19, key: "" },
    Provider { name: "OpenTopoMap (terrain)", url: "https://tile.opentopomap.org/{z}/{x}/{y}.png", credit: "© OpenStreetMap contributors, SRTM | © OpenTopoMap (CC-BY-SA)", credit_url: "https://opentopomap.org/about", max_zoom: 17, key: "" },
    Provider { name: "USGS satellite (US only)", url: "https://basemap.nationalmap.gov/arcgis/rest/services/USGSImageryOnly/MapServer/tile/{z}/{y}/{x}", credit: "USGS The National Map", credit_url: "https://www.usgs.gov/programs/national-geospatial-program/national-map", max_zoom: 16, key: "" },
    Provider { name: "USGS topo (US only)", url: "https://basemap.nationalmap.gov/arcgis/rest/services/USGSTopo/MapServer/tile/{z}/{y}/{x}", credit: "USGS The National Map", credit_url: "https://www.usgs.gov/programs/national-geospatial-program/national-map", max_zoom: 16, key: "" },
    Provider { name: "CARTO dark", url: "https://basemaps.cartocdn.com/rastertiles/dark_all/{z}/{x}/{y}.png?key={key}", credit: "© OpenStreetMap contributors, © CARTO", credit_url: "https://carto.com/attribution", max_zoom: 20, key: "carto" },
    Provider { name: "CARTO light", url: "https://basemaps.cartocdn.com/rastertiles/light_all/{z}/{x}/{y}.png?key={key}", credit: "© OpenStreetMap contributors, © CARTO", credit_url: "https://carto.com/attribution", max_zoom: 20, key: "carto" },
    Provider { name: "Google roadmap", url: "roadmap", credit: "Map data © Google", credit_url: "https://www.google.com/intl/en_us/help/legalnotices_maps/", max_zoom: 20, key: "google" },
    Provider { name: "Google satellite", url: "satellite", credit: "Imagery © Google", credit_url: "https://www.google.com/intl/en_us/help/legalnotices_maps/", max_zoom: 20, key: "google" },
];

/// What the user chose, saved between runs.
#[derive(Clone, PartialEq, Default)]
pub struct MapSettings {
    /// Index into PROVIDERS; PROVIDERS.len() means custom.
    pub choice: usize,
    pub custom_url: String,
    pub carto_key: String,
    pub google_key: String,
}

fn settings_file() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("hookecho/map.txt")
}

impl MapSettings {
    pub fn load() -> Self {
        let text = std::fs::read_to_string(settings_file()).unwrap_or_default();
        let mut lines = text.lines().map(str::trim);
        let choice = lines.next().and_then(|l| l.parse().ok()).unwrap_or(0).min(PROVIDERS.len());
        let mut next = || lines.next().unwrap_or_default().to_string();
        MapSettings { choice, custom_url: next(), carto_key: next(), google_key: next() }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = settings_file();
        std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
        // One per line; a newline typed into a box would break the file.
        let clean = |s: &str| s.replace(['\n', '\r'], "").trim().to_string();
        let text = format!("{}\n{}\n{}\n{}\n", self.choice, clean(&self.custom_url), clean(&self.carto_key), clean(&self.google_key));
        std::fs::write(path, text)
    }

    pub fn name(&self) -> &str {
        PROVIDERS.get(self.choice).map_or("Custom", |p| p.name)
    }

    pub fn credit(&self) -> (&str, &str) {
        PROVIDERS.get(self.choice).map_or(("Map: custom source", ""), |p| (p.credit, p.credit_url))
    }

    pub fn max_zoom(&self) -> u8 {
        PROVIDERS.get(self.choice).map_or(19, |p| p.max_zoom)
    }

    /// Why this map cannot load yet, if it cannot.
    pub fn missing(&self) -> Option<&'static str> {
        match PROVIDERS.get(self.choice).map(|p| p.key) {
            Some("carto") if self.carto_key.trim().is_empty() => Some("CARTO maps need a free key from carto.com/basemaps/apikey"),
            Some("google") if self.google_key.trim().is_empty() => Some("Google maps need your own Google Maps Platform key with billing turned on"),
            None if !(self.custom_url.contains("{z}") && self.custom_url.contains("{x}") && self.custom_url.contains("{y}")) => {
                Some("Custom address must contain {z}, {x} and {y}")
            }
            _ => None,
        }
    }
}

/// Only letters, digits and a few signs, so a typed key cannot change the address.
fn safe(key: &str) -> String {
    key.trim().chars().filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).collect()
}

pub fn fill(template: &str, (z, x, y): Key, key: &str) -> String {
    template.replace("{z}", &z.to_string()).replace("{x}", &x.to_string()).replace("{y}", &y.to_string()).replace("{key}", &safe(key))
}

/// The address pattern and cache folder workers use for the current map.
#[derive(Clone, Default)]
struct Active {
    generation: u64,
    /// Empty: nothing can be fetched (a key or a Google session is missing).
    template: String,
    folder: String,
    key: String,
    keep_on_disk: bool,
}

/// Google needs a "session" before it hands out tiles.
fn google_session(agent: &ureq::Agent, key: &str, map_type: &str) -> Result<String, String> {
    let url = format!("https://tile.googleapis.com/v1/createSession?key={}", safe(key));
    let body = serde_json::json!({"mapType": map_type, "language": "en-US", "region": "US"}).to_string();
    let mut response = agent.post(&url).header("Content-Type", "application/json").send(body.as_bytes()).map_err(|e| e.to_string())?;
    let text = response.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    v["session"].as_str().map(safe).ok_or_else(|| v["error"]["message"].as_str().unwrap_or("Google refused the key").to_string())
}

pub struct Tiles {
    ready: HashMap<Key, (egui::TextureHandle, Arc<egui::ColorImage>)>,
    active: Arc<RwLock<Active>>,
    pub settings: MapSettings,
    /// A problem with the chosen map, to show the user.
    pub problem: Arc<Mutex<Option<String>>>,
    /// Goes up whenever a tile arrives.
    pub version: u64,
    /// When each tile was last asked for, so failures can be retried.
    asked: HashMap<Key, Instant>,
    jobs: Arc<Queue>,
    done: mpsc::Receiver<Reply>,
}

/// Newest request first, so the view you are looking at loads before ones you zoomed past.
#[derive(Default)]
struct Queue {
    stack: Mutex<Vec<Key>>,
    wake: Condvar,
}

const QUEUE_LIMIT: usize = 96;
const RETRY: Duration = Duration::from_secs(30);

fn cache_path(folder: &str, (z, x, y): Key) -> PathBuf {
    let root = dirs::cache_dir().unwrap_or_else(std::env::temp_dir);
    // OpenStreetMap keeps the old folder so tiles already saved are not lost.
    let base = if folder == "osm" { root.join("hookecho/tiles") } else { root.join(format!("hookecho/tiles-{folder}")) };
    base.join(format!("{z}/{x}/{y}.png"))
}

fn decode(bytes: &[u8]) -> Option<egui::ColorImage> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &img))
}

/// Disk first; revalidate with the server once the copy is over a week old.
fn load(agent: &ureq::Agent, active: &Active, key: Key) -> Option<Vec<u8>> {
    if active.template.is_empty() {
        return None;
    }
    let url = fill(&active.template, key, &active.key);
    if !active.keep_on_disk {
        let mut response = agent.get(&url).header("User-Agent", USER_AGENT).call().ok()?;
        return (response.status().as_u16() == 200).then(|| response.body_mut().read_to_vec().ok()).flatten();
    }
    let path = cache_path(&active.folder, key);
    let tag_path = path.with_extension("etag");
    let cached = std::fs::read(&path).ok();
    let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let fresh = age.and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|a| a < WEEK);
    if cached.is_some() && fresh {
        return cached;
    }
    let mut request = agent.get(&url).header("User-Agent", USER_AGENT);
    if let (Some(_), Ok(tag)) = (&cached, std::fs::read_to_string(&tag_path)) {
        request = request.header("If-None-Match", &tag);
    }
    let Ok(mut response) = request.call() else { return cached };
    match response.status().as_u16() {
        200 => {
            let tag = response.headers().get("etag").and_then(|v| v.to_str().ok()).map(str::to_owned);
            let Ok(bytes) = response.body_mut().read_to_vec() else { return cached };
            let _ = std::fs::create_dir_all(path.parent()?);
            let _ = std::fs::write(&path, &bytes);
            if let Some(tag) = tag {
                let _ = std::fs::write(&tag_path, tag);
            }
            Some(bytes)
        }
        304 => {
            // Unchanged: restart the week.
            let bytes = cached?;
            let _ = std::fs::write(&path, &bytes);
            Some(bytes)
        }
        _ => cached,
    }
}

impl Tiles {
    pub fn new(ctx: egui::Context) -> Self {
        let jobs = Arc::new(Queue::default());
        let active = Arc::new(RwLock::new(Active::default()));
        let (done_tx, done) = mpsc::channel();
        // Two polite workers.
        for _ in 0..2 {
            let (jobs, done_tx, ctx, active) = (jobs.clone(), done_tx.clone(), ctx.clone(), active.clone());
            std::thread::spawn(move || {
                let agent: ureq::Agent = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(15)))
                    .http_status_as_error(false)
                    .build()
                    .into();
                loop {
                    let key = {
                        let mut stack = jobs.stack.lock().unwrap();
                        loop {
                            match stack.pop() {
                                Some(key) => break key,
                                None => stack = jobs.wake.wait(stack).unwrap(),
                            }
                        }
                    };
                    let now = active.read().unwrap().clone();
                    let image = load(&agent, &now, key).and_then(|b| decode(&b));
                    if done_tx.send((now.generation, key, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        let mut tiles = Tiles {
            ready: HashMap::new(),
            active,
            settings: MapSettings::default(),
            problem: Default::default(),
            version: 0,
            asked: HashMap::new(),
            jobs,
            done,
        };
        tiles.use_map(MapSettings::load(), &ctx);
        tiles
    }

    /// Switch to another map. Tiles of the old map are dropped from memory.
    pub fn use_map(&mut self, settings: MapSettings, ctx: &egui::Context) {
        let generation = self.active.read().unwrap().generation + 1;
        self.ready.clear();
        self.asked.clear();
        self.jobs.stack.lock().unwrap().clear();
        self.version += 1;
        *self.problem.lock().unwrap() = settings.missing().map(str::to_string);
        let mut next = Active { generation, ..Default::default() };
        if settings.missing().is_none() {
            match PROVIDERS.get(settings.choice) {
                Some(p) if p.key == "google" => {
                    // Fetch a session first, in the background.
                    let (active, problem, key, ctx) = (self.active.clone(), self.problem.clone(), settings.google_key.clone(), ctx.clone());
                    let map_type = p.url;
                    std::thread::spawn(move || {
                        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).build().into();
                        match google_session(&agent, &key, map_type) {
                            Ok(session) => {
                                let mut a = active.write().unwrap();
                                if a.generation == generation {
                                    a.template = format!("https://tile.googleapis.com/v1/2dtiles/{{z}}/{{x}}/{{y}}?session={session}&key={{key}}");
                                }
                            }
                            Err(e) => *problem.lock().unwrap() = Some(format!("Google: {e}")),
                        }
                        ctx.request_repaint();
                    });
                    next.key = settings.google_key.clone();
                }
                Some(p) => {
                    next.template = p.url.to_string();
                    next.key = settings.carto_key.clone();
                    next.folder = ["osm", "topo", "usgs-sat", "usgs-topo", "carto-dark", "carto-light"][settings.choice.min(5)].to_string();
                    next.keep_on_disk = true;
                }
                None => {
                    next.template = settings.custom_url.trim().to_string();
                    next.folder = format!("custom-{:x}", settings.custom_url.trim().bytes().fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64)));
                    next.keep_on_disk = true;
                }
            }
        }
        *self.active.write().unwrap() = next;
        self.settings = settings;
    }

    /// Credit line for the corner of the map.
    pub fn credit(&self) -> (&str, &str) {
        self.settings.credit()
    }

    pub fn max_zoom(&self) -> u8 {
        self.settings.max_zoom()
    }

    /// Take in finished downloads. Call once per frame.
    pub fn receive(&mut self, ctx: &egui::Context) {
        let generation = self.active.read().unwrap().generation;
        for (made_for, key, image) in self.done.try_iter() {
            if made_for != generation {
                continue;
            }
            if let Some(image) = image {
                let name = format!("tile{key:?}");
                let image = Arc::new(image);
                let texture = ctx.load_texture(name, image.clone(), egui::TextureOptions::LINEAR);
                self.ready.insert(key, (texture, image));
                self.version += 1;
            }
        }
    }

    /// A tile already in memory; never starts a download.
    pub fn peek(&self, key: Key) -> Option<egui::TextureId> {
        self.ready.get(&key).map(|t| t.0.id())
    }

    /// The picture itself, downloading it if needed.
    pub fn pixels(&mut self, key: Key) -> Option<Arc<egui::ColorImage>> {
        self.get(key)?;
        self.ready.get(&key).map(|t| t.1.clone())
    }

    pub fn get(&mut self, key: Key) -> Option<egui::TextureId> {
        if let Some(id) = self.peek(key) {
            return Some(id);
        }
        if self.asked.get(&key).is_none_or(|t| t.elapsed() > RETRY) {
            self.asked.insert(key, Instant::now());
            let mut stack = self.jobs.stack.lock().unwrap();
            stack.push(key);
            if stack.len() > QUEUE_LIMIT {
                let stale = stack.remove(0);
                self.asked.remove(&stale);
            }
            self.jobs.wake.notify_one();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_keys() {
        assert_eq!(fill(PROVIDERS[0].url, (5, 7, 12), ""), "https://tile.openstreetmap.org/5/7/12.png");
        // USGS puts y before x.
        assert!(fill(PROVIDERS[2].url, (5, 7, 12), "").ends_with("/tile/5/12/7"));
        // A key cannot add anything to the address.
        assert!(fill(PROVIDERS[4].url, (1, 0, 0), "abc&x=1/../?").ends_with("?key=abcx1.."));
        let mut s = MapSettings { choice: 4, ..Default::default() };
        assert!(s.missing().is_some());
        s.carto_key = "k".into();
        assert!(s.missing().is_none());
        s.choice = PROVIDERS.len();
        s.custom_url = "https://example.org/{z}/{x}.png".into();
        assert!(s.missing().is_some(), "custom needs {{y}}");
        s.custom_url.push_str("?{y}");
        assert!(s.missing().is_none());
    }
}
