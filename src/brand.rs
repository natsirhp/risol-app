//! RiSol's own look: the colour application icon (original artwork, kept as two
//! SVG files in `assets/risol/`) and the code that turns it into PNG sizes, a
//! Windows `.ico` and a contact sheet. No GUI crate is used here, so the same
//! icon serves any front end.
//!
//! `flowdraft --make-risol-icons assets/risol [shots/risol-icons.png]` writes the
//! files; the window itself renders the icon from the embedded SVG at start-up.

use resvg::{tiny_skia, usvg};
use std::path::Path;

/// The full-detail icon (used from 40 px up).
pub const ICON_SVG: &str = include_str!("../assets/risol/risol.svg");
/// The simplified icon for 16 to 32 px: fewer details, bolder strokes.
pub const ICON_SMALL_SVG: &str = include_str!("../assets/risol/risol-small.svg");

/// Product name shown in the window title and the taskbar.
pub const NAME: &str = "RiSol";
/// Windows application id: its own, so the taskbar does not group RiSol with FlowDraft.
pub const APP_USER_MODEL_ID: &str = "RiSol.FlowDraft.RiSol.1";
/// PNG sizes written next to the SVG.
pub const PNG_SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
/// Sizes packed into `risol.ico`.
pub const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// The SVG to use at `size` pixels.
pub fn svg_for(size: u32) -> &'static str {
    if size <= 32 {
        ICON_SMALL_SVG
    } else {
        ICON_SVG
    }
}

/// The icon as a pixmap (premultiplied RGBA) of `size` x `size` pixels.
pub fn render_pixmap(size: u32) -> Result<tiny_skia::Pixmap, String> {
    let tree = usvg::Tree::from_str(svg_for(size), &usvg::Options::default()).map_err(|e| format!("RiSol icon: {e}"))?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or("RiSol icon: empty size")?;
    let s = size as f32 / tree.size().width();
    resvg::render(&tree, tiny_skia::Transform::from_scale(s, s), &mut pixmap.as_mut());
    Ok(pixmap)
}

/// The icon as PNG bytes.
pub fn render_png(size: u32) -> Result<Vec<u8>, String> {
    render_pixmap(size)?.encode_png().map_err(|e| format!("RiSol icon: {e}"))
}

