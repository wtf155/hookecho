//! An on/off switch, like on a phone: a rounded track with a knob that slides.

use eframe::egui::{self, Response, Sense, Ui, Widget};

pub struct Switch<'a> {
    on: &'a mut bool,
    label: &'a str,
}

/// A switch with its label on the left; the whole row can be clicked.
pub fn switch<'a>(on: &'a mut bool, label: &'a str) -> Switch<'a> {
    Switch { on, label }
}

impl Widget for Switch<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let height = ui.spacing().interact_size.y;
        let track = egui::vec2(2.0 * height * 0.9, height * 0.9);
        let text = egui::WidgetText::from(self.label).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
        let gap = 16.0;
        let width = (text.size().x + gap + track.x).max(ui.available_width().min(240.0));
        let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
        if response.clicked() {
            *self.on = !*self.on;
            response.mark_changed();
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *self.on, self.label));
        if ui.is_rect_visible(rect) {
            let visuals = ui.style().interact_selectable(&response, *self.on);
            ui.painter().galley(egui::pos2(rect.left(), rect.center().y - text.size().y / 2.0), text, visuals.text_color());
            // Slides smoothly between off and on.
            let how_on = ui.ctx().animate_bool_responsive(response.id, *self.on);
            let track_rect = egui::Rect::from_center_size(egui::pos2(rect.right() - track.x / 2.0, rect.center().y), track);
            let radius = track.y / 2.0;
            let fill = if *self.on { ui.visuals().selection.bg_fill } else { ui.visuals().widgets.inactive.bg_fill };
            ui.painter().rect(track_rect, radius, fill, visuals.bg_stroke, egui::StrokeKind::Inside);
            let x = egui::lerp((track_rect.left() + radius)..=(track_rect.right() - radius), how_on);
            ui.painter().circle(egui::pos2(x, track_rect.center().y), radius * 0.78, visuals.fg_stroke.color, egui::Stroke::NONE);
        }
        response
    }
}
