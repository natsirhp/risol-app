//! Backend-neutral drawing geometry shared by the on-screen renderer and the
//! SVG/PNG/PDF exporters, so both draw connectors, labels and title blocks
//! the same way.

use crate::geometry::{arrow_points, polyline_length, polyline_midpoint, Point, Rect, Vec2};
use crate::model::{split_instrument_tag, ArrowHead, Connector, HAlign, LineJumps, Page, Shape, ShapeKind, TextPos, VAlign};

/// An arrowhead ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrow {
    pub kind: ArrowHead,
    /// `[left, tip, right]`.
    pub points: [Point; 3],
}

/// Everything needed to draw one connector.
#[derive(Clone, Debug, PartialEq)]
pub struct ConnectorGeometry {
    /// The full routed path (for hit testing and labels).
    pub path: Vec<Point>,
    /// The path to stroke (shortened under filled arrowheads), without jumps.
    pub line: Vec<Point>,
    /// The stroked line split into pieces, with line jumps applied (arcs are
    /// flattened into points; gaps split the line).
    pub pieces: Vec<Vec<Point>>,
    /// Where this connector jumps over earlier ones.
    pub jumps: Vec<Point>,
    pub arrows: Vec<Arrow>,
    pub label_pos: Point,
}

pub fn arrow_size(stroke_width: f32) -> f32 {
    (5.0 + 2.0 * stroke_width).max(8.0)
}

/// Radius of a line jump for a line of `width`.
pub fn jump_radius(width: f32) -> f32 {
    5.0 + width
}

pub fn connector_geometry(page: &Page, c: &Connector) -> ConnectorGeometry {
    let path = page.connector_path(c);
    let mut line = path.clone();
    let mut arrows = Vec::new();
    let size = arrow_size(c.style.stroke_width);
    if path.len() >= 2 {
        let n = path.len();
        for (kind, tip, prev, tip_index) in [
            (c.start_arrow, path[0], path[1], 0usize),
            (c.end_arrow, path[n - 1], path[n - 2], n - 1),
        ] {
            if kind == ArrowHead::None {
                continue;
            }
            let dir: Vec2 = tip - prev;
            if dir.length() < 0.001 {
                continue;
            }
            arrows.push(Arrow { kind, points: arrow_points(tip, dir, size) });
            if kind == ArrowHead::Filled {
                // Stop the line at the arrow's base so thick lines don't poke out.
                let seg_len = dir.length();
                let back = (size * 0.8).min(seg_len * 0.9);
                line[tip_index] = tip - dir.normalized() * back;
            }
        }
    }
    let label_pos = polyline_midpoint(&path);

    // Line jumps over connectors drawn earlier (lower in the list).
    let mut jumps = Vec::new();
    let mut pieces = vec![line.clone()];
    if page.setup.line_jumps != LineJumps::None {
        let r = jump_radius(c.style.stroke_width);
        let earlier: Vec<Vec<Point>> = page
            .connectors
            .iter()
            .take_while(|o| o.id != c.id)
            .filter(|o| page.layer_visible(o.layer))
            .map(|o| page.connector_path(o))
            .collect();
        let mut out: Vec<Vec<Point>> = vec![vec![]];
        for w in line.windows(2) {
            let (p, q) = (w[0], w[1]);
            let seg_len = p.distance(q);
            let dir = (q - p).normalized();
            let mut hits: Vec<f32> = Vec::new();
            for other in &earlier {
                for ow in other.windows(2) {
                    if let Some(t) = segment_crossing(p, q, ow[0], ow[1]) {
                        let d = t * seg_len;
                        if d > r * 1.5 && d < seg_len - r * 1.5 && !hits.iter().any(|h| (h - d).abs() < r * 2.2) {
                            hits.push(d);
                        }
                    }
                }
            }
            hits.sort_by(f32::total_cmp);
            let cur = out.last_mut().unwrap();
            if cur.is_empty() {
                cur.push(p);
            }
            for d in hits {
                // Round to 1/1000 page unit so the jump point is exact and
                // does not drift with normalisation round-trip error.
                let c0 = p + dir * d;
                let center = Point::new((c0.x * 1000.0).round() / 1000.0, (c0.y * 1000.0).round() / 1000.0);
                jumps.push(center);
                let a = center - dir * r;
                let b = center + dir * r;
                match page.setup.line_jumps {
                    LineJumps::Arc => {
                        let cur = out.last_mut().unwrap();
                        cur.push(a);
                        // Bulge "up" for horizontal lines and "left" for vertical ones.
                        let mut n = Point::new(dir.y, -dir.x);
                        if n.y > 0.01 || (n.y.abs() <= 0.01 && n.x > 0.0) {
                            n = -n;
                        }
                        for k in 1..8 {
                            let ang = std::f32::consts::PI * k as f32 / 8.0;
                            cur.push(center - dir * (r * ang.cos()) + n * (r * ang.sin()));
                        }
                        cur.push(b);
                    }
                    LineJumps::Gap => {
                        out.last_mut().unwrap().push(a);
                        out.push(vec![b]);
                    }
                    LineJumps::None => {}
                }
            }
            out.last_mut().unwrap().push(q);
        }
        pieces = out.into_iter().filter(|p| p.len() >= 2).collect();
    }
    ConnectorGeometry { path, line, pieces, jumps, arrows, label_pos }
}

