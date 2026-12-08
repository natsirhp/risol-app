//! Galleries with live preview: quick shape styles, fill/line/effects
//! swatches and design themes + variants. Hovering sets a preview that the
//! canvas draws without touching the document; clicking commits through the
//! normal (undoable) editor calls.

use flowdraft::model::{Color, LineStyle, Shape, ShapeKind, Style};

/// What the canvas should show instead of the real style this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum StylePreview {
    Fill(Color),
    Line(Color),
    TextColor(Color),
    Weight(f32),
    Pattern(LineStyle),
    Shadow(bool),
    /// Quick style index into [`QUICK_STYLES`].
    Quick(usize),
    /// Theme index, variant index (applies to the whole page).
    Theme(usize, usize),
}

/// Kinds of things a style is applied to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Basic,
    Stencil,
    TextBox,
    Connector,
}

pub fn target_of(s: &Shape) -> Target {
    match s.kind {
        ShapeKind::Stencil(_) => Target::Stencil,
        ShapeKind::TextBox => Target::TextBox,
        _ => Target::Basic,
    }
}

/// Quick shape styles: (name, fill, line, text, width).
pub const QUICK_STYLES: [(&str, Color, Color, Color, f32); 6] = [
    ("Subtle", Color::rgb(222, 235, 250), Color::rgb(46, 84, 130), Color::rgb(20, 24, 32), 1.5),
    ("Outline", Color::rgb(255, 255, 255), Color::rgb(40, 40, 40), Color::rgb(20, 20, 20), 1.5),
    ("Strong", Color::rgb(43, 87, 154), Color::rgb(28, 58, 104), Color::rgb(255, 255, 255), 1.5),
    ("Warm", Color::rgb(252, 228, 214), Color::rgb(197, 90, 17), Color::rgb(60, 30, 10), 1.5),
    ("Fresh", Color::rgb(226, 239, 218), Color::rgb(84, 130, 53), Color::rgb(30, 50, 20), 1.5),
    ("Bold line", Color::rgb(255, 255, 255), Color::rgb(0, 0, 0), Color::rgb(0, 0, 0), 3.0),
];

/// Design themes: (name, fill, line, text, font family).
pub const THEMES: [(&str, Color, Color, Color, &str); 8] = [
    ("Plain", Color::rgb(255, 255, 255), Color::rgb(0, 0, 0), Color::rgb(0, 0, 0), ""),
    ("Blueprint", Color::rgb(222, 235, 250), Color::rgb(46, 84, 130), Color::rgb(20, 24, 32), "Segoe UI"),
    ("Slate", Color::rgb(231, 230, 230), Color::rgb(68, 84, 106), Color::rgb(38, 38, 38), "Segoe UI"),
    ("Sand", Color::rgb(251, 240, 219), Color::rgb(150, 110, 40), Color::rgb(60, 45, 20), "Times New Roman"),
    ("Mint", Color::rgb(226, 239, 218), Color::rgb(84, 130, 53), Color::rgb(30, 50, 20), "Arial"),
    ("Ember", Color::rgb(252, 228, 214), Color::rgb(197, 90, 17), Color::rgb(70, 30, 10), "Arial"),
    ("Graphite", Color::rgb(64, 64, 64), Color::rgb(20, 20, 20), Color::rgb(255, 255, 255), "Segoe UI"),
    ("Ocean", Color::rgb(221, 235, 247), Color::rgb(31, 78, 121), Color::rgb(16, 40, 64), "Consolas"),
];

/// Variants: (name, line width, keep fill).
pub const VARIANTS: [(&str, f32, bool); 4] = [("Standard", 1.5, true), ("Bold lines", 2.5, true), ("Outline", 1.5, false), ("Fine", 0.75, true)];

/// Office-style colour palette: base colours (each shown with tints).
pub const PALETTE: [Color; 10] = [
    Color::rgb(255, 255, 255),
    Color::rgb(0, 0, 0),
    Color::rgb(231, 230, 230),
    Color::rgb(68, 84, 106),
    Color::rgb(43, 87, 154),
    Color::rgb(237, 125, 49),
    Color::rgb(165, 165, 165),
    Color::rgb(255, 192, 0),
    Color::rgb(91, 155, 213),
    Color::rgb(112, 173, 71),
];

/// A lighter (t > 0) or darker (t < 0) version of a colour.
pub fn tint(c: Color, t: f32) -> Color {
    let f = |v: u8| -> u8 {
        let v = v as f32;
        let out = if t >= 0.0 { v + (255.0 - v) * t } else { v * (1.0 + t) };
        out.round().clamp(0.0, 255.0) as u8
    };
    Color::rgba(f(c.r), f(c.g), f(c.b), c.a)
}

impl StylePreview {
    /// Whether the preview covers the whole page (themes) or only the selection.
    pub fn whole_page(&self) -> bool {
        matches!(self, StylePreview::Theme(..))
    }

    /// Apply the previewed look to `style` of an item of kind `target`.
    pub fn apply(&self, style: &mut Style, target: Target) {
        match self {
            StylePreview::Fill(c) => {
                if target != Target::Connector {
                    style.fill = *c;
                }
            }
            StylePreview::Line(c) => style.stroke = *c,
            StylePreview::TextColor(c) => style.text_color = *c,
            StylePreview::Weight(w) => style.stroke_width = *w,
            StylePreview::Pattern(p) => style.line_style = *p,
            StylePreview::Shadow(on) => style.shadow = *on,
            StylePreview::Quick(i) => {
                let (_, fill, line, text, w) = QUICK_STYLES[*i % QUICK_STYLES.len()];
                match target {
                    Target::Basic => {
                        style.fill = fill;
                        style.stroke = line;
                        style.text_color = text;
                        style.stroke_width = w;
                    }
                    Target::Stencil | Target::Connector => {
                        style.stroke = line;
                        style.stroke_width = w;
                    }
                    Target::TextBox => style.text_color = if text == Color::WHITE { line } else { text },
                }
            }
            StylePreview::Theme(t, v) => {
                let (_, fill, line, text, font) = THEMES[*t % THEMES.len()];
                let (_, width, keep_fill) = VARIANTS[*v % VARIANTS.len()];
                style.font_family = font.to_string();
                match target {
                    Target::Basic => {
                        style.fill = if keep_fill { fill } else { Color::WHITE };
                        style.stroke = line;
                        style.text_color = if keep_fill { text } else { line };
                        style.stroke_width = width;
                    }
                    Target::Stencil | Target::Connector => {
                        style.stroke = line;
                        if target == Target::Connector {
                            style.stroke_width = style.stroke_width.max(width);
                        }
                        style.text_color = if keep_fill && text != Color::WHITE { text } else { line };
                    }
                    Target::TextBox => style.text_color = if text == Color::WHITE { line } else { text },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tints_go_both_ways() {
        let c = Color::rgb(100, 100, 100);
        assert!(tint(c, 0.5).r > 100 && tint(c, -0.5).r < 100);
    }
}
