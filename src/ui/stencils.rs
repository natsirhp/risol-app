//! GUI side of the stencil library: the loaded library, its folder, and a
//! cache of rasterised symbols as egui textures.

use eframe::egui::{self, emath::Rot2, pos2, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Vec2 as EVec2};
use flowdraft::blocklook::BodyFill;
use flowdraft::geometry::Vec2;
use flowdraft::model::{Color, Style};
use flowdraft::stencil::{rasterize, symbol_line_style, StencilDef, StencilLibrary};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Hash, PartialEq, Eq, Clone)]
struct Key {
    id: String,
    stroke: [u8; 4],
    width_q: u32,
    dashed: u8,
    w_px: u32,
    h_px: u32,
    /// Body fill of a block symbol: colours of the two gradient stops (the second equals the first for a flat fill).
    fill: Option<[u8; 6]>,
}

pub struct Stencils {
    pub lib: StencilLibrary,
    pub dir: Option<PathBuf>,
    pub warnings: Vec<String>,
    pub search: String,
    textures: HashMap<Key, TextureHandle>,
    thumbs: HashMap<String, TextureHandle>,
    pictures: HashMap<u64, Option<TextureHandle>>,
}

/// Largest texture side used for one symbol.
const MAX_PX: f32 = 1400.0;

impl Stencils {
    pub fn load(dir: Option<PathBuf>) -> Self {
        let mut s = Self {
            lib: StencilLibrary::default(),
            dir,
            warnings: Vec::new(),
            search: String::new(),
            textures: HashMap::new(),
            thumbs: HashMap::new(),
            pictures: HashMap::new(),
        };
        s.reload();
        s
    }

    /// Re-read the stencil folder (Stencils > Reload).
    pub fn reload(&mut self) {
        self.textures.clear();
        self.thumbs.clear();
        match &self.dir {
            Some(d) => {
                let report = StencilLibrary::load_dir(d);
                for w in &report.warnings {
                    eprintln!("stencils: {w}");
                }
                let risol = self.lib.risol_view;
                self.lib = report.library;
                self.lib.risol_view = risol;
                self.warnings = report.warnings;
            }
            None => {
                self.lib = StencilLibrary::default();
                self.warnings = vec!["No stencil folder found. Use Stencils > Choose stencil folder.".into()];
            }
        }
    }

    pub fn status(&self) -> String {
        let dir = self.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "(none)".into());
        let mut s = format!("{} stencils from {dir}", self.lib.stencils.len());
        if !self.warnings.is_empty() {
            s.push_str(&format!(", {} file(s) skipped", self.warnings.len()));
        }
        s
    }

    /// Texture of `def` stretched to `size` page units at `px_per_unit`
    /// pixels, recoloured with `style`. Returns the texture and the padding
    /// (fraction of the box per side) the texture includes.
    pub fn texture(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        style: &Style,
        size: Vec2,
        px_per_unit: f32,
        fill: Option<BodyFill>,
    ) -> Option<(egui::TextureId, Vec2)> {
        let def = self.lib.get(id)?;
        let mut style = style.clone();
        style.line_style = symbol_line_style(style.line_style);
        // Quantise the pixel scale to quarter-octaves to limit re-rendering while zooming.
        let q = 2f32.powf((px_per_unit.max(0.05).log2() * 4.0).ceil() / 4.0);
        let probe = def.svg_document(1, 1, &style, size);
        let full = EVec2::new(size.x * (1.0 + 2.0 * probe.pad.x), size.y * (1.0 + 2.0 * probe.pad.y)) * q;
        let k = (MAX_PX / full.x.max(full.y)).min(1.0);
        let (w_px, h_px) = ((full.x * k).ceil().max(2.0) as u32, (full.y * k).ceil().max(2.0) as u32);
        let key = Key {
            id: def.id.clone(),
            stroke: [style.stroke.r, style.stroke.g, style.stroke.b, style.stroke.a],
            width_q: (style.stroke_width * 20.0).round() as u32,
            dashed: style.line_style as u8,
            w_px,
            h_px,
            fill: fill.map(|f| {
                let b = f.bottom.unwrap_or(f.top);
                [f.top.r, f.top.g, f.top.b, b.r, b.g, b.b]
            }),
        };
        if let Some(t) = self.textures.get(&key) {
            return Some((t.id(), probe.pad));
        }
        if self.textures.len() > 400 {
            self.textures.clear();
        }
        let r = def.svg_document_filled(w_px, h_px, &style, size, fill.as_ref());
        let px = rasterize(&r.svg, w_px, h_px)?;
        let img = ColorImage::from_rgba_premultiplied([w_px as usize, h_px as usize], &px);
        let tex = ctx.load_texture(format!("stencil-{}", def.id), img, TextureOptions::LINEAR);
        let id = tex.id();
        self.textures.insert(key, tex);
        Some((id, r.pad))
    }

    /// Library-panel thumbnail of a symbol (dark lines, fitted to a square).
    pub fn thumbnail(&mut self, ctx: &egui::Context, def: &StencilDef) -> Option<egui::TextureId> {
        if let Some(t) = self.thumbs.get(&def.id) {
            return Some(t.id());
        }
        let side = 56.0;
        let k = side / def.default_size.x.max(def.default_size.y);
        let size = def.default_size * k;
        let style = Style { stroke: Color::rgb(30, 34, 40), stroke_width: 1.6, ..Style::default() };
        let r = def.svg_document(1, 1, &style, size);
        let w = (size.x * (1.0 + 2.0 * r.pad.x) * 2.0).ceil() as u32;
        let h = (size.y * (1.0 + 2.0 * r.pad.y) * 2.0).ceil() as u32;
        let r = def.svg_document(w, h, &style, size);
        let px = rasterize(&r.svg, w, h)?;
        let tex = ctx.load_texture(format!("thumb-{}", def.id), ColorImage::from_rgba_premultiplied([w as usize, h as usize], &px), TextureOptions::LINEAR);
        let id = tex.id();
        self.thumbs.insert(def.id.clone(), tex);
        Some(id)
    }
}

/// A textured quad of `box_size` screen pixels (plus padding) centred on
/// `center`, rotated by `angle`.
pub fn textured_quad(tex: egui::TextureId, center: Pos2, box_size: EVec2, pad: Vec2, angle: f32, tint: Color32) -> egui::Shape {
    let size = EVec2::new(box_size.x * (1.0 + 2.0 * pad.x), box_size.y * (1.0 + 2.0 * pad.y));
    let mut mesh = egui::Mesh::with_texture(tex);
    mesh.add_rect_with_uv(Rect::from_center_size(center, size), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
    if angle != 0.0 {
        mesh.rotate(Rot2::from_angle(angle), center);
    }
    egui::Shape::mesh(mesh)
}

impl Stencils {
    /// Texture of a picture shape's base64 PNG (decoded once, cached).
    pub fn picture(&mut self, ctx: &egui::Context, b64: &str) -> Option<egui::TextureId> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        b64.hash(&mut h);
        let key = h.finish();
        let entry = self.pictures.entry(key).or_insert_with(|| {
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
            let pm = resvg::tiny_skia::Pixmap::decode_png(&bytes).ok()?;
            let img = ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data());
            Some(ctx.load_texture(format!("picture-{key}"), img, TextureOptions::LINEAR))
        });
        entry.as_ref().map(|t| t.id())
    }
}