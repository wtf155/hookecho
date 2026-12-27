//! Keeps the slow 3D work (building the storm and drawing it) off the window's thread,
//! so the program stays responsive. The last finished picture is shown meanwhile.

use crate::radar::{Kind, Storm, Volume};
use crate::volume3d::{self, Grid, Look, Orbit};
use eframe::egui;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

/// What the grid was built from: generation, frame, product, motion, centre, half-width, smoothing.
pub type Key = (u64, usize, Kind, Storm, (f64, f64), u32, bool);
pub type Floor = Arc<Vec<[u8; 3]>>;

#[derive(Clone, Copy, PartialEq)]
pub struct View {
    pub orbit: Orbit,
    pub size: [usize; 2],
    pub look: Look,
}

/// A finished picture together with exactly what it shows, so lines drawn on top match it.
pub struct Picture {
    pub view: View,
    pub key: Key,
    pub grid: Arc<Grid>,
    floor_id: u64,
    pub texture: egui::TextureHandle,
}

#[derive(Default)]
pub struct Stage {
    grid: Option<(Key, Arc<Grid>)>,
    building: Option<(Key, Receiver<Grid>)>,
    pub floor: Floor,
    pub floor_id: u64,
    drawing: Option<(Picture, Receiver<Vec<u8>>)>,
    pub picture: Option<Picture>,
}

impl Stage {
    /// Ask for this view. Returns true while something newer is still on the way.
    pub fn want(&mut self, ctx: &egui::Context, vol: &Arc<Volume>, key: Key, view: View) -> bool {
        // Finished work first.
        if let Some(grid) = self.building.as_ref().and_then(|b| b.1.try_recv().ok()) {
            if let Some((built, _)) = self.building.take() {
                self.grid = Some((built, Arc::new(grid)));
            }
        }
        if let Some(rgba) = self.drawing.as_ref().and_then(|d| d.1.try_recv().ok()) {
            if let Some((mut picture, _)) = self.drawing.take() {
                picture.texture.set(egui::ColorImage::from_rgba_premultiplied(picture.view.size, &rgba), egui::TextureOptions::LINEAR);
                self.picture = Some(picture);
            }
        }

        if self.grid.as_ref().is_none_or(|g| g.0 != key) && self.building.is_none() {
            let (tx, rx) = mpsc::channel();
            let (vol, ctx) = (vol.clone(), ctx.clone());
            let (_, _, kind, storm, centre, half, smooth) = key;
            std::thread::spawn(move || {
                let _ = tx.send(volume3d::build(&vol, kind, storm, smooth, centre, half as f64));
                ctx.request_repaint();
            });
            self.building = Some((key, rx));
        }

        let Some((built, grid)) = &self.grid else { return true };
        let shown = self.picture.as_ref().is_some_and(|p| p.view == view && p.key == *built && p.floor_id == self.floor_id);
        if !shown && self.drawing.is_none() {
            let (tx, rx) = mpsc::channel();
            let (grid, floor, ctx2) = (grid.clone(), self.floor.clone(), ctx.clone());
            // A fresh texture each time, so the one on screen is not overwritten early.
            let blank = egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT);
            let texture = ctx.load_texture("volume", blank, egui::TextureOptions::LINEAR);
            let picture = Picture { view, key: *built, grid: grid.clone(), floor_id: self.floor_id, texture };
            std::thread::spawn(move || {
                let _ = tx.send(grid.render(&floor, view.orbit, view.size[0], view.size[1], view.look));
                ctx2.request_repaint();
            });
            self.drawing = Some((picture, rx));
        }
        *built != key || !shown
    }

    pub fn set_floor(&mut self, floor: Vec<[u8; 3]>) {
        self.floor = Arc::new(floor);
        self.floor_id += 1;
    }

    /// The grid's real half-width in km, once there is one.
    pub fn grid(&self) -> Option<&Arc<Grid>> {
        self.grid.as_ref().map(|g| &g.1)
    }
}
