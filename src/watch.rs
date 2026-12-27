//! Desktop notifications for National Weather Service warnings at places the user cares about.
//! Runs on its own thread, so it keeps checking while the window is minimised.
//! It can only warn while the program is running and the computer is awake and online.

use crate::places::{self, Place};
use crate::{alarm, desktop, location};
use chrono::{DateTime, Utc};
use eframe::egui;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often the National Weather Service is asked.
const EVERY: Duration = Duration::from_secs(60);
/// After this long without an answer, say that warnings are not being checked.
const BLIND: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, PartialEq)]
pub struct Settings {
    pub on: bool,
    pub severe: bool,
    pub flood: bool,
    pub watches: bool,
    pub saved_places: bool,
    /// Tone, spoken message and a window on top.
    pub alarm: bool,
    /// Sound it for severe thunderstorm and flood warnings too, not only tornado.
    pub alarm_all: bool,
    pub minimize: bool,
    /// Empty = choose automatically.
    pub voice: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            on: true,
            severe: true,
            flood: true,
            watches: false,
            saved_places: true,
            alarm: true,
            alarm_all: true,
            minimize: true,
            voice: String::new(),
        }
    }
}

impl Settings {
    fn wants(&self, event: &str) -> bool {
        match event {
            // Always, while notifications are on.
            "Tornado Warning" => true,
            "Severe Thunderstorm Warning" => self.severe,
            "Flash Flood Warning" => self.flood,
            "Tornado Watch" | "Severe Thunderstorm Watch" => self.watches,
            _ => false,
        }
    }

    /// Does this one deserve the siren? Watches never do.
    fn sounds_for(&self, title: &str) -> bool {
        self.alarm && !title.ends_with("Watch") && (title.starts_with("TORNADO") || self.alarm_all)
    }

    fn text(&self) -> String {
        let flags = [self.on, self.severe, self.flood, self.watches, self.saved_places, self.alarm, self.alarm_all, self.minimize];
        let flags: String = flags.iter().map(|b| if *b { '1' } else { '0' }).collect();
        format!("{flags}\n{}\n", self.voice)
    }

    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        let mut lines = text.lines();
        let flags = lines.next().unwrap_or_default().trim().to_string();
        let fields = [
            &mut s.on, &mut s.severe, &mut s.flood, &mut s.watches, &mut s.saved_places,
            &mut s.alarm, &mut s.alarm_all, &mut s.minimize,
        ];
        for (field, c) in fields.into_iter().zip(flags.chars()) {
            *field = c == '1';
        }
        s.voice = lines.next().unwrap_or_default().trim().to_string();
        s
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(file()).map(|t| Settings::parse(&t)).unwrap_or_default()
    }
}

fn file() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("hookecho/alerts.txt")
}

#[derive(Clone, Debug)]
pub struct Warning {
    /// The same for every update of one warning.
    pub key: String,
    /// Higher is worse; a rise is announced again.
    pub level: u8,
    pub title: String,
    pub text: String,
    pub instruction: String,
    pub places: Vec<String>,
    pub until: Option<DateTime<Utc>>,
}