/// Where segment `p`-`q` properly crosses segment `a`-`b`, as a fraction of
/// `p`-`q` (None for parallel lines or touching ends).
pub fn segment_crossing(p: Point, q: Point, a: Point, b: Point) -> Option<f32> {
    let r = q - p;
    let s = b - a;
    let den = r.x * s.y - r.y * s.x;
    if den.abs() < 1e-6 {
        return None;
    }
    let ap = a - p;
    let t = (ap.x * s.y - ap.y * s.x) / den;
    let u = (ap.x * r.y - ap.y * r.x) / den;
    let eps = 1e-4;
    (t > eps && t < 1.0 - eps && u > eps && u < 1.0 - eps).then_some(t)
}

/// One block of text to draw for a shape, in the shape's local coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct TextBlock {
    pub text: String,
    /// Reference point of the block relative to the shape centre (before
    /// rotation): its left/centre/right edge per `h_align`, and its
    /// top/middle/bottom per `v_align`.
    pub anchor: Point,
    pub h_align: HAlign,
    pub v_align: VAlign,
    /// Wrap width in page units (None = no wrapping).
    pub wrap: Option<f32>,
}

impl TextBlock {
    /// Centre of the block for a block of size `w` x `h`.
    pub fn center_for(&self, w: f32, h: f32) -> Point {
        let x = match self.h_align {
            HAlign::Left => self.anchor.x + w * 0.5,
            HAlign::Center => self.anchor.x,
            HAlign::Right => self.anchor.x - w * 0.5,
        };
        let y = match self.v_align {
            VAlign::Top => self.anchor.y + h * 0.5,
            VAlign::Middle => self.anchor.y,
            VAlign::Bottom => self.anchor.y - h * 0.5,
        };
        Point::new(x, y)
    }
}

/// Text angle (degrees) of a shape's text: its rotation plus the text block's own.
pub fn text_angle(s: &Shape) -> f32 {
    s.rotation + s.style.text_angle
}

/// Where and how a shape's text is laid out (shared by screen and export).
pub fn shape_text_blocks(s: &Shape) -> Vec<TextBlock> {
    if s.text.trim().is_empty() || s.kind == ShapeKind::TitleBlock {
        return Vec::new();
    }
    let f = s.style.font_size;
    let off = s.text_offset;
    let (hw, hh) = (s.size.x * 0.5, s.size.y * 0.5);
    match s.text_pos {
        TextPos::Center => {
            let pad = 4.0;
            let x = match s.style.h_align {
                HAlign::Left => -hw + pad,
                HAlign::Center => 0.0,
                HAlign::Right => hw - pad,
            };
            let y = match s.style.v_align {
                VAlign::Top => -hh + pad,
                VAlign::Middle => 0.0,
                VAlign::Bottom => hh - pad,
            };
            vec![TextBlock {
                text: s.text.clone(),
                anchor: Point::new(x, y) + off,
                h_align: s.style.h_align,
                v_align: s.style.v_align,
                wrap: Some((s.size.x - 2.0 * pad).max(10.0)),
            }]
        }
        TextPos::Below => vec![TextBlock {
            text: s.text.clone(),
            anchor: Point::new(0.0, hh + 3.0) + off,
            h_align: HAlign::Center,
            v_align: VAlign::Top,
            wrap: None,
        }],
        TextPos::Instrument => {
            let (letters, number) = split_instrument_tag(&s.text);
            let block = |t: String, y: f32| TextBlock {
                text: t,
                anchor: Point::new(0.0, y) + off,
                h_align: HAlign::Center,
                v_align: VAlign::Middle,
                wrap: None,
            };
            if number.is_empty() {
                vec![block(letters, 0.0)]
            } else {
                vec![block(letters, -0.58 * f), block(number, 0.62 * f)]
            }
        }
    }
}

