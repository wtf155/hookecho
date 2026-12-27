//! The warning alarm. It runs as its own small program (`hookecho --alarm`) so it works
//! whether the main window is minimised, closed, or was never opened.

use crate::{desktop, sound};
use eframe::egui::{self, Color32, RichText};
use serde_json::{Value, json};
use std::io::{Read, Write};

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub title: String,
    pub places: Vec<String>,
    /// Local time, already written out, or empty.
    pub until: String,
    pub instruction: String,
    /// When it ends, as Unix seconds; 0 if unknown.
    pub ends: i64,
    /// 3 emergency, 2 considerable or destructive, 1 observed tornado, 0 ordinary.
    pub level: u8,
}

/// Background and bright colour for a warning, by kind and severity.
pub fn palette(title: &str, level: u8) -> (Color32, Color32) {
    let t = title.to_lowercase();
    if t.contains("emergency") || level >= 3 {
        (Color32::from_rgb(110, 0, 80), Color32::from_rgb(255, 80, 220))
    } else if t.contains("watch") {
        (Color32::from_rgb(105, 80, 0), Color32::from_rgb(255, 210, 70))
    } else if t.contains("tornado") {
        (Color32::from_rgb(150, 0, 0), Color32::from_rgb(255, 90, 80))
    } else if t.contains("flood") {
        (Color32::from_rgb(0, 80, 60), Color32::from_rgb(60, 230, 170))
    } else {
        (Color32::from_rgb(160, 70, 0), Color32::from_rgb(255, 170, 60))
    }
}

/// "12 min left", "ended", or nothing if the end is unknown.
pub fn remaining(ends: i64) -> String {
    if ends == 0 {
        return String::new();
    }
    let left = ends - chrono::Utc::now().timestamp();
    match left {
        l if l <= 0 => "ended".into(),
        l if l < 90 => format!("{l} s left"),
        l if l < 7200 => format!("{} min left", (l + 30) / 60),
        l => format!("{} h left", l / 3600),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Alarm {
    pub items: Vec<Item>,
    pub test: bool,
    pub minimize: bool,
    pub voice: String,
}

impl Alarm {
    pub fn test(minimize: bool, voice: String) -> Self {
        let item = Item {
            title: "Tornado Warning".into(),
            places: vec!["your location".into()],
            until: String::new(),
            instruction: "In a real warning, take shelter now in a basement or an inside room on the lowest floor.".into(),
            ends: chrono::Utc::now().timestamp() + 1800,
            level: 0,
        };
        Alarm { items: vec![item], test: true, minimize, voice }
    }

    /// What the voice reads out.
    pub fn spoken(&self) -> String {
        let mut text = String::new();
        if self.test {
            text.push_str("This is only a test of the Hook Echo alarm. There is no emergency. ");
        }
        for item in &self.items {
            let until = if item.until.is_empty() { String::new() } else { format!(", until {}", item.until) };
            let instruction: String = item.instruction.chars().take(500).collect();
            text.push_str(&format!(
                "The National Weather Service has issued a {} for {}{until}. {instruction} ",
                item.title.to_lowercase(),
                item.places.join(" and "),
            ));
        }
        if self.test {
            text.push_str("That was only a test.");
        }
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn to_json(&self) -> String {
        let items: Vec<Value> = self
            .items
            .iter()
            .map(|i| json!({"title": i.title, "places": i.places, "until": i.until, "instruction": i.instruction, "ends": i.ends, "level": i.level}))
            .collect();
        json!({"items": items, "test": self.test, "minimize": self.minimize, "voice": self.voice}).to_string()
    }

    fn from_json(text: &str) -> Option<Alarm> {
        let v: Value = serde_json::from_str(text).ok()?;
        let string = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let items: Vec<Item> = v["items"]
            .as_array()?
            .iter()
            .map(|i| Item {
                title: string(&i["title"]),
                places: i["places"].as_array().into_iter().flatten().map(string).collect(),
                until: string(&i["until"]),
                instruction: string(&i["instruction"]),
                ends: i["ends"].as_i64().unwrap_or(0),
                level: i["level"].as_u64().unwrap_or(0).min(3) as u8,
            })
            .collect();
        (!items.is_empty()).then(|| Alarm {
            items,
            test: v["test"].as_bool().unwrap_or(false),
            minimize: v["minimize"].as_bool().unwrap_or(false),
            voice: string(&v["voice"]),
        })
    }
}

/// Raise the alarm in a new process.
pub fn start(alarm: &Alarm) -> Result<(), String> {
    let mut child = desktop::start_self("--alarm")?;
    let sent = child.stdin.take().ok_or("no pipe")?.write_all(alarm.to_json().as_bytes()).map_err(|e| e.to_string());
    // Collect it when it ends, so no dead process is left behind.
    std::thread::spawn(move || child.wait());
    sent
}

struct Screen {
    alarm: Alarm,
    player: sound::Player,
    note: Option<String>,
    silent: bool,
    fullscreen: bool,
    /// The coloured detail cards instead of the black alert page.
    details: bool,
}

impl Screen {
    fn play(&self) {
        self.player.alarm(self.alarm.spoken(), self.alarm.voice.clone(), self.alarm.test);
    }

    fn mute(&mut self) {
        if self.silent {
            self.play();
        } else {
            self.player.stop();
        }
        self.silent = !self.silent;
    }

    fn replay(&mut self) {
        self.player.stop();
        self.silent = false;
        self.play();
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!on));
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        if !on {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(960.0, 640.0)));
        }
    }

    fn close(&self, ctx: &egui::Context) {
        self.player.stop();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// The corner icon: the menu for everything the page itself leaves out.
    fn menu(&mut self, ctx: &egui::Context, h: f32) {
        egui::Area::new(egui::Id::unique("alert-menu")).order(egui::Order::Foreground).anchor(egui::Align2::RIGHT_TOP, egui::vec2(-14.0, 14.0)).show(ctx, |ui| {
            let icon = RichText::new("\u{2630}").size(h * 0.05).color(Color32::from_gray(190));
            ui.menu_button(icon, |ui| {
                ui.set_min_width(190.0);
                let full = if self.fullscreen { "Leave full screen  (F)" } else { "Full screen  (F)" };
                if ui.button(full).clicked() {
                    self.set_fullscreen(ctx, !self.fullscreen);
                    ui.close();
                }
                let view = if self.details { "Show alert screen  (D)" } else { "Show details  (D)" };
                if ui.button(view).clicked() {
                    self.details = !self.details;
                    ui.close();
                }
                ui.separator();
                if ui.button(if self.silent { "Play sound  (Space)" } else { "Mute  (Space)" }).clicked() {
                    self.mute();
                    ui.close();
                }
                if ui.button("Replay  (R)").clicked() {
                    self.replay();
                    ui.close();
                }
                ui.separator();
                if ui.button("Close alert  (Esc)").clicked() {
                    self.close(ctx);
                }
            });
        });
    }
}

