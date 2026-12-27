//! Live radar: the current scan in pieces as the radar sends them, instead of waiting
//! several minutes for the finished file.
//!
//! Kept light on the network: each check lists only the current scan's pieces (a few
//! kilobytes), every piece is downloaded once, nothing is fetched twice, and checks slow
//! down while the window is minimised. A whole scan in pieces is about the same size as
//! the finished file.

use crate::radar::Volume;
use nexrad_data::aws::realtime::{self, Chunk, ChunkIdentifier, ChunkType, VolumeIndex};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// How often to look for new data.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Every {
    Off,
    Minute,
    Half,
    Quarter,
    Live,
}

impl Every {
    pub const ALL: [Every; 5] = [Every::Live, Every::Quarter, Every::Half, Every::Minute, Every::Off];

    pub fn label(self) -> &'static str {
        match self {
            Every::Off => "Off",
            Every::Minute => "Every 1 min",
            Every::Half => "Every 30 s",
            Every::Quarter => "Every 15 s",
            Every::Live => "Live (10 s)",
        }
    }

    pub fn seconds(self) -> Option<u64> {
        match self {
            Every::Off => None,
            Every::Minute => Some(60),
            Every::Half => Some(30),
            Every::Quarter => Some(15),
            Every::Live => Some(10),
        }
    }

    fn code(self) -> char {
        ['o', 'm', 'h', 'q', 'l'][self as usize]
    }

    fn file() -> std::path::PathBuf {
        dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("hookecho/updates.txt")
    }

    pub fn load() -> Every {
        let text = std::fs::read_to_string(Self::file()).unwrap_or_default();
        Every::ALL.into_iter().find(|e| text.starts_with(e.code())).unwrap_or(Every::Half)
    }

    pub fn save(self) {
        let path = Self::file();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, self.code().to_string());
    }
}

/// Minimised: check at most this often.
const BACKGROUND: Duration = Duration::from_secs(120);

/// The same name the finished file will have, so it is never downloaded twice.
pub fn name(site: &str, id: &ChunkIdentifier) -> String {
    format!("{site}{}_V06", id.date_time_prefix().format("%Y%m%d_%H%M%S"))
}

/// What the window tells the worker.
#[derive(Clone, PartialEq)]
struct Wish {
    site: String,
    every: Every,
    minimised: bool,
    /// Goes up when the user presses "Retry now".
    poke: u32,
}

/// What the worker tells the window.
enum News {
    Scan(Volume),
    /// A check failed; the next try is in this many seconds.
    Failed(String, u64),
    /// Working again after failures.
    Back,
}

/// Wait before the next try after `fails` failures in a row: 5, 10, 20, 40, then 60 seconds.
/// Short at first so a Wi-Fi blip is over quickly; longer later so a long outage costs nothing.
pub fn backoff(fails: u32) -> Duration {
    Duration::from_secs((5u64 << fails.saturating_sub(1).min(4)).min(60))
}

/// A check that takes longer than this is treated as failed (a dropped connection can hang).
const CHECK_LIMIT: Duration = Duration::from_secs(60);
/// After this long without a connection, search for the current scan from scratch.
const LONG_OUTAGE: Duration = Duration::from_secs(20 * 60);

pub struct Live {
    wish: Option<Wish>,
    tell: mpsc::Sender<Wish>,
    news: mpsc::Receiver<News>,
    /// Bytes downloaded by the live feed this session.
    pub bytes: Arc<AtomicU64>,
    pub updated: Option<Instant>,
    pub problem: Option<String>,
    /// When the connection was lost, if it is lost.
    pub offline_since: Option<Instant>,
    /// When the next try is due, while offline.
    pub retry_at: Option<Instant>,
    /// Set once when the connection comes back, so missed scans can be filled in.
    pub reconnected: bool,
    poke: u32,
}

impl Live {
    pub fn new(ctx: eframe::egui::Context) -> Self {
        let (tell, wishes) = mpsc::channel();
        let (send, news) = mpsc::channel();
        let bytes = Arc::new(AtomicU64::new(0));
        let counter = bytes.clone();
        std::thread::spawn(move || worker(wishes, send, counter, ctx));
        Live { wish: None, tell, news, bytes, updated: None, problem: None, offline_since: None, retry_at: None, reconnected: false, poke: 0 }
    }

