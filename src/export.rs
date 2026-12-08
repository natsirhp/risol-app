//! Export a page to SVG (hand-written) and PNG (the SVG rasterised by resvg).

use crate::drawing::{connector_geometry, estimate_text_width, hatch_marks, shape_text_blocks, wrap_text, Arrow, TextBlock};
use crate::geometry::{Point, Rect};
use crate::model::*;
use crate::stencil::{symbol_line_style, StencilLibrary};
use std::fmt::Write as _;
use std::path::Path;

/// Space around the drawing in exported files.
pub const EXPORT_MARGIN: f32 = 24.0;
/// Distance between groups of "//" marks on signal lines.
pub const HATCH_SPACING: f32 = 70.0;

/// Length of one "/" mark for a line of `width`.
pub fn hatch_size(width: f32) -> f32 {
    8.0 + width * 2.0
}

const FONT_FAMILY: &str = "Segoe UI, Arial, Helvetica, sans-serif";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn num(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

fn paint_attr(name: &str, c: Color) -> String {
    if c.is_transparent() {
        format!(r#"{name}="none""#)
    } else if c.a < 255 {
        format!(r#"{name}="{}" {name}-opacity="{}""#, c.to_hex(), num(c.opacity()))
    } else {
        format!(r#"{name}="{}""#, c.to_hex())
    }
}

fn stroke_attrs(style: &Style) -> String {
    let mut s = paint_attr("stroke", style.stroke);
    let _ = write!(s, r#" stroke-width="{}" stroke-linejoin="round""#, num(style.stroke_width));
    if let Some((dash, gap)) = style.line_style.dash_pattern(style.stroke_width) {
        let _ = write!(s, r#" stroke-dasharray="{} {}""#, num(dash), num(gap));
        if style.line_style == LineStyle::Dotted {
            s.push_str(r#" stroke-linecap="round""#);
        }
    }
    s
}

fn points_attr(pts: &[Point]) -> String {
    pts.iter().map(|p| format!("{},{}", num(p.x), num(p.y))).collect::<Vec<_>>().join(" ")
}

/// Multi-line text centred on (0, 0) in the current coordinate system.
fn text_block(out: &mut String, text: &str, max_width: f32, style: &Style) {
    text_block_at(out, text, Point::ZERO, Some(max_width), style);
}

/// Draw one [`TextBlock`] in the shape's local coordinate system, honouring
/// its anchor, alignment and wrap width.
fn text_block_layout(out: &mut String, b: &TextBlock, style: &Style) {
    if b.text.trim().is_empty() || style.font_size <= 0.0 {
        return;
    }
    let lines = match b.wrap {
        Some(w) => wrap_text(&b.text, w, style.font_size),
        None => b.text.lines().map(str::to_string).collect::<Vec<_>>(),
    };
    let lh = style.font_size * 1.2;
    let w = match b.wrap {
        Some(w) => w,
        None => lines.iter().map(|l| estimate_text_width(l, style.font_size)).fold(0.0, f32::max),
    };
    let c = b.center_for(w, lines.len() as f32 * lh);
    let (anchor, x) = match b.h_align {
        HAlign::Left => ("start", c.x - w * 0.5),
        HAlign::Center => ("middle", c.x),
        HAlign::Right => ("end", c.x + w * 0.5),
    };
    let first = c.y - (lines.len() as f32 - 1.0) * lh * 0.5 + style.font_size * 0.35;
    if style.text_angle != 0.0 {
        let _ = write!(out, r#"<g transform="rotate({})">"#, num(style.text_angle));
    }
    let _ = write!(
        out,
        r#"<text text-anchor="{anchor}" font-family="{FONT_FAMILY}" font-size="{}" {}>"#,
        num(style.font_size),
        paint_attr("fill", style.text_color)
    );
    for (i, line) in lines.iter().enumerate() {
        let _ = write!(out, r#"<tspan x="{}" y="{}">{}</tspan>"#, num(x), num(first + i as f32 * lh), esc(line));
    }
    out.push_str("</text>");
    if style.text_angle != 0.0 {
        out.push_str("</g>");
    }
}

/// Multi-line text centred on `c` in the current coordinate system.
fn text_block_at(out: &mut String, text: &str, c: Point, wrap: Option<f32>, style: &Style) {
    if text.trim().is_empty() || style.font_size <= 0.0 {
        return;
    }
    let lines = match wrap {
        Some(w) => wrap_text(text, w, style.font_size),
        None => text.lines().map(str::to_string).collect(),
    };
    let lh = style.font_size * 1.2;
    let first = c.y - (lines.len() as f32 - 1.0) * lh * 0.5 + style.font_size * 0.35;
    let _ = write!(
        out,
        r#"<text text-anchor="middle" font-family="{FONT_FAMILY}" font-size="{}" {}>"#,
        num(style.font_size),
        paint_attr("fill", style.text_color)
    );
    for (i, line) in lines.iter().enumerate() {
        let _ = write!(out, r#"<tspan x="{}" y="{}">{}</tspan>"#, num(c.x), num(first + i as f32 * lh), esc(line));
    }
    out.push_str("</text>");
}

fn shape_svg(out: &mut String, s: &Shape, lib: &StencilLibrary) {
    let (hw, hh) = (s.size.x * 0.5, s.size.y * 0.5);
    let _ = write!(out, r#"<g transform="translate({} {})"#, num(s.center.x), num(s.center.y));
    if s.rotation != 0.0 {
        let _ = write!(out, " rotate({})", num(s.rotation));
    }
    out.push_str("\">");
    let paint = format!("{} {}", paint_attr("fill", s.style.fill), stroke_attrs(&s.style));
    match &s.kind {
        ShapeKind::Stencil(id) => match lib.get(id) {
            Some(def) => {
                let mut style = s.style.clone();
                style.line_style = symbol_line_style(style.line_style);
                out.push_str(&def.svg_element(-hw, -hh, s.size, &style));
            }
            None => {
                // Placeholder for a symbol that is not in the library.
                let _ = write!(
                    out,
                    r##"<rect x="{}" y="{}" width="{}" height="{}" fill="none" stroke="#9aa0a6" stroke-dasharray="4 3"/>"##,
                    num(-hw),
                    num(-hh),
                    num(s.size.x),
                    num(s.size.y)
                );
            }
        },
        ShapeKind::Rectangle | ShapeKind::TextBox => {
            let _ = write!(out, r#"<rect x="{}" y="{}" width="{}" height="{}" {paint}/>"#, num(-hw), num(-hh), num(s.size.x), num(s.size.y));
        }
        ShapeKind::RoundedRectangle => {
            let r = s.corner_radius();
            let _ = write!(
                out,
                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}" {paint}/>"#,
                num(-hw),
                num(-hh),
                num(s.size.x),
                num(s.size.y),
                num(r),
                num(r)
            );
        }
        ShapeKind::Ellipse => {
            let _ = write!(out, r#"<ellipse cx="0" cy="0" rx="{}" ry="{}" {paint}/>"#, num(hw), num(hh));
        }
        ShapeKind::Diamond | ShapeKind::Triangle => {
            let _ = write!(out, r#"<polygon points="{}" {paint}/>"#, points_attr(&s.outline_local()));
        }
        ShapeKind::Container => {
            let r = 8.0_f32.min(s.size.x * 0.1).min(s.size.y * 0.1);
            let _ = write!(
                out,
                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}" {paint}/>"#,
                num(-hw),
                num(-hh),
                num(s.size.x),
                num(s.size.y),
                num(r),
                num(r)
            );
        }
        ShapeKind::Callout => {
            let r = 6.0_f32.min(s.size.x * 0.12).min(s.size.y * 0.2);
            let _ = write!(
                out,
                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" ry="{}" {paint}/>"#,
                num(-hw),
                num(-hh),
                num(s.size.x),
                num(s.size.y),
                num(r),
                num(r)
            );
            // Leader tail from the bottom-left corner.
            let tail = [
                Point::new(-hw, hh - s.size.y * 0.25),
                Point::new(-hw - s.size.y * 0.28, hh + s.size.y * 0.18),
                Point::new(-hw + s.size.x * 0.18, hh - 1.0),
            ];
            let _ = write!(
                out,
                r#"<polygon points="{}" fill="{}" {} stroke-width="{}"/>"#,
                points_attr(&tail),
                s.style.fill.to_hex(),
                paint_attr("stroke", s.style.stroke),
                num(s.style.stroke_width)
            );
        }
        ShapeKind::Picture => match s.image.as_deref() {
            Some(uri) if !uri.is_empty() => {
                let _ = write!(
                    out,
                    r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="xMidYMid meet" href="{}"/>"#,
                    num(-hw),
                    num(-hh),
                    num(s.size.x),
                    num(s.size.y),
                    esc(uri)
                );
            }
            _ => {
                let _ = write!(
                    out,
                    r##"<rect x="{}" y="{}" width="{}" height="{}" fill="none" stroke="#9aa0a6" stroke-dasharray="4 3"/>"##,
                    num(-hw),
                    num(-hh),
                    num(s.size.x),
                    num(s.size.y)
                );
            }
        },
        ShapeKind::TitleBlock => title_block_svg(out, s),
        ShapeKind::StreamTable | ShapeKind::KpiBox => {}
    }
    for b in shape_text_blocks(s) {
        text_block_layout(out, &b, &s.style);
    }
    out.push_str("</g>\n");
}

/// The engineering title block: cell borders plus a small label and value
/// in every cell.
fn title_block_svg(out: &mut String, s: &Shape) {
    use crate::drawing::title_block_cells;
    let (hw, hh) = (s.size.x * 0.5, s.size.y * 0.5);
    let _ = write!(
        out,
        r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}" {} stroke-width="{}"/>"#,
        num(-hw),
        num(-hh),
        num(s.size.x),
        num(s.size.y),
        s.style.fill.to_hex(),
        paint_attr("stroke", s.style.stroke),
        num(s.style.stroke_width)
    );
    let f = s.style.font_size.max(8.0);
    for cell in title_block_cells(s) {
        let _ = write!(
            out,
            r#"<rect x="{}" y="{}" width="{}" height="{}" fill="none" {} stroke-width="{}"/>"#,
            num(cell.rect.min.x),
            num(cell.rect.min.y),
            num(cell.rect.width()),
            num(cell.rect.height()),
            paint_attr("stroke", s.style.stroke),
            num((s.style.stroke_width * 0.7).max(0.5))
        );
        let x = cell.rect.min.x + 3.0;
        let label_y = cell.rect.min.y + f * 0.95;
        let _ = write!(
            out,
            r##"<text x="{}" y="{}" font-family="{FONT_FAMILY}" font-size="{}" fill="#6b7280">{}</text>"##,
            num(x),
            num(label_y),
            num(f * 0.62),
            esc(&cell.label)
        );
        if !cell.value.is_empty() {
            let value_y = cell.rect.min.y + f * 0.95 + f * 0.9;
            let _ = write!(
                out,
                r#"<text x="{}" y="{}" font-family="{FONT_FAMILY}" font-size="{}" fill="{}">{}</text>"#,
                num(x),
                num(value_y),
                num(f * 0.85),
                s.style.text_color.to_hex(),
                esc(&cell.value)
            );
        }
    }
}

fn arrow_svg(out: &mut String, a: &Arrow, style: &Style) {
    match a.kind {
        ArrowHead::None => {}
        ArrowHead::Filled => {
            let _ = write!(
                out,
                r#"<polygon points="{}" {} stroke="none"/>"#,
                points_attr(&a.points),
                paint_attr("fill", style.stroke)
            );
        }
        ArrowHead::Open => {
            let _ = write!(
                out,
                r#"<polyline points="{}" fill="none" {} stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                points_attr(&a.points),
                paint_attr("stroke", style.stroke),
                num(style.stroke_width)
            );
        }
    }
}

fn connector_svg(out: &mut String, page: &Page, c: &Connector) {
    let g = connector_geometry(page, c);
    // Drawn piece by piece so line jumps (arcs or gaps) show.
    for piece in &g.pieces {
        let _ = write!(out, r#"<polyline points="{}" fill="none" {}/>"#, points_attr(piece), stroke_attrs(&c.style));
    }
    let marks = hatch_marks(&g.path, c.style.line_style.hatch_count(), HATCH_SPACING, hatch_size(c.style.stroke_width));
    if !marks.is_empty() {
        let d: String = marks
            .iter()
            .map(|[a, b]| format!("M{} {} L{} {} ", num(a.x), num(a.y), num(b.x), num(b.y)))
            .collect();
        let _ = write!(
            out,
            r#"<path d="{}" fill="none" {} stroke-width="{}" stroke-linecap="round"/>"#,
            d.trim_end(),
            paint_attr("stroke", c.style.stroke),
            num(c.style.stroke_width)
        );
    }
    for a in &g.arrows {
        arrow_svg(out, a, &c.style);
    }
    if !c.text.trim().is_empty() {
        let lines = wrap_text(&c.text, 200.0, c.style.font_size);
        let w = lines.iter().map(|l| estimate_text_width(l, c.style.font_size)).fold(0.0, f32::max) + 8.0;
        let h = lines.len() as f32 * c.style.font_size * 1.2 + 4.0;
        let _ = write!(
            out,
            r##"<g transform="translate({} {})"><rect x="{}" y="{}" width="{}" height="{}" fill="#ffffff" fill-opacity="0.9"/>"##,
            num(g.label_pos.x),
            num(g.label_pos.y),
            num(-w * 0.5),
            num(-h * 0.5),
            num(w),
            num(h)
        );
        text_block(out, &c.text, 200.0, &c.style);
        out.push_str("</g>");
    }
    out.push('\n');
}

/// The area exported for a page (labels under symbols included).
pub fn export_bounds(page: &Page) -> Rect {
    let labels = page.shapes.iter().flat_map(|s| {
        shape_text_blocks(s).into_iter().filter(|b| b.wrap.is_none()).map(move |b| {
            let lines: Vec<&str> = b.text.lines().collect();
            let w = lines.iter().map(|l| estimate_text_width(l, s.style.font_size)).fold(0.0, f32::max);
            let lh = s.style.font_size * 1.2;
            let h = lines.len().max(1) as f32 * lh;
            let c = s.local_to_world(b.center_for(w, h));
            Rect::from_center_size(c, Point::new(w, h))
        })
    });
    let content = page.content_bounds().into_iter().chain(labels).reduce(|a, b| a.union(&b));
    match content {
        Some(b) => b.expand(EXPORT_MARGIN),
        None => Rect::from_min_max(Point::ZERO, Point::new(200.0, 100.0)),
    }
}

/// Render a page as a standalone SVG document (stencil symbols show as
/// placeholders; use [`page_to_svg_with`] to draw them).
pub fn page_to_svg(page: &Page) -> String {
    page_to_svg_with(page, &StencilLibrary::default())
}

/// Render a page as a standalone SVG document, drawing stencil symbols
/// from `lib`.
pub fn page_to_svg_with(page: &Page, lib: &StencilLibrary) -> String {
    let b = export_bounds(page);
    let mut out = String::new();
    let _ = writeln!(out, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{x} {y} {w} {h}">"#,
        x = num(b.min.x),
        y = num(b.min.y),
        w = num(b.width()),
        h = num(b.height())
    );
    let _ = writeln!(out, "<title>{}</title>", esc(&page.name));
    let _ = writeln!(
        out,
        r##"<rect x="{}" y="{}" width="{}" height="{}" fill="#ffffff"/>"##,
        num(b.min.x),
        num(b.min.y),
        num(b.width()),
        num(b.height())
    );
    for s in &page.shapes {
        shape_svg(&mut out, s, lib);
    }
    for c in &page.connectors {
        connector_svg(&mut out, page, c);
    }
    out.push_str("</svg>\n");
    out
}

pub fn export_svg(page: &Page, lib: &StencilLibrary, path: &Path) -> Result<(), String> {
    std::fs::write(path, page_to_svg_with(page, lib)).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Rasterise a page to PNG bytes at `scale` (2.0 = twice the on-screen size).
pub fn page_to_png(page: &Page, lib: &StencilLibrary, scale: f32) -> Result<Vec<u8>, String> {
    use resvg::{tiny_skia, usvg};
    let svg = page_to_svg_with(page, lib);
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(&svg, &opt).map_err(|e| format!("Could not render the page: {e}"))?;
    let size = tree.size();
    let w = ((size.width() * scale).ceil() as u32).clamp(1, 16384);
    let h = ((size.height() * scale).ceil() as u32).clamp(1, 16384);
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("The page is too large to export as PNG")?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    pixmap.encode_png().map_err(|e| format!("Could not encode PNG: {e}"))
}

pub fn export_png(page: &Page, lib: &StencilLibrary, path: &Path, scale: f32) -> Result<(), String> {
    let bytes = page_to_png(page, lib, scale)?;
    std::fs::write(path, bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Save raw RGBA pixels (e.g. a window screenshot) as a PNG file.
pub fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: Vec<u8>) -> Result<(), String> {
    use resvg::tiny_skia;
    let size = tiny_skia::IntSize::from_wh(width, height).ok_or("Empty image")?;
    let pixmap = tiny_skia::Pixmap::from_vec(rgba, size).ok_or("Pixel data does not match the size")?;
    pixmap.save_png(path).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::example::example_document;

    #[test]
    fn svg_contains_every_item() {
        let doc = example_document();
        let page = &doc.pages[0];
        let svg = page_to_svg(page);
        assert!(svg.starts_with("<?xml"));
        assert!(svg.contains("<svg"));
        assert!(svg.trim_end().ends_with("</svg>"));
        assert_eq!(svg.matches("<g transform=\"translate(").count() >= page.shapes.len(), true);
        assert!(svg.matches("<polyline").count() >= page.connectors.len());
        assert!(svg.contains("stroke-dasharray"), "dashed signal line exported");
        assert!(svg.contains("<ellipse"));
        // Text is escaped.
        let mut p = Page::new("x");
        let mut s = Shape::new(ItemId(1), ShapeKind::Rectangle, Point::new(0.0, 0.0));
        s.text = "A<B & C".into();
        p.shapes.push(s);
        assert!(page_to_svg(&p).contains("A&lt;B &amp; C"));
    }

    #[test]
    fn rotated_shapes_stencils_and_line_styles_export() {
        let lib = StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let mut p = Page::new("rotated");
        let mut r = Shape::new(ItemId(1), ShapeKind::Rectangle, Point::new(100.0, 100.0));
        r.rotation = 30.0;
        r.style.line_style = LineStyle::Dashed;
        p.shapes.push(r);
        let mut v = lib.get("pid/control-valve").unwrap().make_shape(ItemId(2), Point::new(300.0, 100.0));
        v.rotation = 90.0;
        v.text = "FV-1".into();
        p.shapes.push(v);
        let mut c = Connector::new(
            ItemId(3),
            Endpoint::Attached { shape: ItemId(1), point: 1 },
            Endpoint::Attached { shape: ItemId(2), point: 0 },
            Routing::Orthogonal,
        );
        ConnectorPreset::Signal.apply(&mut c);
        p.connectors.push(c);
        let mut e = Connector::new(
            ItemId(4),
            Endpoint::Free { at: Point::new(0.0, 250.0) },
            Endpoint::Free { at: Point::new(300.0, 250.0) },
            Routing::Straight,
        );
        ConnectorPreset::Pneumatic.apply(&mut e);
        p.connectors.push(e);

        let svg = page_to_svg_with(&p, &lib);
        assert!(svg.contains("rotate(30)") && svg.contains("rotate(90)"));
        assert!(svg.matches("stroke-dasharray").count() >= 2, "dashed outline and dashed signal");
        assert!(svg.contains("preserveAspectRatio=\"none\""), "stencil embedded");
        assert!(svg.contains("FV-1"));
        assert!(svg.contains("<path d=\"M"), "pneumatic hatch marks");
        // The export area includes the label under the symbol.
        assert!(export_bounds(&p).max.y > 250.0);

        let png = page_to_png(&p, &lib, 1.0).unwrap();
        let img = resvg::tiny_skia::Pixmap::decode_png(&png).unwrap();
        let dark = img.pixels().iter().filter(|px| px.red() < 80 && px.green() < 80 && px.blue() < 80).count();
        assert!(dark > 200, "only {dark} dark pixels");
    }

    #[test]
    fn empty_page_exports() {
        let svg = page_to_svg(&Page::new("empty"));
        assert!(svg.contains("width=\"200\""));
    }

    #[test]
    fn png_export_produces_png_bytes() {
        let doc = example_document();
        let bytes = page_to_png(&doc.pages[0], &StencilLibrary::default(), 1.0).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
    }
}


// ----------------------------------------------------------------------
// Whole-sheet export (background page included) and PDF
// ----------------------------------------------------------------------

/// The drawing page `index` as SVG, sized to its sheet (or auto-sized
/// extent), with its background page underneath. Layers that are hidden or
/// set not to print are left out.
pub fn sheet_svg(doc: &Document, index: usize, lib: &StencilLibrary) -> String {
    let page = &doc.pages[index];
    // R24-E: nothing is lost outside the paper - the export covers the page
    // and anything drawn past it.
    let b = match page.content_bounds() {
        Some(c) => page.page_rect().union(&c),
        None => page.page_rect(),
    };
    let mut out = String::new();
    let _ = writeln!(out, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{x} {y} {w} {h}">"#,
        x = num(b.min.x),
        y = num(b.min.y),
        w = num(b.width()),
        h = num(b.height())
    );
    let _ = writeln!(out, "<title>{}</title>", esc(&page.name));
    let _ = writeln!(
        out,
        r##"<rect x="{}" y="{}" width="{}" height="{}" fill="#ffffff"/>"##,
        num(b.min.x),
        num(b.min.y),
        num(b.width()),
        num(b.height())
    );
    let mut layer_pages = Vec::new();
    if let Some(bg) = doc.background_of(index) {
        layer_pages.push(bg);
    }
    layer_pages.push(page);
    for pg in layer_pages {
        for sh in pg.shapes.iter().filter(|x| pg.layer_printable(x.layer)) {
            shape_svg(&mut out, sh, lib);
        }
        for c in pg.connectors.iter().filter(|x| pg.layer_printable(x.layer)) {
            connector_svg(&mut out, pg, c);
        }
    }
    out.push_str("</svg>\n");
    out
}

/// Rasterise the sheet of page `index` at `dpi`.
fn sheet_pixmap(doc: &Document, index: usize, lib: &StencilLibrary, dpi: f32) -> Result<resvg::tiny_skia::Pixmap, String> {
    use resvg::{tiny_skia, usvg};
    let svg = sheet_svg(doc, index, lib);
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(&svg, &opt).map_err(|e| format!("Could not render the page: {e}"))?;
    let scale = dpi / 96.0;
    let size = tree.size();
    let w = ((size.width() * scale).ceil() as u32).clamp(1, 20000);
    let h = ((size.height() * scale).ceil() as u32).clamp(1, 20000);
    let mut pm = tiny_skia::Pixmap::new(w, h).ok_or("The page is too large to print")?;
    pm.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pm.as_mut());
    Ok(pm)
}

/// A PDF of pages `pages`, each sheet rendered at `dpi`. With `tile_mm`
/// (paper width, height in mm) sheets larger than the paper are split
/// across several PDF pages (print tiling); otherwise each PDF page has the
/// sheet's own size. Pages are raster images, so the PDF looks exactly like
/// the screen.
pub fn pages_to_pdf(
    doc: &Document,
    lib: &StencilLibrary,
    pages: &[usize],
    tile_mm: Option<(f32, f32)>,
    dpi: f32,
) -> Result<Vec<u8>, String> {
    let mut images: Vec<(u32, u32, Vec<u8>, f32, f32)> = Vec::new(); // w, h, rgb, page w pt, page h pt
    let px_per_mm = dpi / 25.4;
    let pt_per_mm = 72.0 / 25.4;
    for &i in pages {
        if i >= doc.pages.len() {
            continue;
        }
        let pm = sheet_pixmap(doc, i, lib, dpi)?;
        let (sw, sh) = (pm.width(), pm.height());
        let sheet_mm = (sw as f32 / px_per_mm, sh as f32 / px_per_mm);
        let (tw, th) = match tile_mm {
            Some((w, h)) if w > 0.0 && h > 0.0 => (w, h),
            _ => sheet_mm,
        };
        let cols = (sheet_mm.0 / tw - 0.01).ceil().max(1.0) as u32;
        let rows = (sheet_mm.1 / th - 0.01).ceil().max(1.0) as u32;
        let (tpx, tpy) = ((tw * px_per_mm).round() as u32, (th * px_per_mm).round() as u32);
        let data = pm.data();
        for r in 0..rows {
            for c in 0..cols {
                let (x0, y0) = if cols == 1 && rows == 1 { (0, 0) } else { (c * tpx, r * tpy) };
                let (w, h) = if cols == 1 && rows == 1 { (sw, sh) } else { (tpx, tpy) };
                let mut rgb = vec![255u8; (w * h * 3) as usize];
                for y in 0..h {
                    let sy = y0 + y;
                    if sy >= sh {
                        break;
                    }
                    for x in 0..w {
                        let sx = x0 + x;
                        if sx >= sw {
                            break;
                        }
                        let si = ((sy * sw + sx) * 4) as usize;
                        let di = ((y * w + x) * 3) as usize;
                        rgb[di..di + 3].copy_from_slice(&data[si..si + 3]);
                    }
                }
                images.push((w, h, rgb, w as f32 / px_per_mm * pt_per_mm, h as f32 / px_per_mm * pt_per_mm));
            }
        }
    }
    if images.is_empty() {
        return Err("Nothing to print".into());
    }
    Ok(write_pdf(&images))
}

fn write_pdf(images: &[(u32, u32, Vec<u8>, f32, f32)]) -> Vec<u8> {
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    let n = images.len();
    // Object numbers: 1 catalog, 2 pages, then per page: page, content, image.
    let obj = |out: &mut Vec<u8>, offsets: &mut Vec<usize>, body: &[u8]| {
        offsets.push(out.len());
        let id = offsets.len();
        out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    obj(&mut out, &mut offsets, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i * 3)).collect();
    obj(&mut out, &mut offsets, format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")).as_bytes());
    for (i, (w, h, rgb, pw, ph)) in images.iter().enumerate() {
        let page_id = 3 + i * 3;
        let (content_id, image_id) = (page_id + 1, page_id + 2);
        obj(
            &mut out,
            &mut offsets,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 {image_id} 0 R >> >> /Contents {content_id} 0 R >>"
            )
            .as_bytes(),
        );
        let content = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /Im0 Do Q");
        obj(&mut out, &mut offsets, format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).as_bytes());
        let z = miniz_oxide::deflate::compress_to_vec_zlib(rgb, 6);
        let mut body = format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
            z.len()
        )
        .into_bytes();
        body.extend_from_slice(&z);
        body.extend_from_slice(b"\nendstream");
        obj(&mut out, &mut offsets, &body);
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}

/// Write the whole sheet of page `index` (with its background page) as SVG.
pub fn export_sheet_svg(doc: &Document, index: usize, lib: &StencilLibrary, path: &Path) -> Result<(), String> {
    std::fs::write(path, sheet_svg(doc, index, lib)).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Write the whole sheet of page `index` as PNG at `scale` (2.0 = 192 dpi).
pub fn export_sheet_png(doc: &Document, index: usize, lib: &StencilLibrary, path: &Path, scale: f32) -> Result<(), String> {
    let pm = sheet_pixmap(doc, index, lib, 96.0 * scale)?;
    pm.save_png(path).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

pub fn export_pdf(
    doc: &Document,
    lib: &StencilLibrary,
    pages: &[usize],
    tile_mm: Option<(f32, f32)>,
    path: &Path,
) -> Result<(), String> {
    let bytes = pages_to_pdf(doc, lib, pages, tile_mm, 150.0)?;
    std::fs::write(path, bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

#[cfg(test)]
mod pdf_tests {
    use super::*;

    #[test]
    fn pdf_has_one_page_per_sheet_and_tiles_large_sheets() {
        let mut doc = crate::example::example_document();
        let pdf = pages_to_pdf(&doc, &StencilLibrary::default(), &[0], None, 40.0).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let pages = |b: &[u8]| String::from_utf8_lossy(b).matches("/Type /Page ").count();
        assert_eq!(pages(&pdf), 1);
        // An A1 landscape sheet printed on A4 landscape paper tiles 3 x 3.
        doc.pages[0].setup = PageSetup::paper("A1", Orientation::Landscape);
        let tiled = pages_to_pdf(&doc, &StencilLibrary::default(), &[0], Some((297.0, 210.0)), 20.0).unwrap();
        assert_eq!(pages(&tiled), 9);
    }

    #[test]
    fn sheet_svg_includes_background_and_skips_non_printing_layers() {
        let mut ed = crate::Editor::new(crate::example::example_document());
        ed.insert_title_block();
        let svg = sheet_svg(&ed.doc, 0, &StencilLibrary::default());
        assert!(svg.contains("Drawing No."), "title block from the background page");
        let n = ed.page().shapes.len();
        let l = ed.add_layer("Hidden");
        ed.set_selection(vec![ed.page().shapes[n - 1].id]);
        ed.assign_selection_to_layer(l);
        ed.update_layer(l, |x| x.print = false);
        let text = ed.page().shapes[n - 1].text.clone();
        let svg = sheet_svg(&ed.doc, 0, &StencilLibrary::default());
        assert!(!text.is_empty() && !svg.contains(&text));
    }
}