/// One cell of an engineering title block (shape-local coordinates).
#[derive(Clone, Debug, PartialEq)]
pub struct TitleCell {
    pub rect: Rect,
    pub label: String,
    pub value: String,
}

/// Layout of a title block shape: a table of labelled cells whose values
/// come from the shape's Shape Data.
pub fn title_block_cells(s: &Shape) -> Vec<TitleCell> {
    let (w, h) = (s.size.x, s.size.y);
    let (x0, y0) = (-w * 0.5, -h * 0.5);
    let rows: [&[(&str, f32)]; 4] = [
        &[("Company", 0.4), ("Project", 0.6)],
        &[("Title", 1.0)],
        &[("Drawing No.", 0.4), ("Revision", 0.2), ("Scale", 0.2), ("Sheet", 0.2)],
        &[("Date", 0.25), ("Drawn", 0.25), ("Checked", 0.25), ("Approved", 0.25)],
    ];
    let heights = [0.25, 0.3, 0.225, 0.225];
    let mut cells = Vec::new();
    let mut y = y0;
    for (row, rh) in rows.iter().zip(heights) {
        let mut x = x0;
        let ch = h * rh;
        for (label, cw) in row.iter() {
            let cw = w * cw;
            cells.push(TitleCell {
                rect: Rect::from_min_max(Point::new(x, y), Point::new(x + cw, y + ch)),
                label: label.to_string(),
                value: s.data_value(label).unwrap_or("").to_string(),
            });
            x += cw;
        }
        y += ch;
    }
    cells
}

/// Slash marks along a connector for pneumatic ("//") and electrical
/// ("///") signal lines: groups of `count` short slashes every `spacing`
/// page units. Returns line segments.
pub fn hatch_marks(path: &[Point], count: usize, spacing: f32, size: f32) -> Vec<[Point; 2]> {
    let mut out = Vec::new();
    if count == 0 || path.len() < 2 {
        return out;
    }
    let total = polyline_length(path);
    if total < size * 2.0 {
        return out;
    }
    let groups = ((total / spacing).floor() as usize).max(1);
    let step = total / (groups as f32 + 1.0);
    let gap = size * 0.6;
    for g in 1..=groups {
        let mid = step * g as f32;
        for k in 0..count {
            let at = mid + (k as f32 - (count as f32 - 1.0) * 0.5) * gap;
            if let Some((p, dir)) = point_along(path, at) {
                let n = Point::new(-dir.y, dir.x);
                // Slanted "/" relative to the line direction.
                let a = p - n * (size * 0.5) - dir * (size * 0.25);
                let b = p + n * (size * 0.5) + dir * (size * 0.25);
                out.push([a, b]);
            }
        }
    }
    out
}

/// Point and unit direction at distance `d` along a polyline.
fn point_along(path: &[Point], d: f32) -> Option<(Point, Vec2)> {
    let mut acc = 0.0;
    for w in path.windows(2) {
        let l = w[0].distance(w[1]);
        if l > 0.0 && acc + l >= d {
            let dir = (w[1] - w[0]).normalized();
            return Some((w[0] + dir * (d - acc).max(0.0), dir));
        }
        acc += l;
    }
    None
}

/// Approximate word wrapping for exporters (on screen the GUI wraps with real
/// font metrics). Average glyph width is estimated as 0.55 × font size.
pub fn wrap_text(text: &str, max_width: f32, font_size: f32) -> Vec<String> {
    let char_w = font_size * 0.55;
    let max_chars = ((max_width / char_w).floor() as usize).max(1);
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let candidate_len = if line.is_empty() { word.chars().count() } else { line.chars().count() + 1 + word.chars().count() };
            if candidate_len > max_chars && !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        out.push(line);
    }
    out
}

/// Estimated width of a single line of text.
pub fn estimate_text_width(line: &str, font_size: f32) -> f32 {
    line.chars().count() as f32 * font_size * 0.55
}

