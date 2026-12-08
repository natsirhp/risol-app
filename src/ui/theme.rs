//! Colours, fonts and look of the egui front end.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily};
use flowdraft::model::Color;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

/// Office-family accent (selection, active tab, key tips).
pub const ACCENT: Color32 = Color32::from_rgb(43, 87, 154);
/// 10 % accent fill (marquee).
pub const ACCENT_SOFT: Color32 = Color32::from_rgba_premultiplied(4, 9, 15, 26);
/// Secondary text and group captions.
pub const CAPTION: Color32 = Color32::from_rgb(107, 107, 107);
/// Hairlines between groups and under headers.
pub const HAIRLINE: Color32 = Color32::from_rgb(224, 224, 224);
/// The tab strip / pane background.
pub const STRIP: Color32 = Color32::from_rgb(243, 243, 243);
/// Ribbon body.
pub const RIBBON_BG: Color32 = Color32::WHITE;
pub const GLUE: Color32 = Color32::from_rgb(20, 160, 60);
/// The grey workspace around the drawing page.
pub const CANVAS_BG: Color32 = Color32::from_rgb(217, 217, 217);
pub const GRID_MINOR: Color32 = Color32::from_rgb(232, 232, 232);
pub const GRID_MAJOR: Color32 = Color32::from_rgb(220, 220, 220);
pub const PANEL_BG: Color32 = Color32::from_rgb(243, 243, 243);
/// Smart guide / dynamic grid hint lines.
pub const SMART: Color32 = Color32::from_rgb(214, 40, 160);

pub fn to_c32(c: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

pub fn from_c32(c: Color32) -> Color {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Color { r, g, b, a }
}

/// Font families offered in the ribbon, with their Windows font files
/// (regular, bold, italic, bold italic).
const SYSTEM_FONTS: [(&str, [&str; 4]); 4] = [
    ("Segoe UI", ["segoeui.ttf", "segoeuib.ttf", "segoeuii.ttf", "segoeuiz.ttf"]),
    ("Arial", ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"]),
    ("Times New Roman", ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"]),
    ("Consolas", ["consola.ttf", "consolab.ttf", "consolai.ttf", "consolaz.ttf"]),
];
const VARIANTS: [&str; 4] = ["r", "b", "i", "bi"];

static LOADED: OnceLock<HashSet<String>> = OnceLock::new();

fn font_dir() -> Option<std::path::PathBuf> {
    let windir = std::env::var("WINDIR").ok()?;
    let d = std::path::PathBuf::from(windir).join("Fonts");
    d.is_dir().then_some(d)
}

/// Register the system fonts that exist as named egui families
/// ("Arial|b" = Arial Bold ...). Missing fonts are simply not offered.
fn load_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    let fallback = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut loaded = HashSet::new();
    if let Some(dir) = font_dir() {
        for (family, files) in SYSTEM_FONTS {
            for (v, file) in VARIANTS.iter().zip(files) {
                let Ok(bytes) = std::fs::read(dir.join(file)) else { continue };
                let key = format!("{family}|{v}");
                defs.font_data.insert(key.clone(), Arc::new(FontData::from_owned(bytes)));
                let mut chain = vec![key.clone()];
                chain.extend(fallback.iter().cloned());
                defs.families.insert(FontFamily::Name(key.clone().into()), chain);
                loaded.insert(key);
            }
        }
    }
    // Interface text in Segoe UI when it is installed (Office look).
    if loaded.contains("Segoe UI|r") {
        if let Some(chain) = defs.families.get_mut(&FontFamily::Proportional) {
            chain.insert(0, "Segoe UI|r".to_string());
        }
    }
    ctx.set_fonts(defs);
    let _ = LOADED.set(loaded);
}

/// Font families that can be chosen (the built-in sans-serif is always there).
pub fn font_names() -> Vec<String> {
    let loaded = LOADED.get();
    let mut out = vec!["(Default)".to_string()];
    for (family, _) in SYSTEM_FONTS {
        if loaded.is_some_and(|l| l.contains(&format!("{family}|r"))) {
            out.push(family.to_string());
        }
    }
    out
}

/// The egui family for a style's font, plus whether italics must be
/// synthesised (no italic face available).
pub fn font_family(name: &str, bold: bool, italic: bool) -> (FontFamily, bool) {
    let Some(loaded) = LOADED.get() else { return (FontFamily::Proportional, italic) };
    let v = match (bold, italic) {
        (false, false) => "r",
        (true, false) => "b",
        (false, true) => "i",
        (true, true) => "bi",
    };
    let exact = format!("{name}|{v}");
    if loaded.contains(&exact) {
        return (FontFamily::Name(exact.into()), false);
    }
    let regular = format!("{name}|r");
    if loaded.contains(&regular) {
        return (FontFamily::Name(regular.into()), italic);
    }
    // Default font: use Segoe UI Bold for bold text if available.
    if bold {
        if let Some(k) = loaded.iter().find(|k| k.ends_with("|b") && k.starts_with("Segoe")) {
            return (FontFamily::Name(k.clone().into()), italic);
        }
    }
    (FontFamily::Proportional, italic)
}

pub fn apply(ctx: &egui::Context) {
    load_fonts(ctx);
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = PANEL_BG;
    visuals.selection.bg_fill = Color32::from_rgb(204, 228, 247);
    visuals.selection.stroke = stroke(1.0, ACCENT);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(229, 241, 251);
    visuals.widgets.hovered.bg_stroke = stroke(1.0, Color32::from_rgb(160, 200, 235));
    visuals.widgets.noninteractive.bg_stroke = stroke(1.0, HAIRLINE);
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(205, 222, 240);
    ctx.set_visuals(visuals);
    set_density(ctx, false);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}

/// Mouse or touch spacing (the Touch/Mouse mode button in the title strip).
pub fn set_density(ctx: &egui::Context, touch: bool) {
    ctx.style_mut(|s| {
        let k = if touch { 1.6 } else { 1.0 };
        s.spacing.item_spacing = egui::vec2(6.0, 5.0) * k;
        s.spacing.button_padding = egui::vec2(7.0, 3.0) * k;
        s.spacing.interact_size.y = 20.0 * k;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(12.0 * if touch { 1.15 } else { 1.0 }));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(12.0 * if touch { 1.15 } else { 1.0 }));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(10.0));
    });
}

/// `Stroke::new` with a typed width (float literals are otherwise ambiguous).
pub fn stroke(width: f32, color: Color32) -> egui::Stroke {
    egui::Stroke::new(width, color)
}
