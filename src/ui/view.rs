//! Pan/zoom transform between page coordinates and screen pixels.

use eframe::egui::{vec2, Pos2, Rect, Vec2};
use flowdraft::geometry::{self, Point};

pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 8.0;

#[derive(Clone, Debug)]
pub struct View {
    /// Screen offset of the page origin from the canvas' top-left corner.
    pub pan: Vec2,
    pub zoom: f32,
    /// The canvas area on screen (updated every frame).
    pub rect: Rect,
}

impl Default for View {
    fn default() -> Self {
        Self { pan: vec2(40.0, 40.0), zoom: 1.0, rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)) }
    }
}

impl View {
    pub fn to_screen(&self, p: Point) -> Pos2 {
        self.rect.min + self.pan + vec2(p.x, p.y) * self.zoom
    }

    pub fn to_world(&self, s: Pos2) -> Point {
        let v = (s - self.rect.min - self.pan) / self.zoom;
        Point::new(v.x, v.y)
    }

    /// Convert a screen distance to page units.
    pub fn px(&self, screen: f32) -> f32 {
        screen / self.zoom
    }

    /// Zoom by `factor`, keeping the page point under `anchor` still.
    pub fn zoom_at(&mut self, anchor: Pos2, factor: f32) {
        let world = self.to_world(anchor);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.pan = anchor - self.rect.min - vec2(world.x, world.y) * self.zoom;
    }

    pub fn set_zoom_centered(&mut self, zoom: f32) {
        let c = self.rect.center();
        self.zoom_at(c, zoom / self.zoom);
    }

    /// Fit `bounds` (page units) into the canvas with some margin.
    pub fn fit(&mut self, bounds: geometry::Rect) {
        let margin = 40.0;
        let avail = (self.rect.size() - vec2(margin * 2.0, margin * 2.0)).max(vec2(50.0, 50.0));
        let zx = avail.x / bounds.width().max(1.0);
        let zy = avail.y / bounds.height().max(1.0);
        self.zoom = zx.min(zy).clamp(MIN_ZOOM, 2.0);
        let c = bounds.center();
        self.pan = self.rect.size() * 0.5 - vec2(c.x, c.y) * self.zoom;
    }

    /// Visible page area.
    pub fn visible_world(&self) -> geometry::Rect {
        geometry::Rect::from_min_max(self.to_world(self.rect.min), self.to_world(self.rect.max))
    }
}