fn rect_overlap_area(a: &Rect, b: &Rect) -> f32 {
    let dx = (a.max.x.min(b.max.x) - a.min.x.max(b.min.x)).max(0.0);
    let dy = (a.max.y.min(b.max.y) - a.min.y.max(b.min.y)).max(0.0);
    dx * dy
}

/// Compute collision-free world-space label centres for visible stream and
/// equipment labels. Labels with a non-zero `text_offset` keep their user
/// position; auto-placed labels avoid blocks, arrowheads, and each other.
pub fn resolve_label_positions(page: &Page) -> std::collections::HashMap<crate::model::ItemId, Point> {
    use crate::model::ItemId;
    use crate::process::StreamRole;
    let mut out: std::collections::HashMap<ItemId, Point> = std::collections::HashMap::new();
    let mut obstacles: Vec<Rect> = Vec::new();
    let mut placed: Vec<Rect> = Vec::new();

    for s in page.shapes.iter().filter(|s| page.layer_visible(s.layer)) {
        obstacles.push(s.bounds().expand(4.0));
    }
    let mut conn_geoms: Vec<(ItemId, Point, Point, Vec2, String, Point)> = Vec::new();
    for c in page.connectors.iter().filter(|c| page.layer_visible(c.layer)) {
        let g = connector_geometry(page, c);
        for a in &g.arrows {
            obstacles.push(Rect::from_center_size(a.points[1], Vec2::new(14.0, 14.0)));
        }
        if let Some(st) = c.stream.as_ref().filter(|s| s.role != StreamRole::Line && !s.name.is_empty()) {
            let n = g.path.len();
            let dir = if n >= 2 { (g.path[n - 1] - g.path[0]).normalized() } else { Point::new(1.0, 0.0) };
            let dir = if dir.length() > 0.01 { dir } else { Point::new(1.0, 0.0) };
            conn_geoms.push((c.id, g.label_pos, c.text_offset, dir, st.name.clone(), g.label_pos + c.text_offset));
        }
    }

    let pick_best = |candidates: &[Point], size: Vec2, obstacles: &[Rect], placed: &[Rect]| -> (Point, Rect) {
        let mut best_pos = candidates[0];
        let mut best_rect = Rect::from_center_size(best_pos, size);
        let mut best_score = f32::INFINITY;
        for &pos in candidates {
            let r = Rect::from_center_size(pos, size);
            let mut score = 0.0;
            for o in obstacles {
                score += rect_overlap_area(&r, o);
            }
            for p in placed {
                score += rect_overlap_area(&r, p) * 2.0;
            }
            if score == 0.0 {
                return (pos, r);
            }
            if score < best_score {
                best_score = score;
                best_pos = pos;
                best_rect = r;
            }
        }
        (best_pos, best_rect)
    };

    // Pass 1: honour manually dragged stream & block labels.
    for (id, _base, off, _dir, name, pos) in &conn_geoms {
        if *off != Point::ZERO {
            let size = Vec2::new(estimate_text_width(name, 10.0).max(14.0) + 8.0, 15.0);
            placed.push(Rect::from_center_size(*pos, size).expand(2.0));
            out.insert(*id, *pos);
        }
    }
    for s in page.shapes.iter().filter(|s| page.layer_visible(s.layer) && s.unit_op.is_some() && !s.text.trim().is_empty()) {
        if s.text_offset != Point::ZERO {
            if let Some(b) = shape_text_blocks(s).first() {
                let pos = s.local_to_world(b.anchor);
                let size = Vec2::new(estimate_text_width(&s.text, s.style.font_size).max(20.0) + 8.0, 14.0);
                placed.push(Rect::from_center_size(pos, size).expand(2.0));
                out.insert(s.id, pos);
            }
        }
    }

    // Pass 2: auto-place stream labels (centred ON the line when clear).
    for (id, base, off, dir, name, _) in &conn_geoms {
        if *off != Point::ZERO {
            continue;
        }
        let size = Vec2::new(estimate_text_width(name, 10.0).max(14.0) + 8.0, 15.0);
        let perp = Point::new(-dir.y, dir.x);
        let candidates = [
            *base,
            *base - *dir * 16.0,
            *base + *dir * 16.0,
            *base - *dir * 32.0,
            *base + *dir * 32.0,
            *base + perp * 15.0,
            *base - perp * 15.0,
            *base + perp * 26.0,
            *base - perp * 26.0,
        ];
        let (pos, rect) = pick_best(&candidates, size, &obstacles, &placed);
        placed.push(rect.expand(2.0));
        out.insert(*id, pos);
    }

    // Pass 3: auto-place block equipment labels (beside/below the block, avoiding streams/labels).
    let mut block_obstacles = obstacles.clone();
    for c in page.connectors.iter().filter(|c| page.layer_visible(c.layer)) {
        for w in page.connector_path(c).windows(2) {
            let r = Rect::from_min_max(w[0].min(w[1]), w[0].max(w[1])).expand(4.0);
            block_obstacles.push(r);
        }
    }
    for s in page.shapes.iter().filter(|s| page.layer_visible(s.layer) && s.unit_op.is_some() && !s.text.trim().is_empty()) {
        if s.text_offset != Point::ZERO {
            continue;
        }
        let size = Vec2::new(estimate_text_width(&s.text, s.style.font_size).max(20.0) + 8.0, 14.0);
        let (hw, hh) = (s.size.x * 0.5, s.size.y * 0.5);
        let below = s.local_to_world(Point::new(0.0, hh + 9.0));
        let above = s.local_to_world(Point::new(0.0, -(hh + 9.0)));
        let right = s.local_to_world(Point::new(hw + size.x * 0.5 + 5.0, 0.0));
        let left = s.local_to_world(Point::new(-(hw + size.x * 0.5 + 5.0), 0.0));
        let candidates = if s.size.y > s.size.x * 1.3 {
            [below, right, left, above]
        } else {
            [below, above, right, left]
        };
        let (pos, rect) = pick_best(&candidates, size, &block_obstacles, &placed);
        placed.push(rect.expand(2.0));
        out.insert(s.id, pos);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Endpoint, ItemId, Routing};

    #[test]
    fn filled_arrow_shortens_line() {
        let page = Page::new("p");
        let c = Connector::new(
            ItemId(1),
            Endpoint::Free { at: Point::new(0.0, 0.0) },
            Endpoint::Free { at: Point::new(100.0, 0.0) },
            Routing::Straight,
        );
        let g = connector_geometry(&page, &c);
        assert_eq!(g.arrows.len(), 1);
        assert_eq!(g.arrows[0].points[1], Point::new(100.0, 0.0));
        assert!(g.line[1].x < 100.0);
        assert_eq!(g.label_pos, Point::new(50.0, 0.0));
    }

    fn crossing_page(jumps: LineJumps) -> Page {
        let mut page = Page::new("p");
        page.setup.line_jumps = jumps;
        page.connectors.push(Connector::new(
            ItemId(1),
            Endpoint::Free { at: Point::new(50.0, -50.0) },
            Endpoint::Free { at: Point::new(50.0, 50.0) },
            Routing::Straight,
        ));
        page.connectors.push(Connector::new(
            ItemId(2),
            Endpoint::Free { at: Point::new(0.0, 0.0) },
            Endpoint::Free { at: Point::new(100.0, 0.0) },
            Routing::Straight,
        ));
        page
    }

    #[test]
    fn later_connector_jumps_over_earlier_one() {
        let page = crossing_page(LineJumps::Arc);
        let first = connector_geometry(&page, &page.connectors[0]);
        assert!(first.jumps.is_empty(), "the first line never jumps");
        let g = connector_geometry(&page, &page.connectors[1]);
        assert_eq!(g.jumps, vec![Point::new(50.0, 0.0)]);
        assert_eq!(g.pieces.len(), 1);
        assert!(g.pieces[0].iter().any(|p| p.y < -4.0), "arc bulges upward");

        let page = crossing_page(LineJumps::Gap);
        let g = connector_geometry(&page, &page.connectors[1]);
        assert_eq!(g.pieces.len(), 2, "gap splits the line");

        let page = crossing_page(LineJumps::None);
        let g = connector_geometry(&page, &page.connectors[1]);
        assert!(g.jumps.is_empty() && g.pieces.len() == 1);
    }

    #[test]
    fn text_blocks_by_position() {
        let mut s = Shape::new(ItemId(1), ShapeKind::Ellipse, Point::ZERO);
        s.text = "FIC-101".into();
        s.text_pos = TextPos::Instrument;
        let b = shape_text_blocks(&s);
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].text.as_str(), b[1].text.as_str()), ("FIC", "101"));
        assert!(b[0].anchor.y < 0.0 && b[1].anchor.y > 0.0);
        s.text_pos = TextPos::Below;
        let b = shape_text_blocks(&s);
        assert!(b[0].anchor.y > s.size.y * 0.5);
        s.text_pos = TextPos::Center;
        assert_eq!(shape_text_blocks(&s)[0].anchor, Point::ZERO);
        s.style.h_align = HAlign::Left;
        s.style.v_align = VAlign::Top;
        s.text_offset = Point::new(5.0, 7.0);
        let b = &shape_text_blocks(&s)[0];
        assert_eq!(b.anchor, Point::new(-s.size.x * 0.5 + 4.0 + 5.0, -s.size.y * 0.5 + 4.0 + 7.0));
        assert_eq!(b.center_for(20.0, 10.0), b.anchor + Point::new(10.0, 5.0));
    }

    #[test]
    fn title_block_cells_cover_the_box() {
        let mut s = Shape::new(ItemId(1), ShapeKind::TitleBlock, Point::ZERO);
        s.set_data("Drawing No.", "PID-100-001");
        let cells = title_block_cells(&s);
        assert_eq!(cells.len(), 11);
        let area: f32 = cells.iter().map(|c| c.rect.width() * c.rect.height()).sum();
        assert!((area - s.size.x * s.size.y).abs() < 1.0);
        assert_eq!(cells.iter().find(|c| c.label == "Drawing No.").unwrap().value, "PID-100-001");
    }

    #[test]
    fn hatches_along_a_line() {
        let path = [Point::new(0.0, 0.0), Point::new(200.0, 0.0)];
        let marks = hatch_marks(&path, 3, 80.0, 8.0);
        assert_eq!(marks.len(), 6); // two groups of three
        assert!(hatch_marks(&path, 0, 80.0, 8.0).is_empty());
        assert_eq!(hatch_marks(&[Point::ZERO, Point::new(30.0, 0.0)], 2, 80.0, 8.0).len(), 2);
    }

    #[test]
    fn wrapping() {
        let lines = wrap_text("Feed pump discharge line", 60.0, 10.0);
        assert!(lines.len() > 1);
        assert_eq!(wrap_text("a\nb", 100.0, 10.0), vec!["a", "b"]);
    }

    #[test]
    fn r10b_arrow_size_and_label_collision_avoidance() {
        use crate::model::{Shape, ShapeKind};
        use crate::process::{Stream, StreamRole, UnitOp, UnitOpKind};
        assert!((arrow_size(1.5) - 8.0).abs() < 1e-4);

        let mut page = Page::new("p");
        let mut blk = Shape::new(ItemId(1), ShapeKind::Rectangle, Point::new(100.0, 100.0));
        blk.size = Vec2::new(60.0, 40.0);
        blk.text = "E-101".into();
        blk.unit_op = Some(UnitOp::new(UnitOpKind::Heater));
        page.shapes.push(blk);

        // Two streams whose midpoints both sit at (100, 100) right on top of the block.
        for (id, name) in [(2, "1"), (3, "2")] {
            let mut c = Connector::new(
                ItemId(id),
                Endpoint::Free { at: Point::new(0.0, 100.0) },
                Endpoint::Free { at: Point::new(200.0, 100.0) },
                Routing::Straight,
            );
            c.stream = Some(Stream::new(StreamRole::Material, name));
            page.connectors.push(c);
        }
        let pos = resolve_label_positions(&page);
        let p1 = pos[&ItemId(2)];
        let p2 = pos[&ItemId(3)];
        let pb = pos[&ItemId(1)];
        assert!(p1.distance(p2) >= 12.0, "stream labels must separate: {p1:?} vs {p2:?}");
        assert!(p1.distance(Point::new(100.0, 100.0)) > 10.0, "stream label should avoid block");
        assert!(pb.distance(p1) >= 10.0 && pb.distance(p2) >= 10.0, "block label should avoid stream labels");

        // Manual offset is preserved.
        page.connector_mut(ItemId(2)).unwrap().text_offset = Point::new(12.0, -18.0);
        let pos2 = resolve_label_positions(&page);
        assert_eq!(pos2[&ItemId(2)], Point::new(112.0, 82.0));
    }
}