/// "TORNADO WARNING" or "tornado warning" -> "Tornado Warning".
fn nice(title: &str) -> String {
    title
        .split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl eframe::App for Screen {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let key = |k| ctx.input(|i| i.key_pressed(k));
        if key(egui::Key::Escape) {
            self.close(&ctx);
        }
        if key(egui::Key::Space) {
            self.mute();
        }
        if key(egui::Key::R) {
            self.replay();
        }
        if key(egui::Key::D) {
            self.details = !self.details;
        }
        if key(egui::Key::F) {
            self.set_fullscreen(&ctx, !self.fullscreen);
        }
        let h = ctx.content_rect().height().max(300.0);
        if self.details {
            self.details_page(ui, h);
        } else {
            self.alert_page(ui, h);
        }
        self.menu(&ctx, h);
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

impl Screen {
    /// With several warnings, each shows in turn.
    fn current(&self, ctx: &egui::Context) -> usize {
        let count = self.alarm.items.len();
        if count > 1 { (ctx.input(|i| i.time) / 7.0) as usize % count } else { 0 }
    }

    fn footer(&self, ui: &mut egui::Ui, h: f32, shown: usize) {
        let dim = Color32::from_gray(120);
        let mut hint = "Menu at top right     Esc: close     Space: mute     R: replay".to_string();
        if self.alarm.items.len() > 1 {
            hint = format!("Warning {} of {}     {hint}", shown + 1, self.alarm.items.len());
        }
        let small = |text: String| RichText::new(text).monospace().size(h * 0.022).color(dim);
        ui.label(small(hint));
        for text in [self.note.clone(), self.player.problem.lock().unwrap().clone()].into_iter().flatten() {
            ui.label(small(text));
        }
    }

    /// The black alert page.
    fn alert_page(&self, ui: &mut egui::Ui, h: f32) {
        let shown = self.current(ui.ctx());
        let item = &self.alarm.items[shown];
        let mono = |text: String, size: f32, color: Color32| RichText::new(text).monospace().size(size * h).color(color);
        let white = Color32::WHITE;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(h * 0.04)).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(h * 0.06);
                ui.label(mono("EMERGENCY ALERT SYSTEM".into(), 0.055, white).strong());
                if self.alarm.test {
                    ui.add_space(h * 0.01);
                    ui.label(mono("THIS IS ONLY A TEST - THERE IS NO EMERGENCY".into(), 0.034, Color32::from_rgb(255, 220, 90)));
                }
                ui.add_space(h * 0.10);
                ui.label(mono("National Weather Service".into(), 0.058, white));
                ui.add_space(h * 0.05);
                ui.label(mono("Issued a".into(), 0.058, white));
                ui.add_space(h * 0.05);
                ui.label(mono(nice(&item.title), 0.058, white));
                ui.add_space(h * 0.07);
                ui.label(mono(format!("for {}", item.places.join(", ")), 0.042, white));
                let left = remaining(item.ends);
                if !item.until.is_empty() {
                    let extra = if left.is_empty() { String::new() } else { format!("  ({left})") };
                    ui.add_space(h * 0.015);
                    ui.label(mono(format!("until {}{extra}", item.until), 0.042, white));
                }
                if !item.instruction.is_empty() {
                    ui.add_space(h * 0.05);
                    let text: String = item.instruction.chars().take(320).collect();
                    ui.add(egui::Label::new(mono(text, 0.030, Color32::from_gray(210))).wrap());
                }
            });
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| self.footer(ui, h, shown));
        });
    }

    /// The detail page: every warning at once, coloured by severity.
    fn details_page(&self, ui: &mut egui::Ui, h: f32) {
        let worst = self.alarm.items.iter().max_by_key(|i| i.level);
        let base = if self.alarm.test {
            Color32::from_rgb(60, 55, 20)
        } else {
            worst.map_or(Color32::from_rgb(150, 0, 0), |i| palette(&i.title, i.level).0)
        };
        let white = |text: String, size: f32| RichText::new(text).size(size * h).color(Color32::WHITE);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(base).inner_margin(h * 0.03)).show(ui, |ui| {
            ui.add_space(h * 0.04);
            if self.alarm.test {
                ui.label(RichText::new("TEST ONLY  -  there is no emergency").size(h * 0.035).strong().color(Color32::from_rgb(255, 230, 120)));
            }
            egui::ScrollArea::vertical().max_height(ui.available_height() - h * 0.08).auto_shrink([false, false]).show(ui, |ui| {
                for item in &self.alarm.items {
                    let accent = palette(&item.title, item.level).1;
                    egui::Frame::new()
                        .fill(Color32::from_black_alpha(90))
                        .stroke(egui::Stroke::new(2.0, accent))
                        .corner_radius(8.0)
                        .inner_margin(14.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("\u{26a0}").size(h * 0.07).color(accent));
                                ui.vertical(|ui| {
                                    ui.label(white(item.title.to_uppercase(), 0.06).strong());
                                    ui.label(RichText::new(format!("for {}", item.places.join(", "))).size(h * 0.035).color(accent));
                                });
                            });
                            let left = remaining(item.ends);
                            if !item.until.is_empty() || !left.is_empty() {
                                let until = if item.until.is_empty() { String::new() } else { format!("until {}", item.until) };
                                let join = if until.is_empty() || left.is_empty() { "" } else { "  -  " };
                                ui.label(white(format!("{until}{join}{left}"), 0.032).strong());
                            }
                            if !item.instruction.is_empty() {
                                ui.add_space(8.0);
                                ui.label(white(item.instruction.clone(), 0.03));
                            }
                        });
                    ui.add_space(10.0);
                }
            });
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| self.footer(ui, h, self.current(ui.ctx())));
        });
    }
}