/// Warnings in an answer from api.weather.gov for one place.
pub fn parse(json: &str, place: &str, settings: Settings, now: DateTime<Utc>) -> Result<Vec<Warning>, String> {
    let value: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let features = value["features"].as_array().ok_or("unexpected data from server")?;
    let mut out = Vec::new();
    for f in features {
        let p = &f["properties"];
        let text = |key: &str| p[key].as_str().unwrap_or_default();
        let first = |key: &str| p["parameters"][key][0].as_str().unwrap_or_default();
        let event = text("event");
        // Tests and exercises must never raise an alarm.
        if text("status") != "Actual" || text("messageType") == "Cancel" || !settings.wants(event) {
            continue;
        }
        // VTEC looks like /O.NEW.KDMX.TO.W.0009.220305T2300Z-220305T2345Z/
        let vtec: Vec<&str> = first("VTEC").trim_matches('/').split('.').collect();
        if vtec.len() >= 6 && matches!(vtec[1], "CAN" | "EXP") {
            continue;
        }
        let until = p["ends"].as_str().or(p["expires"].as_str()).and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc));
        if until.is_some_and(|t| t < now) {
            continue;
        }
        let key = if vtec.len() >= 6 { vtec[2..6].join(".") } else { text("id").to_string() };
        let emergency = first("tornadoDamageThreat") == "CATASTROPHIC" || first("flashFloodDamageThreat") == "CATASTROPHIC";
        let serious = first("tornadoDamageThreat") == "CONSIDERABLE" || first("thunderstormDamageThreat") == "DESTRUCTIVE";
        let observed = event == "Tornado Warning" && first("tornadoDetection") == "OBSERVED";
        let level = if emergency { 3 } else if serious { 2 } else if observed { 1 } else { 0 };
        let title = match (level, event) {
            (3, "Tornado Warning") => "TORNADO EMERGENCY".to_string(),
            (_, "Tornado Warning") => "TORNADO WARNING".to_string(),
            _ => event.to_string(),
        };
        let mut body = text("headline").to_string();
        for extra in [text("instruction"), text("areaDesc")] {
            if !extra.is_empty() {
                body = format!("{body}\n{extra}");
            }
        }
        out.push(Warning { key, level, title, text: body, instruction: text("instruction").to_string(), places: vec![place.to_string()], until });
    }
    Ok(out)
}

/// Join answers for several places, so one storm makes one notification.
fn merge(all: &mut Vec<Warning>, more: Vec<Warning>) {
    for w in more {
        match all.iter_mut().find(|a| a.key == w.key) {
            Some(a) => {
                a.places.extend(w.places);
                a.level = a.level.max(w.level);
            }
            None => all.push(w),
        }
    }
}

/// (warning, place) -> the worst level announced so far.
type Seen = HashMap<(String, String), u8>;

/// What has not been announced yet for a place, or is worse than when it was.
fn fresh(seen: &mut Seen, now: &[Warning]) -> Vec<Warning> {
    now.iter()
        .filter_map(|w| {
            let mut new = w.clone();
            new.places.retain(|place| {
                let at = (w.key.clone(), place.clone());
                let due = seen.get(&at).is_none_or(|level| *level < w.level);
                if due {
                    seen.insert(at, w.level);
                }
                due
            });
            (!new.places.is_empty()).then_some(new)
        })
        .collect()
}

pub fn notify(title: &str, body: &str, urgent: bool) -> Result<(), String> {
    // Some Linux notification programs read the body as markup.
    let body: String = body.replace('&', "and").replace('<', "(").chars().take(400).collect();
    // Right after login the notification service may not be running yet, so try a few times.
    let mut last = String::new();
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_secs(4));
        }
        let mut n = notify_rust::Notification::new();
        n.appname("HookEcho").summary(title).body(&body);
        // A sticky notification can block later ones on Cinnamon (Linux Mint), so it expires.
        #[cfg(all(unix, not(target_os = "macos")))]
        if urgent {
            n.urgency(notify_rust::Urgency::Critical).timeout(notify_rust::Timeout::Milliseconds(60_000)).sound_name("alarm-clock-elapsed");
        }
        let _ = urgent;
        match n.show() {
            Ok(_) => return Ok(()),
            Err(e) => last = e.to_string(),
        }
    }
    // The program that comes with most Linux desktops can work when the direct way does not.
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let level = if urgent { "critical" } else { "normal" };
        let ok = std::process::Command::new("notify-send")
            .args(["-a", "HookEcho", "-u", level, "-t", "60000", "--", title, &body])
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            return Ok(());
        }
    }
    Err(last)
}

#[derive(Default)]
struct Shared {
    settings: Settings,
    places: Vec<Place>,
    active: Vec<Warning>,
    checked: Option<Instant>,
    error: Option<String>,
    notify_error: Option<String>,
    /// Set when something new was announced, so the window can ask for attention.
    ring: bool,
    /// Another HookEcho (the background watcher) is doing the announcing.
    elsewhere: bool,
}