    /// Call every frame; only a change is passed on.
    pub fn want(&mut self, site: &str, every: Every, minimised: bool) {
        let wish = Wish { site: site.trim().to_uppercase(), every, minimised, poke: self.poke };
        if self.wish.as_ref() != Some(&wish) {
            let _ = self.tell.send(wish.clone());
            self.wish = Some(wish);
        }
    }

    /// Try again straight away (for the "Retry now" button).
    pub fn retry_now(&mut self) {
        self.poke = self.poke.wrapping_add(1);
        self.retry_at = Some(Instant::now());
    }

    /// The newest picture of the scan in progress, if a new piece has arrived.
    pub fn take(&mut self) -> Option<Volume> {
        let mut newest = None;
        for news in self.news.try_iter() {
            match news {
                News::Scan(v) => {
                    newest = Some(v);
                    self.updated = Some(Instant::now());
                }
                News::Failed(e, wait) => {
                    self.problem = Some(e);
                    self.offline_since.get_or_insert_with(Instant::now);
                    self.retry_at = Some(Instant::now() + Duration::from_secs(wait));
                }
                News::Back => {
                    self.reconnected = self.offline_since.is_some();
                    (self.problem, self.offline_since, self.retry_at) = (None, None, None);
                }
            }
        }
        newest
    }

    /// Seconds until the next try while offline.
    pub fn retry_in(&self) -> Option<u64> {
        self.retry_at.map(|t| t.saturating_duration_since(Instant::now()).as_secs())
    }

    pub fn megabytes(&self) -> f64 {
        self.bytes.load(Ordering::Relaxed) as f64 / 1_048_576.0
    }
}

/// The scan being followed.
#[derive(Default)]
struct Following {
    site: String,
    volume: Option<VolumeIndex>,
    /// Pieces by sequence number, all from one scan.
    pieces: BTreeMap<usize, Chunk>,
    name: String,
    finished: bool,
}

/// Why a check did not work.
#[derive(Debug)]
struct Problem {
    text: String,
    /// True when the server could not be reached at all; false for a problem with the data,
    /// which says nothing about the connection.
    connection: bool,
}

fn connection(e: impl ToString) -> Problem {
    Problem { text: e.to_string(), connection: true }
}

impl Following {
    async fn check(&mut self, site: &str, bytes: &AtomicU64, log: &mut Log) -> Result<Option<Volume>, Problem> {
        if self.site != site {
            *self = Following { site: site.to_string(), ..Default::default() };
        }
        // Only look for a new scan when there is none yet or this one has ended.
        if self.volume.is_none() || self.finished {
            let latest = match self.volume {
                Some(hint) => realtime::get_latest_volume_from_hint(site, hint).await,
                None => realtime::get_latest_volume(site).await,
            };
            let Some(latest) = latest.map_err(connection)?.volume else {
                return Err(Problem { text: "this radar is not sending live data right now".into(), connection: false });
            };
            if Some(latest) != self.volume {
                (self.volume, self.finished) = (Some(latest), false);
                self.pieces.clear();
            }
        }
        let Some(volume) = self.volume else { return Ok(None) };
        // The list of pieces is tiny; if even that fails, the connection is the problem.
        let ids = realtime::list_chunks_in_volume(site, volume).await.map_err(connection)?;
        let Some(first) = ids.first() else { return Ok(None) };
        let scan = name(site, first);
        if scan != self.name {
            // The radar started over in this slot: a new scan.
            (self.name, self.pieces) = (scan, BTreeMap::new());
        }
        let mut added = false;
        let missing: Vec<&ChunkIdentifier> = ids.iter().filter(|id| !self.pieces.contains_key(&id.sequence())).collect();
        for id in missing {
            match realtime::download_chunk(id).await {
                Ok(piece) => {
                    bytes.fetch_add(piece.chunk.data().len() as u64, Ordering::Relaxed);
                    self.pieces.insert(id.sequence(), piece.chunk);
                    added = true;
                }
                // A piece can be listed a moment before it can be downloaded. Keep what came
                // and get the rest next time; pieces must stay in order, so stop here.
                Err(e) => {
                    log.add(&format!("piece {} not ready yet: {e}", id.sequence()));
                    break;
                }
            }
        }
        self.finished = ids.last().is_some_and(|id| id.chunk_type() == ChunkType::End) && self.pieces.len() >= ids.len();
        // Nothing can be drawn without the first piece, which says how the scan is laid out.
        if !added || !self.pieces.contains_key(&1) {
            return Ok(None);
        }
        // Only pieces in an unbroken run from the first one.
        let run: Vec<Chunk> = self.pieces.iter().enumerate().take_while(|(i, (seq, _))| **seq == i + 1).map(|(_, (_, c))| c.clone()).collect();
        let scan = match realtime::assemble_volume(run) {
            Ok(scan) => scan,
            Err(e) => return Err(Problem { text: format!("could not read the newest pieces: {e}"), connection: false }),
        };
        // The first piece of a scan has set-up information but no radar data yet: nothing to draw.
        if scan.sweeps().is_empty() || scan.site().is_none() {
            return Ok(None);
        }
        Volume::new(self.name.clone(), scan).map(Some).map_err(|e| Problem { text: e, connection: false })
    }
}

