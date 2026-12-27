//! The alarm tone and the spoken message.
//!
//! The alarm sound is a recording supplied by the project owner (assets/alarm-first.wav and alarm-end.wav). It is not
//! the broadcast attention signal and has none of the data bursts broadcast equipment listens
//! for. Still, do not play it on a stream, radio or video.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: u32 = 22_050;

/// A program that will not flash a console window on Windows.
pub fn quiet(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Played first: three two-tone beeps, then a long steady tone.
const FIRST: &[u8] = include_bytes!("../assets/alarm-first.wav");
/// Played after the spoken warning: three short two-tone beeps.
const END: &[u8] = include_bytes!("../assets/alarm-end.wav");
/// Seconds into the first sound where the long tone starts.
const LONG_TONE_FROM: f32 = 5.6;

/// The samples of a sound file, whatever extra sections its header has.
fn samples(sound: &'static [u8]) -> &'static [u8] {
    let mut at = 12;
    while at + 8 <= sound.len() {
        let size = u32::from_le_bytes([sound[at + 4], sound[at + 5], sound[at + 6], sound[at + 7]]) as usize;
        if &sound[at..at + 4] == b"data" {
            return &sound[at + 8..(at + 8 + size).min(sound.len())];
        }
        at += 8 + size + size % 2;
    }
    &[]
}

/// A WAV file for the samples and its length in seconds.
fn wav(pcm: &[u8]) -> (Vec<u8>, f32) {
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend(b"RIFF");
    out.extend((36 + pcm.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // mono
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend((pcm.len() as u32).to_le_bytes());
    out.extend(pcm);
    (out, pcm.len() as f32 / 2.0 / RATE as f32)
}

/// The sound before the spoken warning. The short one (for the test) has only the beeps.
pub fn opening(short: bool) -> (Vec<u8>, f32) {
    let all = samples(FIRST);
    let end = if short { ((LONG_TONE_FROM * RATE as f32) as usize * 2).min(all.len()) } else { all.len() };
    wav(&all[..end])
}

/// The sound after the spoken warning.
pub fn closing() -> (Vec<u8>, f32) {
    wav(samples(END))
}

/// The "Tom" voice if this computer has it, else a calm man's voice, else whatever is there.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn pick_voice<'a>(installed: &'a [String], chosen: &str) -> Option<&'a str> {
    let has_word = |name: &str, word: &str| name.split(|c: char| !c.is_alphanumeric()).any(|w| w.eq_ignore_ascii_case(word));
    let find = |word: &str| installed.iter().find(|v| has_word(v, word));
    installed.iter().find(|v| *v == chosen).or_else(|| find("Tom")).or_else(|| find("David")).map(String::as_str)
}

#[cfg(windows)]
const SPEAK: &str = "Add-Type -AssemblyName System.Speech; \
    $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
    if ($env:HOOKECHO_VOICE) { try { $s.SelectVoice($env:HOOKECHO_VOICE) } catch {} }; \
    $s.Volume = 100; $s.Speak($env:HOOKECHO_TEXT)";

/// Voices the user can choose from.
pub fn voices() -> Vec<String> {
    #[cfg(windows)]
    {
        let list = "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).GetInstalledVoices() | ForEach-Object { $_.VoiceInfo.Name }";
        let out = quiet("powershell").args(["-NoProfile", "-NonInteractive", "-Command", list]).output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        // espeak-ng's American and British voices, in deeper and lighter variants.
        ["en-us+m3", "en-us+m1", "en-us+m7", "en-us+f3", "en-gb+m3", "en-us"].map(String::from).to_vec()
    }
}

/// Lets the window stop the sound while it is playing.
#[derive(Clone, Default)]
pub struct Player {
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    pub problem: Arc<Mutex<Option<String>>>,
}

impl Player {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
        #[cfg(windows)]
        windows_sound::stop();
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn complain(&self, text: String) {
        *self.problem.lock().unwrap() = Some(text);
    }

    /// Start a program and wait, unless told to stop. False if it could not start.
    fn run(&self, mut command: Command) -> bool {
        let Ok(child) = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
        *self.child.lock().unwrap() = Some(child);
        loop {
            let done = match self.child.lock().unwrap().as_mut() {
                Some(c) => c.try_wait().map(|s| s.map(|s| s.success())),
                None => break true,
            };
            match done {
                Ok(Some(ok)) => break ok || self.stopped(),
                Ok(None) if !self.stopped() => std::thread::sleep(Duration::from_millis(60)),
                _ => {
                    if let Some(c) = self.child.lock().unwrap().as_mut() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    break true;
                }
            }
        }
    }

    fn play(&self, path: &PathBuf, seconds: f32) {
        #[cfg(windows)]
        {
            if !windows_sound::start(path) {
                return self.complain("Windows could not play the tone".into());
            }
            let began = Instant::now();
            while began.elapsed().as_secs_f32() < seconds && !self.stopped() {
                std::thread::sleep(Duration::from_millis(60));
            }
            windows_sound::stop();
        }
        #[cfg(not(windows))]
        {
            let _ = (seconds, Instant::now());
            // Whichever sound system this computer has.
            let ok = ["paplay", "pw-play", "aplay"].iter().any(|program| {
                let mut command = quiet(program);
                command.arg(path);
                self.run(command)
            });
            if !ok {
                self.complain("No sound could be played. Install pulseaudio-utils or alsa-utils.".into());
            }
        }
    }

    fn say(&self, text: &str, voice: &str) {
        #[cfg(windows)]
        {
            let mut command = quiet("powershell");
            command.args(["-NoProfile", "-NonInteractive", "-Command", SPEAK]);
            // Passed as data, never as part of the script.
            command.env("HOOKECHO_TEXT", text).env("HOOKECHO_VOICE", voice);
            if !self.run(command) {
                self.complain("Windows speech did not work".into());
            }
        }
        #[cfg(not(windows))]
        {
            let voice = if voice.is_empty() { "en-us+m3" } else { voice };
            let ok = ["espeak-ng", "espeak"].iter().any(|program| {
                let mut command = quiet(program);
                command.args(["-v", voice, "-s", "155", "-p", "40", "-a", "190", "--", text]);
                self.run(command)
            });
            if !ok {
                self.complain("No spoken warning: install it with  sudo apt install espeak-ng".into());
            }
        }
    }

    /// Tone, then the message twice, on its own thread.
    /// Opening sound, the message (twice, once in a test), then the closing beeps, on its own thread.
    pub fn alarm(&self, message: String, voice: String, test: bool) {
        self.stop.store(false, Ordering::SeqCst);
        let player = self.clone();
        std::thread::spawn(move || {
            let sound = |name: &str, (data, seconds): (Vec<u8>, f32)| {
                let path = std::env::temp_dir().join(format!("hookecho-{name}-{}.wav", std::process::id()));
                match std::fs::write(&path, data) {
                    Ok(()) => player.play(&path, seconds),
                    Err(e) => player.complain(format!("could not make the sound: {e}")),
                }
                let _ = std::fs::remove_file(&path);
            };
            sound("first", opening(test));
            #[cfg(windows)]
            let voice = pick_voice(&voices(), &voice).unwrap_or_default().to_string();
            for time in 0..(if test { 1 } else { 2 }) {
                if player.stopped() {
                    return;
                }
                if time > 0 {
                    std::thread::sleep(Duration::from_millis(700));
                }
                player.say(&message, &voice);
            }
            if !player.stopped() {
                std::thread::sleep(Duration::from_millis(400));
                sound("end", closing());
            }
        });
    }
}

#[cfg(windows)]
mod windows_sound {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: *const std::ffi::c_void, flags: u32) -> i32;
    }
    const ASYNC: u32 = 0x0001;
    const NO_DEFAULT: u32 = 0x0002;
    const FILENAME: u32 = 0x0002_0000;

    pub fn start(path: &std::path::Path) -> bool {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `wide` is a NUL-terminated string that outlives the call.
        unsafe { PlaySoundW(wide.as_ptr(), std::ptr::null(), ASYNC | NO_DEFAULT | FILENAME) != 0 }
    }

    pub fn stop() {
        // SAFETY: a null name stops whatever is playing.
        unsafe { PlaySoundW(std::ptr::null(), std::ptr::null(), 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strength of one frequency in the samples (Goertzel).
    fn strength(samples: &[f32], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0, 0.0);
        for (n, v) in samples.iter().enumerate() {
            let a = std::f32::consts::TAU * hz * n as f32 / RATE as f32;
            re += v * a.cos();
            im += v * a.sin();
        }
        (re * re + im * im).sqrt() / samples.len() as f32
    }

    #[test]
    fn the_two_sounds_have_their_parts() {
        let pcm = |(wav, seconds): (Vec<u8>, f32)| -> (Vec<f32>, f32) {
            assert_eq!(&wav[..4], b"RIFF");
            (wav[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect(), seconds)
        };
        let (first, first_seconds) = pcm(opening(false));
        let (short, short_seconds) = pcm(opening(true));
        let (end, end_seconds) = pcm(closing());
        assert!((first_seconds - 17.3).abs() < 0.2, "{first_seconds}");
        assert!((short_seconds - LONG_TONE_FROM).abs() < 0.01);
        assert!((end_seconds - 4.06).abs() < 0.1, "{end_seconds}");
        let part = |v: &[f32], from: f32, to: f32| v[(from * RATE as f32) as usize..(to * RATE as f32) as usize].to_vec();
        assert!(strength(&part(&first, 0.25, 0.45), 2080.0) > 0.05, "opening beeps");
        assert!(strength(&part(&first, 7.0, 15.0), 1050.0) > 0.15, "long tone");
        assert!(strength(&part(&end, 0.05, 0.25), 2080.0) > 0.05, "closing beeps");
        assert!(short.len() < first.len() && short.iter().chain(&end).all(|v| v.abs() <= 1.0));
    }

    #[test]
    fn tom_is_preferred_when_installed() {
        let list = ["Microsoft Zira Desktop", "Microsoft David Desktop", "VW Tom"].map(String::from);
        assert_eq!(pick_voice(&list, ""), Some("VW Tom"));
        assert_eq!(pick_voice(&list, "Microsoft Zira Desktop"), Some("Microsoft Zira Desktop"));
        assert_eq!(pick_voice(&list[..2], ""), Some("Microsoft David Desktop"));
        assert_eq!(pick_voice(&list[..1], ""), None);
    }
}