/// Holding this file locked means "I am the one who announces", so there is only one siren.
fn lock(name: &str) -> Option<std::fs::File> {
    let path = file().with_file_name(name);
    std::fs::create_dir_all(path.parent()?).ok()?;
    let file = std::fs::File::create(path).ok()?;
    file.try_lock().is_ok().then_some(file)
}

fn announce(news: &[Warning], settings: &Settings) -> Option<String> {
    let mut failed = None;
    for w in news {
        let title = format!("{}: {}", w.title, w.places.join(", "));
        failed = notify(&title, &w.text, !w.title.ends_with("Watch")).err().or(failed);
    }
    let items: Vec<alarm::Item> = news
        .iter()
        .filter(|w| settings.sounds_for(&w.title))
        .map(|w| alarm::Item {
            title: w.title.clone(),
            places: w.places.clone(),
            until: w.until.map_or(String::new(), |t| t.with_timezone(&chrono::Local).format("%-I:%M %p").to_string()),
            instruction: w.instruction.clone(),
            ends: w.until.map_or(0, |t| t.timestamp()),
            level: w.level,
        })
        .collect();
    if !items.is_empty() {
        let alarm = alarm::Alarm { items, test: false, minimize: settings.minimize, voice: settings.voice.clone() };
        failed = alarm::start(&alarm).err().or(failed);
    }
    failed
}

struct Checked {
    active: Vec<Warning>,
    news: Vec<Warning>,
    error: Option<String>,
    failed: Option<String>,
    elsewhere: bool,
}

struct Core {
    seen: Seen,
    last_good: Instant,
    told_blind: bool,
    lock: Option<std::fs::File>,
}

impl Core {
    fn new() -> Self {
        Core { seen: Seen::new(), last_good: Instant::now(), told_blind: false, lock: None }
    }

    fn check(&mut self, settings: &Settings, places: &[Place]) -> Checked {
        if self.lock.is_none() {
            self.lock = lock("alarm.lock");
        }
        let owner = self.lock.is_some();
        let mut active = Vec::new();
        let mut error = None;
        for place in places {
            match get(place.position).and_then(|json| parse(&json, &place.name, settings.clone(), Utc::now())) {
                Ok(list) => merge(&mut active, list),
                Err(e) => error = Some(e),
            }
        }
        let news = if owner { fresh(&mut self.seen, &active) } else { Vec::new() };
        let failed = announce(&news, settings);
        if error.is_none() {
            self.last_good = Instant::now();
            self.told_blind = false;
        } else if owner && !self.told_blind && self.last_good.elapsed() >= BLIND {
            self.told_blind = true;
            let _ = notify("HookEcho cannot check for warnings", "Use another source until the connection is back.", true);
        }
        Checked { active, news, error, failed, elsewhere: !owner }
    }
}

/// Home (your location) plus saved places if wanted.
fn watched(home: Option<(f64, f64)>, saved: &[Place], settings: &Settings) -> Vec<Place> {
    let mut list: Vec<Place> = home.map(|position| Place { name: "your location".into(), position }).into_iter().collect();
    if settings.saved_places {
        list.extend_from_slice(saved);
    }
    list
}

/// `hookecho --watch`: no window, just warnings. This is what starts at login.
pub fn background() {
    // Only one background watcher.
    let Some(_only) = lock("background.lock") else { return };
    let from_login = desktop::starts_at_login();
    // Refresh the saved location now and every hour, in case the computer has moved.
    std::thread::spawn(|| loop {
        if let Ok(position) = location::system() {
            let _ = location::save(position);
        }
        std::thread::sleep(Duration::from_secs(3600));
    });
    let settings = Settings::load();
    if settings.on {
        let watching = watched(location::saved(), &places::load(), &settings).len();
        let text = match watching {
            0 => "No location yet. Open HookEcho and type your city under My location.".to_string(),
            n => format!("Watching {n} place(s) for warnings."),
        };
        let _ = notify("HookEcho is running", &text, false);
    }
    let mut core = Core::new();
    loop {
        // Turning the startup option off also stops this one.
        if from_login && !desktop::starts_at_login() {
            return;
        }
        let settings = Settings::load();
        let list = watched(location::saved(), &places::load(), &settings);
        if settings.on && !list.is_empty() {
            core.check(&settings, &list);
        } else {
            core.last_good = Instant::now();
        }
        std::thread::sleep(EVERY);
    }
}