/// A small log of what the live feed did, to help find problems:
/// config folder/hookecho/live-log.txt, the newest 300 lines.
struct Log {
    lines: std::collections::VecDeque<String>,
    path: std::path::PathBuf,
}

impl Log {
    fn new() -> Self {
        let path = dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("hookecho/live-log.txt");
        Log { lines: Default::default(), path }
    }

    fn add(&mut self, text: &str) {
        let line = format!("{}  {text}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
        self.lines.push_back(line);
        while self.lines.len() > 300 {
            self.lines.pop_front();
        }
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text: Vec<&str> = self.lines.iter().map(String::as_str).collect();
        let _ = std::fs::write(&self.path, text.join("\n") + "\n");
    }
}

/// Connection failures in a row before saying "offline": one hiccup is not an outage.
const FAILS_BEFORE_OFFLINE: u32 = 3;

fn worker(wishes: mpsc::Receiver<Wish>, send: mpsc::Sender<News>, bytes: Arc<AtomicU64>, ctx: eframe::egui::Context) {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
    let mut wish: Option<Wish> = None;
    let mut following = Following::default();
    let mut next = Instant::now();
    let mut fails = 0u32;
    let mut offline_since: Option<Instant> = None;
    let mut log = Log::new();
    loop {
        // Sleep until the next check, waking early if the settings change.
        let wait = match &wish {
            Some(w) if w.every != Every::Off => next.saturating_duration_since(Instant::now()),
            _ => Duration::from_secs(3600),
        };
        match wishes.recv_timeout(wait) {
            Ok(w) => {
                let check_now = wish.as_ref().is_none_or(|old| {
                    old.site != w.site || old.poke != w.poke || (old.every == Every::Off && w.every != Every::Off)
                });
                wish = Some(w);
                if check_now {
                    next = Instant::now();
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let Some(w) = wish.clone() else { continue };
        let Some(seconds) = w.every.seconds() else { continue };
        let started = Instant::now();
        // After a long outage the scan being followed is long gone: start over.
        if offline_since.is_some_and(|t| t.elapsed() > LONG_OUTAGE) {
            following = Following::default();
        }
        let result = runtime.block_on(async {
            tokio::time::timeout(CHECK_LIMIT, following.check(&w.site, &bytes, &mut log))
                .await
                .unwrap_or_else(|_| Err(connection("no answer from the radar server within 60 s")))
        });
        let gap = if w.minimised { BACKGROUND.max(Duration::from_secs(seconds)) } else { Duration::from_secs(seconds) };
        let mut out = Vec::new();
        match result {
            Ok(scan) => {
                if fails >= FAILS_BEFORE_OFFLINE {
                    log.add("connection is back");
                    out.push(News::Back);
                }
                (fails, offline_since) = (0, None);
                next = started + gap;
                if let Some(scan) = scan {
                    log.add(&format!("{}: {} sweeps so far", scan.name, scan.scan.sweeps().len()));
                    out.push(News::Scan(scan));
                }
            }
            // Bad data is not a lost connection: note it and carry on as usual.
            Err(Problem { text, connection: false }) => {
                log.add(&format!("data problem (not a connection problem): {text}"));
                next = started + gap;
            }
            Err(Problem { text, connection: true }) => {
                fails += 1;
                offline_since.get_or_insert(started);
                log.add(&format!("check failed ({fails} in a row): {text}"));
                // Retry soon at first, then less often; never faster than asked for when minimised.
                let retry = if w.minimised { backoff(fails).max(BACKGROUND) } else { backoff(fails) };
                next = started + retry;
                // Only after several failures in a row is it really offline.
                if fails >= FAILS_BEFORE_OFFLINE {
                    out.push(News::Failed(text, retry.as_secs()));
                }
            }
        }
        for news in out {
            if send.send(news).is_err() {
                return;
            }
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_start_fast_then_slow_down() {
        let waits: Vec<u64> = (1..=8).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(waits, [5, 10, 20, 40, 60, 60, 60, 60]);
    }

    #[test]
    fn choices_and_names() {
        for e in Every::ALL {
            assert_eq!(Every::ALL.into_iter().find(|x| x.code() == e.code()), Some(e));
        }
        assert_eq!(Every::Off.seconds(), None);
        assert!(Every::Live.seconds() < Every::Quarter.seconds());
        let id = ChunkIdentifier::from_name("KTLX", VolumeIndex::new(5).unwrap(), "20240813-123330-001-S", None).unwrap();
        assert_eq!(name("KTLX", &id), "KTLX20240813_123330_V06");
        assert_eq!(crate::radar::scan_time(&name("KTLX", &id)).unwrap().to_rfc3339(), "2024-08-13T12:33:30+00:00");
    }

    /// The pieces of a saved scan put back together give the same scan.
    #[test]
    fn pieces_rebuild_a_scan() {
        let Ok(path) = std::env::var("SAMPLE") else { return };
        let bytes = std::fs::read(&path).unwrap();
        if bytes.len() < 24 || &bytes[..3] != b"AR2" {
            return;
        }
        // A finished file is a 24-byte header plus records; the first piece is header plus
        // the first record, later pieces are one record each.
        let mut at = 24;
        let mut records = Vec::new();
        while at + 4 <= bytes.len() {
            let size = i32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()).unsigned_abs() as usize;
            records.push(bytes[at..(at + 4 + size).min(bytes.len())].to_vec());
            at += 4 + size;
        }
        let mut pieces = vec![Chunk::new([&bytes[..24], &records[0]].concat()).unwrap()];
        pieces.extend(records[1..].iter().map(|r| Chunk::new(r.clone()).unwrap()));
        let whole = crate::radar::open(&path).unwrap();
        // Half the pieces: a scan in progress, with fewer sweeps but the same first sweep.
        let half = realtime::assemble_volume(pieces[..pieces.len() / 2].iter().cloned()).unwrap();
        let all = realtime::assemble_volume(pieces.iter().cloned()).unwrap();
        assert_eq!(all.sweeps().len(), whole.scan.sweeps().len());
        assert!(half.sweeps().len() < all.sweeps().len() && !half.sweeps().is_empty());
        assert_eq!(half.sweeps()[0].radials().len(), all.sweeps()[0].radials().len());
        // The first piece alone: set-up information only. This is what used to be reported
        // as a failure (and "offline") at the start of every scan.
        let first = realtime::assemble_volume(pieces[..1].iter().cloned());
        let drawable = first.as_ref().is_ok_and(|scan| !scan.sweeps().is_empty() && scan.site().is_some());
        assert!(first.is_ok() && !drawable, "the first piece reads but has nothing to draw yet");
    }
}