pub fn show(alarm: Alarm) -> Result<(), String> {
    // Before our own window exists, so it stays up.
    let note = alarm.minimize.then(|| desktop::minimize_all().err()).flatten();
    if alarm.minimize {
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    // A bare full-screen page, no window frame.
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 640.0])
            .with_fullscreen(true)
            .with_decorations(false)
            .with_always_on_top()
            .with_active(true),
        ..Default::default()
    };
    let screen = Screen { alarm, player: Default::default(), note, silent: false, fullscreen: true, details: false };
    screen.play();
    let player = screen.player.clone();
    let shown = eframe::run_native("HookEcho WARNING", options, Box::new(|_| Ok(Box::new(screen))));
    if shown.is_err() {
        // No window could be opened: still give the sound a chance to finish.
        std::thread::sleep(std::time::Duration::from_secs(40));
    }
    player.stop();
    shown.map_err(|e| e.to_string())
}

/// `hookecho --alarm`: the details arrive on standard input.
pub fn run_from_stdin() -> Result<(), String> {
    let mut text = String::new();
    std::io::stdin().take(100_000).read_to_string(&mut text).map_err(|e| e.to_string())?;
    show(Alarm::from_json(&text).ok_or("no warning was given")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_survive_the_trip_and_tests_say_so() {
        let mut alarm = Alarm::test(true, "VW Tom".into());
        assert_eq!(Alarm::from_json(&alarm.to_json()), Some(alarm.clone()));
        assert!(alarm.spoken().starts_with("This is only a test"));
        assert!(alarm.spoken().ends_with("That was only a test."));
        alarm.test = false;
        alarm.items[0].until = "8:15 PM".into();
        let spoken = alarm.spoken();
        assert!(spoken.starts_with("The National Weather Service has issued a tornado warning for your location, until 8:15 PM."), "{spoken}");
        assert!(!spoken.contains("test"));
        assert_eq!(Alarm::from_json("{\"items\":[]}"), None);
    }
}