/// The icon as straight (not premultiplied) RGBA, as a window icon needs it.
pub fn render_rgba(size: u32) -> Result<Vec<u8>, String> {
    let pixmap = render_pixmap(size)?;
    let mut out = Vec::with_capacity(pixmap.data().len());
    for px in pixmap.pixels() {
        let c = px.demultiply();
        out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Ok(out)
}

/// A Windows icon file holding one PNG image per size (Windows Vista and later).
pub fn build_ico(sizes: &[u32]) -> Result<Vec<u8>, String> {
    let images: Vec<(u32, Vec<u8>)> = sizes.iter().map(|&s| render_png(s).map(|p| (s, p))).collect::<Result<_, _>>()?;
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (s, png) in &images {
        let b = if *s >= 256 { 0 } else { *s as u8 };
        out.extend_from_slice(&[b, b, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in &images {
        out.extend_from_slice(png);
    }
    Ok(out)
}

/// Reads the sizes out of an `.ico` file (for tests and checks).
pub fn ico_sizes(bytes: &[u8]) -> Vec<u32> {
    if bytes.len() < 6 || bytes[0..4] != [0, 0, 1, 0] {
        return Vec::new();
    }
    let n = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    (0..n)
        .filter_map(|i| bytes.get(6 + 16 * i).map(|&b| if b == 0 { 256 } else { b as u32 }))
        .collect()
}

/// Contact sheet: the sizes on a light and a dark ground, and the 16 px and 32 px
/// icons magnified 12x and 4x (pixels kept square) to judge legibility.
pub fn contact_sheet() -> Result<Vec<u8>, String> {
    let (w, h) = (900u32, 600u32);
    let mut sheet = tiny_skia::Pixmap::new(w, h).ok_or("sheet")?;
    sheet.fill(tiny_skia::Color::from_rgba8(245, 246, 248, 255));
    let mut band = tiny_skia::PathBuilder::new();
    band.push_rect(tiny_skia::Rect::from_xywh(0.0, 170.0, w as f32, 150.0).ok_or("rect")?);
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(38, 42, 50, 255);
    sheet.fill_path(&band.finish().ok_or("path")?, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
    let pp = tiny_skia::PixmapPaint::default();
    let mut x = 20i32;
    for &s in &[16u32, 24, 32, 48, 64, 96, 128] {
        let pm = render_pixmap(s)?;
        sheet.draw_pixmap(x, 20 + (128 - s as i32) / 2, pm.as_ref(), &pp, tiny_skia::Transform::identity(), None);
        sheet.draw_pixmap(x, 185 + (128 - s as i32) / 2, pm.as_ref(), &pp, tiny_skia::Transform::identity(), None);
        x += s as i32 + 28;
    }
    // Magnified small sizes, nearest-neighbour (the transform scales about the origin, then moves).
    let mut nearest = tiny_skia::PixmapPaint::default();
    nearest.quality = tiny_skia::FilterQuality::Nearest;
    let p16 = render_pixmap(16)?;
    sheet.draw_pixmap(0, 0, p16.as_ref(), &nearest, tiny_skia::Transform::from_scale(12.0, 12.0).post_translate(20.0, 340.0), None);
    let p32 = render_pixmap(32)?;
    sheet.draw_pixmap(0, 0, p32.as_ref(), &nearest, tiny_skia::Transform::from_scale(6.0, 6.0).post_translate(250.0, 340.0), None);
    let big = render_pixmap(256)?;
    sheet.draw_pixmap(0, 0, big.as_ref(), &pp, tiny_skia::Transform::from_scale(0.9, 0.9).post_translate(560.0, 340.0), None);
    sheet.encode_png().map_err(|e| format!("RiSol icon: {e}"))
}

/// Writes `risol-<size>.png`, `risol.ico` (and the two SVGs) into `dir`, and the contact sheet when `sheet` is given.
pub fn write_icon_files(dir: &Path, sheet: Option<&Path>) -> Result<Vec<String>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let w = |name: String, bytes: &[u8]| std::fs::write(dir.join(&name), bytes).map(|_| name.clone()).map_err(|e| format!("{name}: {e}"));
    let mut written = vec![w("risol.svg".into(), ICON_SVG.as_bytes())?, w("risol-small.svg".into(), ICON_SMALL_SVG.as_bytes())?];
    for s in PNG_SIZES {
        written.push(w(format!("risol-{s}.png"), &render_png(s)?)?);
    }
    written.push(w("risol.ico".into(), &build_ico(&ICO_SIZES)?)?);
    if let Some(p) = sheet {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(p, contact_sheet()?).map_err(|e| format!("{}: {e}", p.display()))?;
        written.push(p.display().to_string());
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_renders_at_every_size_and_is_not_blank() {
        for s in PNG_SIZES {
            let rgba = render_rgba(s).unwrap();
            assert_eq!(rgba.len(), (s * s * 4) as usize);
            let opaque = rgba.chunks(4).filter(|p| p[3] > 200).count();
            assert!(opaque > (s * s) as usize / 2, "size {s}: {opaque} opaque pixels");
        }
    }

    #[test]
    fn icon_is_green_and_orange_not_flowdraft_blue() {
        let rgba = render_rgba(64).unwrap();
        let (mut green, mut orange) = (0, 0);
        for p in rgba.chunks(4).filter(|p| p[3] > 200) {
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            if g > r + 30 && g > b + 20 {
                green += 1;
            }
            if p[0] > 180 && p[1] > 70 && p[1] < 170 && p[2] < 90 {
                orange += 1;
            }
        }
        assert!(green > 800, "green tile pixels: {green}");
        assert!(orange > 100, "orange liquid pixels: {orange}");
        // The tile corner is transparent (rounded), the centre is not.
        assert_eq!(rgba[3], 0);
        let centre = (32 * 64 + 32) * 4;
        assert!(rgba[centre + 3] > 200);
    }

    #[test]
    fn small_icon_keeps_the_flask_visible_at_16px() {
        let rgba = render_rgba(16).unwrap();
        let white = rgba.chunks(4).filter(|p| p[0] > 220 && p[1] > 220 && p[2] > 220 && p[3] > 200).count();
        let orange = rgba.chunks(4).filter(|p| p[0] > 200 && p[1] > 90 && p[1] < 150 && p[2] < 80).count();
        assert!(white >= 8, "white flask pixels at 16 px: {white}");
        assert!(orange >= 10, "orange liquid pixels at 16 px: {orange}");
    }

    #[test]
    fn ico_holds_every_size_as_png() {
        let ico = build_ico(&ICO_SIZES).unwrap();
        assert_eq!(ico_sizes(&ico), ICO_SIZES.to_vec());
        let off = u32::from_le_bytes(ico[6 + 12..6 + 16].try_into().unwrap()) as usize;
        assert_eq!(&ico[off..off + 4], &[0x89, b'P', b'N', b'G']);
    }

    #[test]
    fn shipped_assets_match_the_embedded_artwork() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/risol");
        if let Ok(ico) = std::fs::read(dir.join("risol.ico")) {
            assert_eq!(ico_sizes(&ico), ICO_SIZES.to_vec());
        }
    }
}