pub struct Watcher {
    shared: Arc<Mutex<Shared>>,
    wake: mpsc::Sender<()>,
}

/// What the window shows.
pub struct Status {
    pub settings: Settings,
    pub places: usize,
    pub active: Vec<Warning>,
    pub minutes_since_check: Option<u64>,
    pub error: Option<String>,
    pub notify_error: Option<String>,
    pub elsewhere: bool,
}

fn get(position: (f64, f64)) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build().into();
    let url = format!("https://api.weather.gov/alerts/active?point={:.4},{:.4}", position.0, position.1);
    let mut response = agent.get(&url).header("User-Agent", crate::tiles::USER_AGENT).call().map_err(|e| e.to_string())?;
    response.body_mut().with_config().limit(20_000_000).read_to_string().map_err(|e| e.to_string())
}

fn run(shared: Arc<Mutex<Shared>>, wake: mpsc::Receiver<()>, ctx: egui::Context) {
    let mut core = Core::new();
    loop {
        let (settings, places) = {
            let s = shared.lock().unwrap();
            (s.settings.clone(), s.places.clone())
        };
        if settings.on && !places.is_empty() {
            let checked = core.check(&settings, &places);
            let mut s = shared.lock().unwrap();
            if checked.error.is_none() {
                s.active = checked.active;
                s.checked = Some(Instant::now());
            } else {
                // Keep what was already known and add what did arrive.
                for w in checked.active {
                    s.active.retain(|old| old.key != w.key);
                    s.active.insert(0, w);
                }
            }
            s.error = checked.error;
            s.elsewhere = checked.elsewhere;
            s.ring |= !checked.news.is_empty();
            if !checked.news.is_empty() {
                s.notify_error = checked.failed;
            }
            drop(s);
            ctx.request_repaint();
        } else {
            core.last_good = Instant::now();
        }
        match wake.recv_timeout(EVERY) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

impl Watcher {
    pub fn new(ctx: egui::Context) -> Self {
        let settings = Settings::load();
        let shared = Arc::new(Mutex::new(Shared { settings, ..Default::default() }));
        let (wake, rx) = mpsc::channel();
        let inner = shared.clone();
        std::thread::spawn(move || run(inner, rx, ctx));
        Watcher { shared, wake }
    }

    /// Tell the thread which places to watch: home, and saved places if chosen.
    pub fn watch(&self, home: Option<(f64, f64)>, saved: &[Place]) {
        let mut s = self.shared.lock().unwrap();
        let places = watched(home, saved, &s.settings);
        if places != s.places {
            s.places = places;
            s.active.clear();
            s.checked = None;
            drop(s);
            let _ = self.wake.send(());
        }
    }

    pub fn set(&self, settings: Settings) {
        let mut s = self.shared.lock().unwrap();
        if s.settings == settings {
            return;
        }
        s.settings = settings.clone();
        s.active.clear();
        s.checked = None;
        drop(s);
        let path = file();
        let saved = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, settings.text()));
        if let Err(e) = saved {
            self.shared.lock().unwrap().notify_error = Some(format!("could not save the choice: {e}"));
        }
        let _ = self.wake.send(());
    }

    pub fn test(&self) {
        // On its own thread: a missing notification service can take a while to give up.
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let result = notify("HookEcho test", "This is what a warning notification looks like. It is only a test.", false);
            shared.lock().unwrap().notify_error = result.err();
        });
    }

    /// True once after something new was announced.
    pub fn take_ring(&self) -> bool {
        std::mem::take(&mut self.shared.lock().unwrap().ring)
    }

    pub fn status(&self) -> Status {
        let s = self.shared.lock().unwrap();
        let now = Utc::now();
        Status {
            settings: s.settings.clone(),
            places: s.places.len(),
            active: if s.settings.on { s.active.iter().filter(|w| w.until.is_none_or(|t| t >= now)).cloned().collect() } else { Vec::new() },
            minutes_since_check: s.checked.map(|t| t.elapsed().as_secs() / 60),
            error: s.error.clone(),
            notify_error: s.notify_error.clone(),
            elsewhere: s.elsewhere,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn answer(status: &str, action: &str, threat: &str) -> String {
        format!(
            r#"{{"features":[{{"properties":{{"id":"x","status":"{status}","messageType":"Alert","event":"Tornado Warning",
            "headline":"Tornado Warning issued","areaDesc":"Polk, IA","instruction":"Take cover now.",
            "ends":"2026-05-01T20:00:00-05:00",
            "parameters":{{"VTEC":["/O.{action}.KDMX.TO.W.0009.260502T0030Z-260502T0100Z/"],"tornadoDamageThreat":["{threat}"]}}}}}}]}}"#
        )
    }

    #[test]
    fn warns_once_and_again_only_if_worse() {
        let now = Utc.with_ymd_and_hms(2026, 5, 2, 0, 40, 0).unwrap();
        let s = Settings::default();
        let get = |status, action, threat| parse(&answer(status, action, threat), "Home", s.clone(), now).unwrap();
        let mut seen = Seen::new();
        let first = get("Actual", "NEW", "");
        assert_eq!(first[0].title, "TORNADO WARNING");
        assert!(first[0].text.contains("Take cover"));
        assert_eq!(fresh(&mut seen, &first).len(), 1);
        assert_eq!(fresh(&mut seen, &get("Actual", "CON", "")).len(), 0, "an update is not a new warning");
        let worse = get("Actual", "CON", "CATASTROPHIC");
        assert_eq!(worse[0].title, "TORNADO EMERGENCY");
        assert_eq!(fresh(&mut seen, &worse).len(), 1);
        assert!(get("Test", "NEW", "").is_empty());
        assert!(get("Actual", "CAN", "").is_empty());
        let later = Utc.with_ymd_and_hms(2026, 5, 2, 2, 0, 0).unwrap();
        assert!(parse(&answer("Actual", "NEW", ""), "Home", s.clone(), later).unwrap().is_empty(), "expired");
        assert!(parse("{}", "Home", s.clone(), now).is_err());
        let mut both = get("Actual", "NEW", "");
        merge(&mut both, parse(&answer("Actual", "NEW", ""), "Work", s.clone(), now).unwrap());
        assert_eq!((both.len(), both[0].places.len()), (1, 2));
        // A place added while the warning is running is still told about it.
        let mut seen = Seen::new();
        assert_eq!(fresh(&mut seen, &get("Actual", "NEW", "")).len(), 1);
        assert_eq!(fresh(&mut seen, &both)[0].places, ["Work"]);
    }

    #[test]
    fn choices_survive_saving() {
        let s = Settings { severe: false, watches: true, saved_places: false, alarm_all: false, voice: "VW Tom".into(), ..Default::default() };
        assert!(Settings::parse(&s.text()) == s);
        assert!(Settings::parse("") == Settings::default());
        // A file from the version before the alarm keeps its choices and gets the new defaults.
        let old = Settings::parse("10110");
        assert!(!old.severe && old.watches && !old.saved_places && old.alarm && old.minimize);
        assert!(s.sounds_for("TORNADO WARNING") && !s.sounds_for("Flash Flood Warning") && !s.sounds_for("Tornado Watch"));
    }

    /// Run with: NOTIFY=1 cargo test (needs a desktop notification service).
    #[test]
    fn shows_a_real_notification() {
        if std::env::var("NOTIFY").is_ok() {
            notify("TORNADO WARNING: your location", "Test <b> & more\nTake cover now.", true).unwrap();
        }
    }
}
