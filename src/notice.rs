//! The notice shown the first time HookEcho is opened (and again when its wording changes),
//! so everyone knows what it can and cannot do before relying on it.

use eframe::egui::{self, Color32, RichText};

/// Raise this when the notice changes in a way people should read again.
const VERSION: &str = "1";

fn file() -> std::path::PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("hookecho/accepted.txt")
}

pub fn accepted() -> bool {
    std::fs::read_to_string(file()).is_ok_and(|t| t.trim() == VERSION)
}

fn accept() {
    let path = file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, VERSION);
}

pub const POINTS: [&str; 5] = [
    "HookEcho is NOT an official warning service. It can be wrong, late, or stop working (bugs, no internet, a sleeping computer, muted sound).",
    "Always keep Wireless Emergency Alerts on your phone or use a NOAA Weather Radio, and follow local officials. Never wait for HookEcho.",
    "Rotation, hail, storm motion and 3D views are automated estimates. They can miss real dangers or show ones that are not there.",
    "Do not play HookEcho's alarm sounds on streams, radio, TV or videos.",
    "HookEcho is free and provided as-is, with no warranty. It collects no personal data; see PRIVACY.md and DISCLAIMER.md.",
];

/// Draws the notice over everything until it is accepted. Returns true while it is showing.
pub fn show(ctx: &egui::Context, open: &mut bool) -> bool {
    if !*open {
        return false;
    }
    // Dim and block the program behind it.
    egui::Area::new(egui::Id::unique("notice-shade")).order(egui::Order::Foreground).fixed_pos(egui::Pos2::ZERO).show(ctx, |ui| {
        let screen = ctx.content_rect();
        ui.allocate_rect(screen, egui::Sense::click_and_drag());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(190));
    });
    egui::Window::new("Before you use HookEcho")
        .order(egui::Order::Tooltip)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.label(RichText::new("Please read this once.").strong());
            ui.add_space(6.0);
            for point in POINTS {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("•").strong());
                    ui.label(point);
                });
                ui.add_space(2.0);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("I understand").strong()).clicked() {
                    accept();
                    *open = false;
                }
                if ui.button("Quit").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn notice_says_the_important_things() {
        let all = super::POINTS.join(" ");
        for must in ["NOT an official warning service", "Wireless Emergency Alerts", "no warranty", "PRIVACY.md"] {
            assert!(all.contains(must), "{must}");
        }
    }
}
