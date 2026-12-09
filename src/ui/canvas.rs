//! The drawing canvas: renders the current page with egui's painter and turns
//! mouse/keyboard input into editor operations.

use super::commands::{Command, Tool};
use super::looks::{target_of, StylePreview, Target};
use flowdraft::flowsheet::{block_badge, block_tag_lines_in, id_text, stream_table, stream_tag_lines_in, Badge, TagField};
use flowdraft::unitset::UnitCtx;
use flowdraft::process::{PortDirection, PortKind, StreamRole, ENERGY_COLOR, MATERIAL_COLOR};
use super::theme::*;
use super::view::View;
use eframe::egui::{
    self, emath::Rot2, epaint::TextShape, text::LayoutJob, vec2, Align, Color32, CursorIcon, FontId, Id, Key, Order,
    Painter, PointerButton, Pos2, Rect, Sense, Shape as EShape, Stroke, StrokeKind, Ui,
};
use super::stencils::{textured_quad, Stencils};
use flowdraft::drawing::{connector_geometry, hatch_marks, shape_text_blocks, text_angle, title_block_cells, TextBlock};
use flowdraft::export::{hatch_size, HATCH_SPACING};
use flowdraft::blocklook::{BlockState, BlockStyle, BodyFill};
use flowdraft::editor::Hit;
use flowdraft::geometry::{self, snap, snap_point, Point, Vec2};
use flowdraft::model::*;
use flowdraft::routing;
use flowdraft::Editor;

/// Grid spacing in page units.
pub const GRID: f32 = 10.0;
const HANDLE_RADIUS: f32 = 5.0;
/// Drawn size of the square selection handles (hit area stays HANDLE_RADIUS).
const HANDLE_SIZE: f32 = 6.0;
/// Smallest canvas label/tag text drawn, in screen pixels; smaller text is left out (R24).
const MIN_LABEL_PX: f32 = 4.0;
/// Thickness of the canvas scroll bars.
pub const SCROLLBAR: f32 = 14.0;
const ROTATE_OFFSET: f32 = 24.0;
const GLUE_RADIUS: f32 = 12.0;

/// Resize handles as (x, y) signs relative to the shape centre.
const HANDLES: [(i8, i8); 8] = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];

#[derive(Clone, Debug, Default)]
pub enum Interaction {
    #[default]
    Idle,
    Pan,
    Move {
        start: Point,
        applied: Vec2,
        anchor_min: Point,
        ids: Vec<ItemId>,
        /// Selection bounds and other shapes' bounds when the drag began
        /// (for smart guides).
        orig_bounds: geometry::Rect,
        others: Vec<geometry::Rect>,
    },
    /// Resizing several shapes (or a group) by its selection box.
    ResizeBox {
        hx: i8,
        hy: i8,
        from: geometry::Rect,
        orig: Vec<Shape>,
        orig_conns: Vec<Connector>,
    },
    /// Dragging a shape's text block by its text handle.
    MoveText {
        id: ItemId,
        start: Point,
        orig: Point,
    },
    Resize {
        id: ItemId,
        hx: i8,
        hy: i8,
        orig: Box<Shape>,
    },
    Rotate {
        id: ItemId,
    },
    RubberBand {
        start: Point,
        current: Point,
        additive: bool,
    },
    NewConnector {
        start: Endpoint,
        start_pos: Point,
        start_shape: Option<ItemId>,
        current: Point,
        routing: Routing,
    },
    MoveEndpoint {
        id: ItemId,
        which: End,
    },
    /// Dragging a guide line already on the page.
    MoveGuide {
        index: usize,
    },
}

enum HandleHit {
    Resize(ItemId, i8, i8),
    Rotate(ItemId),
    Endpoint(ItemId, End),
    BoxResize(i8, i8),
    Text(ItemId),
}

pub struct TextEditState {
    pub id: ItemId,
    pub text: String,
    frames: u32,
    had_focus: bool,
}

pub struct Canvas {
    pub view: View,
    pub interaction: Interaction,
    pub tool: Tool,
    /// Routing used for new connectors drawn from a shape's connection point.
    pub default_routing: Routing,
    pub snap: bool,
    pub show_grid: bool,
    pub fit_pending: bool,
    pub text_edit: Option<TextEditState>,
    /// Shape being dragged from the library panel (a template: kind, size,
    /// style, connection points).
    pub lib_drag: Option<Shape>,
    /// Line type given to new connectors (None = plain default look).
    pub preset: Option<ConnectorPreset>,
    pub cursor_world: Option<Point>,
    /// Format Painter: the style picked up, applied by the next click.
    pub format_painter: Option<Style>,
    /// The master selected in the Shapes window (used by AutoConnect).
    pub quick_master: Option<Shape>,
    /// Connection point selected with the connection point tool.
    pub selected_port: Option<(ItemId, usize)>,
    /// Dynamic grid (smart guides) while dragging.
    pub smart_guides: bool,
    pub show_guides: bool,
    pub show_page_breaks: bool,
    /// Live preview from a hovered gallery item (cleared every frame).
    pub preview: Option<StylePreview>,
    /// View > Connection Points: show the blue x marks.
    pub show_connection_points: bool,
    /// View > AutoConnect: the blue arrows around a hovered shape.
    pub autoconnect: bool,
    /// The guide clicked last (Delete removes it).
    pub selected_guide: Option<usize>,
    /// Ruler & Grid dialog: subdivisions and grid spacing per axis
    /// (0 fine, 1 normal, 2 coarse, 3 fixed) and the fixed minimum spacing.
    pub ruler_density: [u8; 2],
    pub grid_density: [u8; 2],
    pub grid_fixed: f32,
    /// Ruler zero point (page units), display only.
    pub ruler_origin: Point,
    /// Zoom and pan before text auto-zoom, restored when editing ends.
    zoom_restore: Option<(f32, egui::Vec2)>,
    /// Screen area of the mini toolbar shown while editing text.
    mini_rect: Option<Rect>,
    /// Draw new connectors as streams of this role (with the connector tool).
    pub stream_role: Option<StreamRole>,
    /// Results overlays: stream tags (and which values), block status badges.
    pub show_result_tags: bool,
    pub show_badges: bool,
    pub color_scheme: flowdraft::blocklook::ColorScheme,
    pub risol_mode: bool,
    /// Ids of the blocks the engine is solving right now (a spinner is drawn on their badge).
    pub running_blocks: Vec<u64>,
    /// State of each block symbol on the current page, kept between frames (see `refresh_look`).
    look: std::cell::RefCell<BlockLook>,
    /// The block whose required open ports pulse, and when the pulse started (seconds).
    pulse: std::cell::Cell<Option<(ItemId, f64)>>,
    pub tag_fields: Vec<TagField>,
    /// R25: stream tags as one compact line ("30.0 °C | 9.16 kg/cm²(g) | 10000 kg/h") instead of a table.
    pub compact_tags: bool,
    /// Why the last glue was refused (shown in the status bar, then cleared).
    pub glue_refused: Option<String>,
    /// Hint lines shown while dragging (page coordinates).
    smart_hints: Vec<[Point; 2]>,
    /// Set while a Ctrl+drag copy is being moved.
    status_dup: Option<usize>,
    /// Shape showing AutoConnect arrows.
    ac_target: Option<ItemId>,
    /// Pinned hover tooltips (`Ctrl` while hovering pins, clicking empty canvas unpins, R14).
    pinned_tooltips: std::cell::RefCell<Vec<(ItemId, Point)>>,
}

impl Default for Canvas {
    fn default() -> Self {
        Self {
            view: View::default(),
            interaction: Interaction::Idle,
            tool: Tool::Select,
            default_routing: Routing::Orthogonal,
            snap: true,
            show_grid: false,
            fit_pending: true,
            text_edit: None,
            lib_drag: None,
            preset: None,
            cursor_world: None,
            format_painter: None,
            quick_master: None,
            selected_port: None,
            smart_guides: true,
            show_guides: true,
            show_page_breaks: true,
            preview: None,
            show_connection_points: true,
            autoconnect: true,
            selected_guide: None,
            ruler_density: [1, 1],
            grid_density: [1, 1],
            grid_fixed: 10.0,
            ruler_origin: Point::ZERO,
            zoom_restore: None,
            mini_rect: None,
            stream_role: None,
            show_result_tags: false,
            show_badges: true,
            color_scheme: flowdraft::blocklook::ColorScheme::Standard,
            risol_mode: false,
            running_blocks: Vec::new(),
            look: Default::default(),
            pulse: std::cell::Cell::new(None),
            tag_fields: vec![TagField::Temperature, TagField::Pressure, TagField::MassFlow],
            compact_tags: false,
            glue_refused: None,
            smart_hints: Vec::new(),
            status_dup: None,
            ac_target: None,
            pinned_tooltips: std::cell::RefCell::new(Vec::new()),
        }
    }
}

/// Smart guides: snap the moving box to other shapes' edges/centres and to
/// equal spacing between neighbours. Returns per-axis corrections and the
/// hint lines to show.
fn smart_snap(b: geometry::Rect, others: &[geometry::Rect], reach: f32) -> (Option<f32>, Option<f32>, Vec<[Point; 2]>) {
    let mut hints = Vec::new();
    let mut best: [Option<(f32, f32, geometry::Rect)>; 2] = [None, None];
    for o in others {
        for (axis, mine, theirs) in [
            (0usize, [b.min.x, b.center().x, b.max.x], [o.min.x, o.center().x, o.max.x]),
            (1, [b.min.y, b.center().y, b.max.y], [o.min.y, o.center().y, o.max.y]),
        ] {
            for m in mine {
                for t in theirs {
                    let d = t - m;
                    if d.abs() < reach && best[axis].is_none_or(|x| d.abs() < x.0.abs()) {
                        best[axis] = Some((d, t, *o));
                    }
                }
            }
        }
    }
    let mut dx = best[0].map(|x| x.0);
    let mut dy = best[1].map(|x| x.0);
    if let Some((_, x, o)) = best[0] {
        let y0 = b.min.y.min(o.min.y) - 10.0;
        let y1 = b.max.y.max(o.max.y) + 10.0;
        hints.push([Point::new(x, y0), Point::new(x, y1)]);
    }
    if let Some((_, y, o)) = best[1] {
        let x0 = b.min.x.min(o.min.x) - 10.0;
        let x1 = b.max.x.max(o.max.x) + 10.0;
        hints.push([Point::new(x0, y), Point::new(x1, y)]);
    }
    // Equal spacing between the nearest neighbours on each side.
    if dx.is_none() {
        let row: Vec<&geometry::Rect> = others.iter().filter(|o| o.max.y > b.min.y && o.min.y < b.max.y).collect();
        let left = row.iter().filter(|o| o.max.x <= b.min.x).max_by(|a, c| a.max.x.total_cmp(&c.max.x));
        let right = row.iter().filter(|o| o.min.x >= b.max.x).min_by(|a, c| a.min.x.total_cmp(&c.min.x));
        if let (Some(l), Some(r)) = (left, right) {
            let d = ((r.min.x - b.max.x) - (b.min.x - l.max.x)) * 0.5;
            if d.abs() < reach {
                dx = Some(d);
                let y = b.center().y;
                hints.push([Point::new(l.max.x, y), Point::new(b.min.x + d, y)]);
                hints.push([Point::new(b.max.x + d, y), Point::new(r.min.x, y)]);
            }
        }
    }
    if dy.is_none() {
        let col: Vec<&geometry::Rect> = others.iter().filter(|o| o.max.x > b.min.x && o.min.x < b.max.x).collect();
        let up = col.iter().filter(|o| o.max.y <= b.min.y).max_by(|a, c| a.max.y.total_cmp(&c.max.y));
        let down = col.iter().filter(|o| o.min.y >= b.max.y).min_by(|a, c| a.min.y.total_cmp(&c.min.y));
        if let (Some(u), Some(dn)) = (up, down) {
            let d = ((dn.min.y - b.max.y) - (b.min.y - u.max.y)) * 0.5;
            if d.abs() < reach {
                dy = Some(d);
                let x = b.center().x;
                hints.push([Point::new(x, u.max.y), Point::new(x, b.min.y + d)]);
                hints.push([Point::new(x, b.max.y + d), Point::new(x, dn.min.y)]);
            }
        }
    }
    (dx, dy, hints)
}

fn font_px(size: f32, zoom: f32) -> f32 {
    ((size * zoom) * 2.0).round() / 2.0
}/// How far a moving selection is pulled so its left/centre/right (or
/// top/middle/bottom) edge lands on a guide within `reach` page units.
fn guide_pull(guides: &[Guide], min: Point, size: Vec2, reach: f32) -> Vec2 {
    let mut pull = Vec2::ZERO;
    let mut best_x = reach;
    let mut best_y = reach;
    for g in guides {
        if g.vertical {
            for edge in [min.x, min.x + size.x * 0.5, min.x + size.x] {
                let d = g.pos - edge;
                if d.abs() < best_x {
                    best_x = d.abs();
                    pull.x = d;
                }
            }
        } else {
            for edge in [min.y, min.y + size.y * 0.5, min.y + size.y] {
                let d = g.pos - edge;
                if d.abs() < best_y {
                    best_y = d.abs();
                    pull.y = d;
                }
            }
        }
    }
    pull
}

/// What is known about the block symbols of the current page: their states (only symbols with a fillable body) and the
/// two view settings. Recomputed when the document changes, not every frame.
#[derive(Default)]
struct BlockLook {
    sig: Option<(usize, usize, usize, u64, bool, usize, usize, u64)>,
    on: bool,
    has_results: bool,
    style: BlockStyle,
    states: std::collections::HashMap<ItemId, BlockState>,
    stream_colors: std::collections::HashMap<ItemId, Color32>,
}

fn spec_signature(ed: &Editor, page: &flowdraft::model::Page) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ed.doc.components.len().hash(&mut h);
    ed.doc.environment.property_package.hash(&mut h);
    ed.doc.results_stale.hash(&mut h);
    for c in &page.connectors {
        c.id.0.hash(&mut h);
        c.start.attached_shape().map(|id| id.0).hash(&mut h);
        c.end.attached_shape().map(|id| id.0).hash(&mut h);
        if let Some(st) = &c.stream {
            st.specs.intensive_spec_count().hash(&mut h);
            st.specs.has_flow_spec().hash(&mut h);
            st.specs.composition.len().hash(&mut h);
            (st.specs.composition_sum() * 1e6).round().to_bits().hash(&mut h);
        }
    }
    for s in &page.shapes {
        if let Some(op) = &s.unit_op {
            s.id.0.hash(&mut h);
            for p in &op.params {
                p.value.hash(&mut h);
                p.calculated.hash(&mut h);
            }
        }
    }
    h.finish()
}

impl Canvas {
    /// Bring the block and stream states up to date for this page. The flowsheet check runs only when the document changed.
    fn refresh_look(&self, ed: &Editor, st: &Stencils) {
        let mut look = self.look.borrow_mut();
        look.on = ed.doc.state_colours;
        look.has_results = ed.doc.results.is_some();
        look.style = ed.doc.block_style;
        let page = ed.page();
        let s_sig = spec_signature(ed, page);
        let sig = (
            ed.history.undo_len(),
            ed.history.redo_len(),
            ed.page_index(),
            ed.doc.next_id,
            ed.doc.results.is_some(),
            ed.doc.results.as_ref().map_or(0, |r| r.blocks.len() + r.streams.len()),
            page.shapes.len() + page.connectors.len(),
            s_sig,
        );
        if look.sig == Some(sig) {
            return;
        }
        look.sig = Some(sig);
        look.states.clear();
        look.stream_colors.clear();
        let issues = flowdraft::check::check_flowsheet(&ed.doc, Some(ed.page_index()));
        let errors = flowdraft::blocklook::error_targets(&issues);
        let green = Color32::from_rgb(0x1F, 0x6F, 0x43);
        let red = Color32::from_rgb(0xB4, 0x23, 0x18);
        let amber = Color32::from_rgb(0xB5, 0x47, 0x08);
        for c in &page.connectors {
            if c.stream.as_ref().is_some_and(|s| s.role == StreamRole::Material) {
                let col = if let Some(res) = &ed.doc.results {
                    if errors.contains(&c.id) || res.streams.get(&id_text(c.id)).is_none() {
                        red
                    } else if ed.doc.results_stale {
                        amber
                    } else {
                        green
                    }
                } else if flowdraft::blocklook::stream_is_specified(c, &errors) {
                    green
                } else {
                    red
                };
                look.stream_colors.insert(c.id, col);
            }
        }
        // In RiSol mode every block symbol shows its state (D10, R24-C), with or without a fillable body.
        let risol = self.risol_mode;
        let bodies: Vec<&Shape> = page
            .shapes
            .iter()
            .filter(|s| s.unit_op.is_some() && matches!(&s.kind, ShapeKind::Stencil(id) if risol || st.lib.get(id).is_some_and(|d| d.has_body)))
            .collect();
        if bodies.is_empty() {
            return;
        }
        for s in bodies {
            if let Some(mut state) = flowdraft::blocklook::block_state(&ed.doc, page, s, &errors) {
                // R24-C: red until the block's DOF is 0 (the same count its page shows), then green.
                if risol && flowdraft::check::block_dof_remaining(page, s.id) != 0 && !matches!(state, BlockState::Failed) {
                    state = BlockState::Spec;
                }
                look.states.insert(s.id, state);
            }
        }
    }

    /// Are block symbols drawn with state colours (as of the last frame)?
    pub fn state_colours_on(&self) -> bool {
        self.look.borrow().on
    }

    /// The state of a block symbol on the current page (None for any other shape).
    pub fn block_state_of(&self, id: ItemId) -> Option<BlockState> {
        self.look.borrow().states.get(&id).copied()
    }

    pub fn fit(&mut self, ed: &Editor) {
        // "Fit page" shows the sheet, not just the drawing on it.
        let extent = ed.page().setup.extent(None);
        if extent.width() > 0.0 && extent.height() > 0.0 {
            self.view.fit(extent);
        } else {
            self.view.zoom = 1.0;
            self.view.pan = vec2(40.0, 40.0);
        }
    }

    /// R24-E "Fit all": the page and everything drawn on or off it.
    pub fn fit_all(&mut self, ed: &Editor) {
        let page = ed.page();
        let mut b = page.page_rect();
        if let Some(c) = page.content_bounds() {
            b = b.union(&c);
        }
        self.view.fit(b.expand(12.0));
    }

    /// Centre of the visible page area (where "add shape" puts new shapes).
    /// Scroll so that page point `p` is in the middle of the view.
    pub fn center_on(&mut self, p: Point) {
        self.view.pan = self.view.rect.size() * 0.5 - vec2(p.x, p.y) * self.view.zoom;
    }

    pub fn visible_center(&self) -> Point {
        self.view.visible_world().center()
    }

    pub fn grid(&self) -> f32 {
        if self.snap {
            GRID
        } else {
            0.0
        }
    }

    pub fn cancel(&mut self) {
        self.interaction = Interaction::Idle;
        self.lib_drag = None;
    }

    pub fn begin_text_edit(&mut self, ed: &Editor, id: ItemId) {
        let (text, size, at) = match ed.page().item(id) {
            Some(ItemRef::Shape(s)) => (s.text.clone(), s.style.font_size, s.center),
            Some(ItemRef::Connector(c)) => (c.text.clone(), c.style.font_size, connector_geometry(ed.page(), c).label_pos),
            None => return,
        };
        // Text auto-zoom: small text is zoomed to a readable size while it is
        // edited, and the view goes back when editing ends.
        if size * self.view.zoom < 8.0 && self.zoom_restore.is_none() {
            self.zoom_restore = Some((self.view.zoom, self.view.pan));
            let anchor = self.view.to_screen(at);
            self.view.zoom_at(anchor, 12.0 / (size * self.view.zoom).max(0.5));
        }
        self.text_edit = Some(TextEditState { id, text, frames: 0, had_focus: false });
    }

    // ------------------------------------------------------------------
    // Frame entry point
    // ------------------------------------------------------------------

    pub fn show(&mut self, ui: &mut Ui, ed: &mut Editor, cmds: &mut Vec<Command>, stencils: &mut Stencils) {
        let full = ui.available_rect_before_wrap();
        let area = Rect::from_min_max(full.min, full.max - vec2(SCROLLBAR, SCROLLBAR));
        let resp = ui.allocate_rect(area, Sense::click_and_drag());
        let painter = ui.painter_at(area);
        self.view.rect = resp.rect;
        self.scrollbars(ui, ed, full);
        if self.fit_pending {
            self.fit_pending = false;
            self.fit(ed);
        }
        let ctx = ui.ctx().clone();
        let hover = ctx.input(|i| i.pointer.hover_pos()).filter(|p| resp.rect.contains(*p));
        self.cursor_world = hover.map(|p| self.view.to_world(p));
        let (mods, space_down, scroll, released) =
            ctx.input(|i| (i.modifiers, i.key_down(Key::Space), i.raw_scroll_delta, i.pointer.primary_released()));
        let typing = ctx.wants_keyboard_input();
        let space_pan = space_down && !typing;

        // Zoom with the wheel, horizontal scroll with Shift+wheel - only when the
        // wheel is over the canvas itself, never over a window or pane on top (R24-F).
        let wheel_here = hover.filter(|hp| resp.contains_pointer() && ctx.layer_id_at(*hp).is_none_or(|l| l == ui.layer_id()));
        if let Some(hp) = wheel_here {
            if scroll != egui::Vec2::ZERO {
                if mods.shift {
                    self.view.pan.x += scroll.x;
                } else if scroll.y != 0.0 {
                    self.view.zoom_at(hp, (scroll.y * 0.003).exp());
                }
            }
        }

        // Middle-button panning.
        if resp.dragged_by(PointerButton::Middle) {
            self.view.pan += resp.drag_delta();
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        }

        // Primary-button interactions.
        if resp.drag_started_by(PointerButton::Primary) {
            let origin = ctx.input(|i| i.pointer.press_origin()).unwrap_or(resp.rect.center());
            if space_pan {
                self.interaction = Interaction::Pan;
            } else {
                self.begin_drag(ed, origin, mods);
            }
        }
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                if matches!(self.interaction, Interaction::Pan) {
                    self.view.pan += resp.drag_delta();
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
                } else {
                    self.update_drag(ed, p, mods);
                }
            }
        }
        if resp.drag_stopped() {
            self.finish_drag(ed, mods);
        }

        // Clicks.
        if resp.clicked() && !space_pan {
            if let Some(p) = resp.interact_pointer_pos() {
                self.handle_click(ed, p, mods, cmds);
            }
        }
        if resp.double_clicked() && self.tool == Tool::Select {
            if let Some(p) = resp.interact_pointer_pos() {
                if let Some(hit) = ed.hit_test(self.view.to_world(p), self.view.px(5.0)) {
                    ed.select(hit.id(), false);
                    let is_process_item = self.risol_mode
                        && (ed.page().connector(hit.id()).is_some_and(|c| c.stream.is_some())
                            || ed.page().shape(hit.id()).is_some_and(|s| s.unit_op.is_some()));
                    if is_process_item {
                        cmds.push(Command::OpenProjectViewer);
                    } else {
                        self.begin_text_edit(ed, hit.id());
                    }
                }
            }
        }
        if resp.secondary_clicked() {
            if let Some(p) = resp.interact_pointer_pos() {
                if let Some(hit) = ed.hit_test(self.view.to_world(p), self.view.px(5.0)) {
                    if !ed.is_selected(hit.id()) {
                        ed.select(hit.id(), false);
                    }
                } else if let Some(i) = self.guide_at(ed, p) {
                    cmds.push(Command::RemoveGuide(i));
                }
            }
        }
        let has_sel = !ed.selection().is_empty();
        let shape_count = ed.selected_shape_ids().len();
        resp.context_menu(|ui| {
            context_menu(ui, has_sel, shape_count, ed.clipboard().is_some(), cmds);
            if ed.selection().len() == 1 {
                if let Some(c) = ed.page().connector(ed.selection()[0]).filter(|c| c.stream.is_some()) {
                    ui.separator();
                    let label = if c.show_callout { "Hide data table" } else { "Show data table" };
                    if ui.button(label).clicked() {
                        cmds.push(Command::ToggleStreamCallout(c.id.0));
                        ui.close_menu();
                    }
                    let plain_label = if c.callout_plain { "Use detailed result box" } else { "Plain-text result box" };
                    if ui.button(plain_label).clicked() {
                        cmds.push(Command::ToggleStreamCalloutPlain(c.id.0));
                        ui.close_menu();
                    }
                } else if let Some(s) = ed.page().shape(ed.selection()[0]).filter(|s| s.unit_op.is_some()) {
                    ui.separator();
                    let label = if s.show_callout { "Hide data table" } else { "Show data table" };
                    if ui.button(label).clicked() {
                        cmds.push(Command::ToggleStreamCallout(s.id.0));
                        ui.close_menu();
                    }
                }
            }
            if let Some(gi) = resp.hover_pos().and_then(|p| self.guide_at(ed, p)) {
                ui.separator();
                if ui.button("Delete this guide").clicked() {
                    cmds.push(Command::RemoveGuide(gi));
                    ui.close_menu();
                }
            }
            if !ed.page().guides.is_empty() {
                ui.separator();
                if ui.button("Delete all guides").clicked() {
                    for i in (0..ed.page().guides.len()).rev() {
                        cmds.push(Command::RemoveGuide(i));
                    }
                    ui.close_menu();
                }
            }
        });

        // AutoConnect: which shape shows the four arrows.
        self.ac_target = match (&self.interaction, hover, self.tool) {
            (Interaction::Idle, Some(hp), Tool::Select) if self.format_painter.is_none() && self.autoconnect => {
                let w = self.view.to_world(hp);
                let keep = self
                    .ac_target
                    .filter(|id| ed.page().shape(*id).is_some_and(|s| s.bounds().expand(self.view.px(34.0)).contains(w)));
                keep.or_else(|| {
                    ed.shape_at(w, 0.0)
                        .filter(|id| ed.page().shape(*id).is_some_and(|s| !matches!(s.kind, ShapeKind::Container | ShapeKind::TitleBlock)))
                })
            }
            _ => None,
        };

        // Shape dropped from the library (onto an AutoConnect arrow: connect it).
        if let Some(template) = self.lib_drag.clone() {
            if released {
                if let Some(hp) = hover {
                    let w = self.view.to_world(hp);
                    match self.autoconnect_hit_any(ed, hp) {
                        Some((sid, k)) => {
                            ed.autoconnect(sid, flowdraft::editor::AUTOCONNECT_DIRS[k], Some(&template));
                        }
                        None => {
                            let hit_stream = if template.unit_op.is_some() {
                                match ed.hit_test(w, self.view.px(8.0)) {
                                    Some(flowdraft::editor::Hit::Connector(cid))
                                        if ed.page().connector(cid).and_then(|c| c.stream.as_ref()).is_some_and(|s| s.role == StreamRole::Material) =>
                                    {
                                        Some(cid)
                                    }
                                    _ => None,
                                }
                            } else {
                                None
                            };
                            if let Some(cid) = hit_stream {
                                if ed.split_stream_with_block(cid, &template, w, self.grid()).is_err() {
                                    ed.add_shape_template(&template, w, self.grid());
                                }
                            } else {
                                ed.add_shape_template(&template, w, self.grid());
                            }
                        }
                    }
                    self.tool = Tool::Select;
                }
                self.lib_drag = None;
            }
        }

        // Cursor feedback.
        if let (Some(hp), Interaction::Idle) = (hover, &self.interaction) {
            if space_pan {
                ctx.set_cursor_icon(CursorIcon::Grab);
            } else if let Some(h) = self.handle_at(ed, hp) {
                ctx.set_cursor_icon(match h {
                    HandleHit::Resize(_, hx, hy) => match (hx, hy) {
                        (0, _) => CursorIcon::ResizeVertical,
                        (_, 0) => CursorIcon::ResizeHorizontal,
                        (x, y) if x == y => CursorIcon::ResizeNwSe,
                        _ => CursorIcon::ResizeNeSw,
                    },
                    HandleHit::Rotate(_) => CursorIcon::Alias,
                    HandleHit::Endpoint(..) => CursorIcon::Crosshair,
                    HandleHit::BoxResize(hx, hy) => match (hx, hy) {
                        (0, _) => CursorIcon::ResizeVertical,
                        (_, 0) => CursorIcon::ResizeHorizontal,
                        (x, y) if x == y => CursorIcon::ResizeNwSe,
                        _ => CursorIcon::ResizeNeSw,
                    },
                    HandleHit::Text(_) => CursorIcon::Move,
                });
            } else if self.format_painter.is_some() {
                ctx.set_cursor_icon(CursorIcon::Copy);
            } else if self.tool == Tool::Text {
                ctx.set_cursor_icon(CursorIcon::Text);
            } else if self.autoconnect_hit(ed, hp).is_some() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            } else if matches!(self.tool, Tool::Connector(_) | Tool::ConnectionPoint) || self.connection_point_at(ed, hp).is_some() {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
            } else if ed.hit_test(self.view.to_world(hp), self.view.px(5.0)).is_some() {
                ctx.set_cursor_icon(CursorIcon::Move);
            }
        }

        self.paint(&painter, ed, hover, stencils);
    }

    // ------------------------------------------------------------------
    // Interaction
    // ------------------------------------------------------------------

    fn handle_at(&self, ed: &Editor, screen: Pos2) -> Option<HandleHit> {
        let sel = ed.selection();
        if sel.len() > 1 {
            let b = self.selection_box(ed)?;
            for (hx, hy) in HANDLES {
                if self.box_handle_pos(b, hx, hy).distance(screen) <= HANDLE_RADIUS + 2.0 {
                    return Some(HandleHit::BoxResize(hx, hy));
                }
            }
            return None;
        }
        if sel.len() != 1 {
            return None;
        }
        let page = ed.page();
        if let Some(s) = page.shape(sel[0]) {
            if let Some(tp) = self.text_handle_pos(s) {
                if tp.distance(screen) <= HANDLE_RADIUS + 1.0 {
                    return Some(HandleHit::Text(s.id));
                }
            }
            if self.rotate_handle_pos(s).distance(screen) <= HANDLE_RADIUS + 3.0 {
                return Some(HandleHit::Rotate(s.id));
            }
            for (hx, hy) in HANDLES {
                if self.resize_handle_pos(s, hx, hy).distance(screen) <= HANDLE_RADIUS + 2.0 {
                    return Some(HandleHit::Resize(s.id, hx, hy));
                }
            }
        }
        if let Some(c) = page.connector(sel[0]) {
            if let Some(st) = c.stream.as_ref().filter(|s| s.role != StreamRole::Line && !s.name.is_empty()) {
                let lp = flowdraft::drawing::resolve_label_positions(page).get(&c.id).copied().unwrap_or_else(|| connector_geometry(page, c).label_pos + c.text_offset);
                let sp = self.view.to_screen(lp);
                let hit_w = (flowdraft::drawing::estimate_text_width(&st.name, 10.0) + 12.0).max(24.0) * 0.5;
                if (screen.x - sp.x).abs() <= hit_w && (screen.y - sp.y).abs() <= 10.0 {
                    return Some(HandleHit::Text(c.id));
                }
            }
            let path = page.connector_path(c);
            if let (Some(a), Some(b)) = (path.first(), path.last()) {
                if self.view.to_screen(*b).distance(screen) <= HANDLE_RADIUS + 3.0 {
                    return Some(HandleHit::Endpoint(c.id, End::End));
                }
                if self.view.to_screen(*a).distance(screen) <= HANDLE_RADIUS + 3.0 {
                    return Some(HandleHit::Endpoint(c.id, End::Start));
                }
            }
        }
        None
    }

    /// Bounding box of the selected shapes (page coordinates).
    fn selection_box(&self, ed: &Editor) -> Option<geometry::Rect> {
        let page = ed.page();
        ed.selection().iter().filter_map(|id| page.shape(*id)).map(|s| s.bounds()).reduce(|a, b| a.union(&b))
    }

    fn box_handle_pos(&self, b: geometry::Rect, hx: i8, hy: i8) -> Pos2 {
        let c = b.center();
        self.view.to_screen(Point::new(c.x + hx as f32 * b.width() * 0.5, c.y + hy as f32 * b.height() * 0.5))
    }

    /// The text handle: a small yellow square at the shape's text block.
    pub fn text_handle_pos(&self, s: &Shape) -> Option<Pos2> {
        let b = shape_text_blocks(s).into_iter().next()?;
        if s.kind == ShapeKind::TextBox {
            return None;
        }
        Some(self.view.to_screen(s.local_to_world(b.anchor)) + vec2(0.0, -9.0))
    }

    /// AutoConnect arrow positions (up, right, down, left) for a shape.
    fn autoconnect_arrows(&self, s: &Shape) -> [Pos2; 4] {
        let b = s.bounds();
        let c = b.center();
        let gap = 16.0;
        [
            self.view.to_screen(Point::new(c.x, b.min.y)) + vec2(0.0, -gap),
            self.view.to_screen(Point::new(b.max.x, c.y)) + vec2(gap, 0.0),
            self.view.to_screen(Point::new(c.x, b.max.y)) + vec2(0.0, gap),
            self.view.to_screen(Point::new(b.min.x, c.y)) + vec2(-gap, 0.0),
        ]
    }

    /// The AutoConnect arrow under `screen`, if any (shape, direction index).
    pub fn autoconnect_hit(&self, ed: &Editor, screen: Pos2) -> Option<(ItemId, usize)> {
        let id = self.ac_target?;
        let s = ed.page().shape(id)?;
        self.autoconnect_arrows(s).iter().position(|a| a.distance(screen) <= 9.0).map(|k| (id, k))
    }

    /// Like [`autoconnect_hit`] but for any shape (dropping from the Shapes window).
    fn autoconnect_hit_any(&self, ed: &Editor, screen: Pos2) -> Option<(ItemId, usize)> {
        let w = self.view.to_world(screen);
        let page = ed.page();
        page.shapes.iter().rev().filter(|s| s.bounds().expand(self.view.px(30.0)).contains(w)).find_map(|s| {
            self.autoconnect_arrows(s).iter().position(|a| a.distance(screen) <= 10.0).map(|k| (s.id, k))
        })
    }

    /// Where a connector end dropped at `w` glues: a connection point near
    /// it (point glue), else the shape under it (dynamic glue).
    /// Where a stream end dropped at `w` glues: a nearby connection point; or, on a block's body, its first free port that fits
    /// the stream (direction and kind); or the whole shape.
    fn drop_endpoint(&self, ed: &Editor, w: Point, exclude: Option<ItemId>, role: StreamRole, which: End) -> Option<Endpoint> {
        if let Some((sid, i, _)) = ed.nearest_connection_point(w, self.view.px(GLUE_RADIUS), exclude) {
            return Some(Endpoint::Attached { shape: sid, point: i });
        }
        let sid = ed.shape_at(w, 0.0)?;
        if Some(sid) == exclude {
            return None;
        }
        Some(match ed.free_port_for_drop(sid, role, which) {
            Some(point) => Endpoint::Attached { shape: sid, point },
            None => Endpoint::Dynamic { shape: sid },
        })
    }

    fn handle_click(&mut self, ed: &mut Editor, p: Pos2, mods: egui::Modifiers, cmds: &mut Vec<Command>) {
        let w = self.view.to_world(p);
        if let Some((sid, k)) = self.autoconnect_hit(ed, p) {
            if ed.page().shape(sid).is_some_and(|s| !s.contains(w)) {
                cmds.push(Command::AutoConnect(sid, k));
                return;
            }
        }
        let hit = ed.hit_test(w, self.view.px(5.0));
        if hit.is_none() {
            self.pinned_tooltips.borrow_mut().clear();
        }
        if let Some(style) = self.format_painter.take() {
            if let Some(h) = hit {
                let targets = match ed.page().group_of(h.id()) {
                    Some(g) => ed.page().group_members(g),
                    None => vec![h.id()],
                };
                ed.paint_style(&style, &targets);
            }
            return;
        }
        match self.tool {
            Tool::Text => {
                match hit {
                    Some(h) => {
                        ed.select(h.id(), false);
                        self.begin_text_edit(ed, h.id());
                    }
                    None => {
                        let id = ed.add_shape_snapped(ShapeKind::TextBox, w, self.grid());
                        ed.page_mut_live().shape_mut(id).unwrap().text.clear();
                        self.begin_text_edit(ed, id);
                    }
                }
                return;
            }
            Tool::ConnectionPoint => {
                if mods.command {
                    let target = ed.shape_at(w, 0.0).or_else(|| ed.selected_shape_ids().first().copied());
                    if let Some(sid) = target {
                        if let Some(i) = ed.add_port(sid, w) {
                            self.selected_port = Some((sid, i));
                            ed.set_selection(vec![sid]);
                        }
                    }
                } else if let Some((sid, i, _)) = ed.nearest_connection_point(w, self.view.px(7.0), None) {
                    self.selected_port = Some((sid, i));
                    ed.set_selection(vec![sid]);
                } else {
                    self.selected_port = None;
                    match hit {
                        Some(h) => ed.select(h.id(), false),
                        None => ed.clear_selection(),
                    }
                }
                return;
            }
            _ => {}
        }
        self.selected_guide = None;
        match hit {
            Some(h) => ed.click_select(h.id(), mods.command),
            None => {
                if let Some(g) = self.guide_at(ed, p).filter(|_| self.show_guides) {
                    ed.clear_selection();
                    self.selected_guide = Some(g);
                } else if !mods.command {
                    ed.clear_selection();
                }
            }
        }
    }

    pub fn resize_handle_pos(&self, s: &Shape, hx: i8, hy: i8) -> Pos2 {
        let local = Point::new(hx as f32 * s.size.x * 0.5, hy as f32 * s.size.y * 0.5);
        self.view.to_screen(s.local_to_world(local))
    }

    pub fn rotate_handle_pos(&self, s: &Shape) -> Pos2 {
        let local = Point::new(0.0, -s.size.y * 0.5 - self.view.px(ROTATE_OFFSET));
        self.view.to_screen(s.local_to_world(local))
    }

    /// A connection point of the shape under/near the cursor, within a few pixels.
    fn connection_point_at(&self, ed: &Editor, screen: Pos2) -> Option<(ItemId, usize, Point)> {
        let w = self.view.to_world(screen);
        let (id, i, p) = ed.nearest_connection_point(w, self.view.px(6.0), None)?;
        Some((id, i, p))
    }

    /// The guide line under the cursor (within a few pixels), by index.
    fn guide_at(&self, ed: &Editor, screen: Pos2) -> Option<usize> {
        let w = self.view.to_world(screen);
        let reach = self.view.px(5.0);
        ed.page()
            .guides
            .iter()
            .position(|g| {
                let d = if g.vertical { (w.x - g.pos).abs() } else { (w.y - g.pos).abs() };
                d <= reach
            })
    }

    /// Where a connector end dropped at `w` should glue to, if anywhere:
    /// a nearby connection point, or - when dropped on a shape's body - the
    /// shape's connection point facing `toward` (the line's other end).
    fn glue_target(&self, ed: &Editor, w: Point, exclude: Option<ItemId>, toward: Option<Point>) -> Option<(ItemId, usize, Point)> {
        if let Some(t) = ed.nearest_connection_point(w, self.view.px(GLUE_RADIUS), exclude) {
            return Some(t);
        }
        let sid = ed.shape_at(w, 0.0)?;
        if Some(sid) == exclude {
            return None;
        }
        let s = ed.page().shape(sid)?;
        s.connection_points()
            .into_iter()
            .enumerate()
            .min_by(|a, b| {
                let t = toward.unwrap_or(w);
                a.1.distance(t).total_cmp(&b.1.distance(t))
            })
            .map(|(i, p)| (sid, i, p))
    }

    /// The far end of the line being drawn or re-attached, if any.
    fn line_source(&self, ed: &Editor) -> Option<Point> {
        match &self.interaction {
            Interaction::NewConnector { start_pos, .. } => Some(*start_pos),
            Interaction::MoveEndpoint { id, which } => {
                let page = ed.page();
                let path = page.connector_path(page.connector(*id)?);
                match which {
                    End::Start => path.last().copied(),
                    End::End => path.first().copied(),
                }
            }
            _ => None,
        }
    }

    fn free_point(&self, w: Point, mods: egui::Modifiers) -> Point {
        if self.snap && !mods.alt {
            snap_point(w, GRID)
        } else {
            w
        }
    }

    fn begin_drag(&mut self, ed: &mut Editor, origin: Pos2, mods: egui::Modifiers) {
        let w = self.view.to_world(origin);
        if let Some(h) = self.handle_at(ed, origin) {
            ed.checkpoint();
            self.interaction = match h {
                HandleHit::Rotate(id) => Interaction::Rotate { id },
                HandleHit::Resize(id, hx, hy) => {
                    let orig = Box::new(ed.page().shape(id).cloned().expect("handle of an existing shape"));
                    Interaction::Resize { id, hx, hy, orig }
                }
                HandleHit::Endpoint(id, which) => Interaction::MoveEndpoint { id, which },
                HandleHit::BoxResize(hx, hy) => {
                    let page = ed.page();
                    let sel = ed.selection().to_vec();
                    let orig: Vec<Shape> = page.shapes.iter().filter(|s| sel.contains(&s.id)).cloned().collect();
                    let orig_conns: Vec<Connector> = page.connectors.iter().filter(|c| sel.contains(&c.id)).cloned().collect();
                    let from = self.selection_box(ed).unwrap_or(geometry::Rect::from_min_max(w, w));
                    Interaction::ResizeBox { hx, hy, from, orig, orig_conns }
                }
                HandleHit::Text(id) => {
                    let orig = ed.page().shape(id).map(|s| s.text_offset).or_else(|| ed.page().connector(id).map(|c| c.text_offset)).unwrap_or(Point::ZERO);
                    Interaction::MoveText { id, start: w, orig }
                }
            };
            return;
        }
        if matches!(self.tool, Tool::Text | Tool::ConnectionPoint) || self.format_painter.is_some() {
            self.interaction = Interaction::RubberBand { start: w, current: w, additive: mods.command };
            return;
        }

        let tool_routing = match self.tool {
            Tool::Connector(r) => Some(r),
            _ => None,
        };
        let cp = self.connection_point_at(ed, origin);
        if tool_routing.is_some() || cp.is_some() {
            let routing = tool_routing.unwrap_or(self.default_routing);
            let target = cp.or_else(|| self.glue_target(ed, w, None, None));
            // Starting a stream on a block's body: its first free outlet that fits the stream.
            let target = match (cp, target, self.stream_role) {
                (None, Some((sid, _, _)), Some(role)) if tool_routing.is_some() => match ed.free_port_for_drop(sid, role, End::Start) {
                    Some(i) => ed.page().shape(sid).and_then(|s| s.connection_point(i)).map(|p| (sid, i, p)).or(target),
                    None => target,
                },
                _ => target,
            };
            let (start, start_pos, start_shape) = match target {
                Some((sid, i, p)) => (Endpoint::Attached { shape: sid, point: i }, p, Some(sid)),
                None => {
                    let p = self.free_point(w, mods);
                    (Endpoint::Free { at: p }, p, None)
                }
            };
            self.interaction = Interaction::NewConnector { start, start_pos, start_shape, current: w, routing };
            return;
        }

        let hit = ed.hit_test(w, self.view.px(5.0));
        if hit.is_none() {
            self.pinned_tooltips.borrow_mut().clear();
        }
        if let (None, Some(g)) = (&hit, self.guide_at(ed, origin).filter(|_| self.show_guides && self.tool == Tool::Select)) {
            ed.checkpoint();
            ed.clear_selection();
            self.selected_guide = Some(g);
            self.interaction = Interaction::MoveGuide { index: g };
            return;
        }
        if let Some(hit) = hit {
            let id = hit.id();
            if !ed.is_selected(id) {
                ed.click_select(id, false);
            }
            // Ctrl+drag drags a copy and leaves the original in place.
            if mods.command {
                let before = ed.selection().to_vec();
                if ed.duplicate_in_place() {
                    self.status_dup = Some(before.len());
                }
            }
            ed.checkpoint();
            let ids = ed.with_container_members(&ed.selection().to_vec());
            let page = ed.page();
            let anchor_min = match hit {
                Hit::Shape(_) => ids.iter().filter_map(|i| page.shape(*i)).map(|s| s.center - s.size * 0.5).reduce(|a, b| a.min(b)),
                Hit::Connector(_) => ed.selection_bounds().map(|b| b.min),
            }
            .unwrap_or(w);
            let orig_bounds = ids
                .iter()
                .filter_map(|i| page.shape(*i))
                .map(|s| s.bounds())
                .reduce(|a, b| a.union(&b))
                .unwrap_or(geometry::Rect::from_min_max(w, w));
            let others: Vec<geometry::Rect> = page
                .shapes
                .iter()
                .filter(|s| !ids.contains(&s.id) && page.layer_visible(s.layer) && s.kind != ShapeKind::Container)
                .map(|s| s.bounds())
                .collect();
            self.interaction = Interaction::Move { start: w, applied: Vec2::ZERO, anchor_min, ids, orig_bounds, others };
            return;
        }

        self.interaction = Interaction::RubberBand { start: w, current: w, additive: mods.command };
    }

    fn update_drag(&mut self, ed: &mut Editor, p: Pos2, mods: egui::Modifiers) {
        let w = self.view.to_world(p);
        if let Interaction::MoveGuide { index } = self.interaction {
            let vertical = ed.page().guides.get(index).is_some_and(|g| g.vertical);
            let v = if vertical { w.x } else { w.y };
            ed.move_guide(index, if self.snap && !mods.alt { v.round() } else { v });
            return;
        }
        let snapping = self.snap && !mods.alt;
        let guides = ed.page().guides.clone();
        let guide_reach = self.view.px(6.0);
        let glue = match &self.interaction {
            Interaction::MoveEndpoint { id, which } => {
                let conn = ed.page().connector(*id);
                let other = conn.and_then(|c| {
                    c.endpoint(if *which == End::Start { End::End } else { End::Start }).attached_shape()
                });
                let is_stream = conn.is_some_and(|c| c.stream.is_some());
                let was_attached = conn.is_some_and(|c| c.endpoint(*which).attached_shape().is_some());
                let role = conn.map(|c| c.stream_role()).unwrap_or(StreamRole::Line);
                let dropped = self.drop_endpoint(ed, w, other, role, *which);
                // D14: Attached streams stay glued unless Alt is explicitly held to detach.
                if is_stream && was_attached && !mods.alt {
                    dropped
                } else {
                    Some(dropped.unwrap_or_else(|| {
                        let at = if snapping { snap_point(w, GRID) } else { w };
                        // R30: a free end near the level of the other end lines up with it (no small step in the line)
                        Endpoint::Free { at: level_with_other_end(ed, *id, *which, at, guide_reach) }
                    }))
                }
            }
            _ => None,
        };
        match &mut self.interaction {
            Interaction::Idle | Interaction::Pan | Interaction::MoveGuide { .. } => {}
            Interaction::Move { start, applied, anchor_min, ids, orig_bounds, others } => {
                let mut total = w - *start;
                // Shift+drag: only horizontally or only vertically.
                let constrain = mods.shift;
                let horizontal = total.x.abs() >= total.y.abs();
                if constrain {
                    if horizontal {
                        total.y = 0.0;
                    } else {
                        total.x = 0.0;
                    }
                }
                self.smart_hints.clear();
                if snapping {
                    let raw = total;
                    let moved = geometry::Rect::from_min_max(orig_bounds.min + raw, orig_bounds.max + raw);
                    let (sx, sy, hints) = if self.smart_guides { smart_snap(moved, others, guide_reach) } else { (None, None, Vec::new()) };
                    let grid = snap_point(*anchor_min + raw, GRID) - *anchor_min;
                    total.x = match sx {
                        Some(d) => raw.x + d,
                        None => grid.x,
                    };
                    total.y = match sy {
                        Some(d) => raw.y + d,
                        None => grid.y,
                    };
                    self.smart_hints = hints;
                    // Ruler guides win over the grid on axes without a smart hit.
                    let moved = orig_bounds.min + total;
                    let pull = guide_pull(&guides, moved, orig_bounds.size(), guide_reach);
                    if sx.is_none() {
                        total.x += pull.x;
                    }
                    if sy.is_none() {
                        total.y += pull.y;
                    }
                    if constrain {
                        if horizontal {
                            total.y = 0.0;
                        } else {
                            total.x = 0.0;
                        }
                    }
                }
                // R30: moving one stream with a free end - the free end lines up with the other (glued) end when close
                if snapping && ids.len() == 1 {
                    if let Some(c) = ed.page().connector(ids[0]) {
                        let free_end = match (&c.start, &c.end) {
                            (Endpoint::Free { .. }, e) if !matches!(e, Endpoint::Free { .. }) => Some(End::Start),
                            (s, Endpoint::Free { .. }) if !matches!(s, Endpoint::Free { .. }) => Some(End::End),
                            _ => None,
                        };
                        if let Some(which) = free_end {
                            if let Endpoint::Free { at } = c.endpoint(which) {
                                let orig = *at - *applied;
                                let cand = orig + total;
                                let lv = level_with_other_end(ed, ids[0], which, cand, guide_reach);
                                total = lv - orig;
                            }
                        }
                    }
                }
                let step = total - *applied;
                if step != Vec2::ZERO {
                    ed.translate_live(ids, step);
                    *applied = total;
                }
            }
            Interaction::Resize { id, hx, hy, orig } => {
                let unrotated = orig.rotation.rem_euclid(360.0) == 0.0;
                let target = if snapping && unrotated { snap_point(w, GRID) } else { w };
                let q = orig.world_to_local(target);
                let (ow, oh) = (orig.size.x, orig.size.y);
                let (mut cx, mut cy, mut nw, mut nh) = (0.0, 0.0, ow, oh);
                let (sx, sy) = (*hx as f32, *hy as f32);
                if *hx != 0 {
                    let anchor = -sx * ow * 0.5;
                    nw = (sx * (q.x - anchor)).max(MIN_SHAPE_SIZE);
                }
                if *hy != 0 {
                    let anchor = -sy * oh * 0.5;
                    nh = (sy * (q.y - anchor)).max(MIN_SHAPE_SIZE);
                }
                if mods.shift && *hx != 0 && *hy != 0 {
                    let k = (nw / ow).max(nh / oh);
                    nw = ow * k;
                    nh = oh * k;
                }
                if *hx != 0 {
                    cx = -sx * ow * 0.5 + sx * nw * 0.5;
                }
                if *hy != 0 {
                    cy = -sy * oh * 0.5 + sy * nh * 0.5;
                }
                let center = orig.local_to_world(Point::new(cx, cy));
                ed.set_geometry_live(*id, center, Vec2::new(nw, nh), orig.rotation);
            }
            Interaction::Rotate { id } => {
                if let Some(s) = ed.page().shape(*id).cloned() {
                    let d = w - s.center;
                    let mut angle = d.y.atan2(d.x).to_degrees() + 90.0;
                    if snapping || mods.shift {
                        angle = snap(angle, 15.0);
                    }
                    ed.set_geometry_live(*id, s.center, s.size, angle);
                }
            }
            Interaction::RubberBand { current, .. } => *current = w,
            Interaction::NewConnector { current, .. } => *current = w,
            Interaction::MoveEndpoint { id, which } => {
                if let Some(ep) = glue.clone() {
                    // A stream may not be glued against the port rules: the
                    // end stays where it was and the reason goes to the status bar.
                    match ed.try_set_endpoint_live(*id, *which, ep) {
                        Ok(()) => self.glue_refused = None,
                        Err(msg) => self.glue_refused = Some(msg),
                    }
                }
            }
            Interaction::ResizeBox { hx, hy, from, orig, orig_conns } => {
                let target = if snapping { snap_point(w, GRID) } else { w };
                let (mut min, mut max) = (from.min, from.max);
                match *hx {
                    1 => max.x = target.x.max(min.x + MIN_SHAPE_SIZE),
                    -1 => min.x = target.x.min(max.x - MIN_SHAPE_SIZE),
                    _ => {}
                }
                match *hy {
                    1 => max.y = target.y.max(min.y + MIN_SHAPE_SIZE),
                    -1 => min.y = target.y.min(max.y - MIN_SHAPE_SIZE),
                    _ => {}
                }
                if mods.shift && *hx != 0 && *hy != 0 {
                    let k = ((max.x - min.x) / from.width()).max((max.y - min.y) / from.height());
                    let (nw, nh) = (from.width() * k, from.height() * k);
                    if *hx == 1 { max.x = min.x + nw } else { min.x = max.x - nw }
                    if *hy == 1 { max.y = min.y + nh } else { min.y = max.y - nh }
                }
                let to = geometry::Rect::from_min_max(min, max);
                let (orig, orig_conns, from) = (orig.clone(), orig_conns.clone(), *from);
                ed.scale_items_live(&orig, &orig_conns, from, to);
            }
            Interaction::MoveText { id, start, orig } => {
                if let Some(s) = ed.page().shape(*id).cloned() {
                    let d = (w - *start).rotate(-s.rotation_radians() - s.style.text_angle.to_radians() * 0.0);
                    let off = *orig + d;
                    if let Some(sm) = ed.page_mut_live().shape_mut(*id) {
                        sm.text_offset = off;
                    }
                } else if let Some(cm) = ed.page_mut_live().connector_mut(*id) {
                    cm.text_offset = *orig + (w - *start);
                }
            }
        }
    }

    fn finish_drag(&mut self, ed: &mut Editor, mods: egui::Modifiers) {
        match std::mem::take(&mut self.interaction) {
            Interaction::RubberBand { start, current, additive } => {
                if start.distance(current) > self.view.px(3.0) {
                    ed.select_in_rect(geometry::Rect::from_min_max(start, current), additive);
                }
            }
            Interaction::NewConnector { start, start_pos, start_shape, current, routing } => {
                let stream_tool = matches!((self.stream_role, self.tool), (Some(_), Tool::Connector(_)));
                // R30: with the pointer, a line pulled from a block's port is a stream of that port's kind
                let role = match (self.stream_role, self.tool) {
                    (Some(role), Tool::Connector(_)) => role,
                    _ if self.risol_mode => port_stream_role(ed, &start).unwrap_or(StreamRole::Line),
                    _ => StreamRole::Line,
                };
                let end = self.drop_endpoint(ed, current, start_shape, role, End::End).unwrap_or_else(|| {
                    Endpoint::Free { at: if self.snap { snap_point(current, GRID) } else { current } }
                });
                // ... or a line dropped onto a block's port
                let role = if role == StreamRole::Line && self.risol_mode { port_stream_role(ed, &end).unwrap_or(StreamRole::Line) } else { role };
                let end_pos = match &end {
                    Endpoint::Free { at } => *at,
                    other => ed.page().endpoint_position(other).map(|p| p.0).unwrap_or(current),
                };
                if start_pos.distance(end_pos) > self.view.px(6.0) || matches!(end, Endpoint::Dynamic { .. }) {
                    match role {
                        StreamRole::Material | StreamRole::Energy | StreamRole::Signal => {
                            // A stream: glue that breaks the port rules is refused.
                            // R30: with the pointer, a line pulled out of an inlet port (or dropped on an outlet)
                            // is drawn against the flow: turn it round so the stream runs outlet -> inlet.
                            let (start, end) = if !stream_tool && (port_dir(ed, &start) == Some(PortDirection::Inlet) || port_dir(ed, &end) == Some(PortDirection::Outlet)) {
                                (end, start)
                            } else {
                                (start, end)
                            };
                            match ed.add_stream(start, end, routing, role) {
                                Ok(_) => {
                                    // D14: Return to Select after placing a stream unless Shift keeps the tool active.
                                    if stream_tool && !mods.shift {
                                        self.tool = Tool::Select;
                                        self.stream_role = None;
                                    }
                                }
                                Err(msg) => self.glue_refused = Some(msg),
                            }
                        }
                        _ => {
                            ed.add_connector_with(start, end, routing, self.preset);
                        }
                    }
                }
            }
            Interaction::Move { applied, .. } => {
                if applied == Vec2::ZERO && self.status_dup.is_none() {
                    ed.history.discard_last();
                }
            }
            _ => {}
        }
        self.status_dup = None;
        self.smart_hints.clear();
        ed.sync_slot_params();
        ed.history.break_merge();
    }

    // ------------------------------------------------------------------
    // Painting
    // ------------------------------------------------------------------

    fn paint(&self, painter: &Painter, ed: &Editor, hover: Option<Pos2>, st: &mut Stencils) {
        let rect = self.view.rect;
        painter.rect_filled(rect, 0.0, CANVAS_BG);
        let page = ed.page();
        self.refresh_look(ed, st);
        // The drawing page: a white sheet with a drop shadow on grey paper.
        let extent = page.setup.extent(page.content_bounds());
        let sheet = Rect::from_min_max(self.view.to_screen(extent.min), self.view.to_screen(extent.max));
        // A thin shadow along the right and bottom edges only.
        for (d, a) in [(2.0, 22u8), (1.0, 34u8)] {
            painter.rect_filled(sheet.translate(vec2(d, d)).intersect(rect), 0.0, Color32::from_black_alpha(a));
        }
        painter.rect_filled(sheet, 0.0, Color32::WHITE);
        if self.risol_mode {
            let clip = sheet.intersect(rect);
            if clip.is_positive() {
                let cp = painter.with_clip_rect(clip);
                let empty = page.shapes.is_empty() && page.connectors.is_empty();
                let pos = if empty { sheet.center() } else { Pos2::new(sheet.right() - 40.0, sheet.bottom() - 36.0) };
                let scale = if empty { 2.2 } else { 1.0 };
                paint_risol_flask(&cp, pos, scale);
            }
        }
        if self.show_grid {
            let clip = sheet.intersect(rect);
            if clip.is_positive() {
                self.paint_grid(&painter.with_clip_rect(clip));
            }
        }
        // Page breaks: where one printed sheet ends inside an auto-sized page.
        if self.show_page_breaks {
            let one = page.setup.size();
            let dash = stroke(1.0, Color32::from_gray(160));
            let mut x = one.x;
            while x < extent.max.x - 1.0 {
                let a = self.view.to_screen(Point::new(x, extent.min.y));
                let b = self.view.to_screen(Point::new(x, extent.max.y));
                painter.extend(EShape::dashed_line(&[a, b], dash, 6.0, 4.0));
                x += one.x;
            }
            let mut y = one.y;
            while y < extent.max.y - 1.0 {
                let a = self.view.to_screen(Point::new(extent.min.x, y));
                let b = self.view.to_screen(Point::new(extent.max.x, y));
                painter.extend(EShape::dashed_line(&[a, b], dash, 6.0, 4.0));
                y += one.y;
            }
        }
        painter.rect_stroke(sheet, 0.0, stroke(1.0, Color32::from_gray(190)), StrokeKind::Outside);

        // A background page (title block, border) is drawn under this page.
        if let Some(bg) = ed.doc.background_of(ed.page_index()) {
            for s in bg.shapes.iter().filter(|s| bg.layer_visible(s.layer)) {
                self.paint_shape(painter, s, false, 1.0, st, None);
            }
            for c in bg.connectors.iter().filter(|c| bg.layer_visible(c.layer)) {
                self.paint_connector(painter, bg, c, false, None);
            }
        }

        // Ruler guides.
        for (i, g) in page.guides.iter().enumerate().filter(|_| self.show_guides) {
            let selected = self.selected_guide == Some(i);
            let s = if selected { stroke(2.0, ACCENT) } else { stroke(1.0, Color32::from_rgb(70, 140, 215)) };
            let (a, b) = if g.vertical {
                let x = self.view.to_screen(Point::new(g.pos, 0.0)).x;
                (Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y))
            } else {
                let y = self.view.to_screen(Point::new(0.0, g.pos)).y;
                (Pos2::new(rect.min.x, y), Pos2::new(rect.max.x, y))
            };
            if selected {
                painter.line_segment([a, b], s);
            } else {
                painter.extend(EShape::dashed_line(&[a, b], s, 6.0, 3.0));
            }
        }

        let editing = self.text_edit.as_ref().map(|t| t.id);
        let previewing = |id: ItemId| self.preview.as_ref().filter(|pv| pv.whole_page() || ed.is_selected(id));

        let labels = flowdraft::drawing::resolve_label_positions(page);
        for s in page.shapes.iter().filter(|s| page.layer_visible(s.layer)) {
            let lbl = labels.get(&s.id).copied();
            if let Some(pv) = previewing(s.id) {
                let mut t = s.clone();
                pv.apply(&mut t.style, target_of(s));
                self.paint_shape(painter, &t, editing == Some(s.id), 1.0, st, lbl);
                continue;
            }
            match page.layer_color(s.layer) {
                Some(c) => {
                    let mut t = s.clone();
                    t.style.stroke = c;
                    t.style.text_color = c;
                    self.paint_shape(painter, &t, editing == Some(s.id), 1.0, st, lbl);
                }
                None => self.paint_shape(painter, s, editing == Some(s.id), 1.0, st, lbl),
            }
        }
        for c in page.connectors.iter().filter(|c| page.layer_visible(c.layer)) {
            let lbl = labels.get(&c.id).copied();
            if let Some(pv) = previewing(c.id) {
                let mut t = c.clone();
                pv.apply(&mut t.style, Target::Connector);
                self.paint_connector(painter, page, &t, editing == Some(c.id), lbl);
                continue;
            }
            match page.layer_color(c.layer) {
                Some(col) => {
                    let mut t = c.clone();
                    t.style.stroke = col;
                    t.style.text_color = col;
                    self.paint_connector(painter, page, &t, editing == Some(c.id), lbl);
                }
                None => self.paint_connector(painter, page, c, editing == Some(c.id), lbl),
            }
        }
        self.paint_column_subshapes_and_stages(painter, ed);
        self.paint_results(painter, ed);
        self.paint_state_badges(painter, ed, st);
        self.paint_running(painter, ed);
        self.paint_selection(painter, ed);
        self.paint_connection_hints(painter, ed, hover);
        self.paint_previews(painter, ed, hover, st);
        self.paint_hover_tooltip(painter, ed, hover);
        // Smart guide hints.
        for [a, b] in &self.smart_hints {
            painter.line_segment([self.view.to_screen(*a), self.view.to_screen(*b)], stroke(1.0, SMART));
        }
        // AutoConnect arrows.
        if let Some(s) = self.ac_target.and_then(|id| page.shape(id)) {
            let hot = hover.and_then(|h| self.autoconnect_hit(ed, h)).map(|x| x.1);
            for (k, a) in self.autoconnect_arrows(s).iter().enumerate() {
                let d = flowdraft::editor::AUTOCONNECT_DIRS[k];
                let dir = vec2(d.x, d.y);
                let n = vec2(-dir.y, dir.x);
                let tip = *a + dir * 6.0;
                let base = *a - dir * 5.0;
                let col = if hot == Some(k) { ACCENT } else { Color32::from_rgba_unmultiplied(0, 112, 204, 150) };
                painter.add(EShape::convex_polygon(vec![tip, base + n * 6.0, base - n * 6.0], col, Stroke::NONE));
            }
        }
        // Connection point tool: points of the selected shape, selected one in magenta.
        if self.tool == Tool::ConnectionPoint {
            for id in ed.selected_shape_ids() {
                if let Some(s) = page.shape(id) {
                    for (i, p) in s.connection_points().into_iter().enumerate() {
                        let sp = self.view.to_screen(p);
                        let col = if self.selected_port == Some((id, i)) { SMART } else { ACCENT };
                        self.paint_x(painter, sp, col);
                        if self.selected_port == Some((id, i)) {
                            painter.circle_stroke(sp, 6.0, stroke(1.5, SMART));
                        }
                    }
                }
            }
        }
    }

    /// Grid spacing (minor, major) in page units for the current zoom and the
    /// Ruler & Grid density (display only; snapping keeps GRID).
    pub fn grid_steps(&self, axis: usize) -> (f32, f32) {
        let min_px = match self.grid_density[axis] {
            0 => 8.0,
            2 => 26.0,
            3 => return (self.grid_fixed.max(1.0), self.grid_fixed.max(1.0) * 4.0),
            _ => 14.0,
        };
        let mut minor = 2000.0;
        for s in [2.5f32, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0] {
            if s * self.view.zoom >= min_px {
                minor = s;
                break;
            }
        }
        (minor, minor * 4.0)
    }

    fn paint_grid(&self, painter: &Painter) {
        let vis = self.view.visible_world();
        let (mx, majx) = self.grid_steps(0);
        let (my, majy) = self.grid_steps(1);
        let r = painter.clip_rect();
        // Major lines.
        let mut x = (vis.min.x / majx).floor() * majx;
        while x <= vis.max.x {
            let sx = self.view.to_screen(Point::new(x, 0.0)).x;
            painter.line_segment([Pos2::new(sx, r.min.y), Pos2::new(sx, r.max.y)], stroke(1.0, GRID_MINOR));
            x += majx;
        }
        let mut y = (vis.min.y / majy).floor() * majy;
        while y <= vis.max.y {
            let sy = self.view.to_screen(Point::new(0.0, y)).y;
            painter.line_segment([Pos2::new(r.min.x, sy), Pos2::new(r.max.x, sy)], stroke(1.0, GRID_MINOR));
            y += majy;
        }
        // Minor dots.
        let cols = ((vis.width() / mx) as usize).min(600);
        let rows = ((vis.height() / my) as usize).min(600);
        if cols * rows < 60_000 {
            let x0 = (vis.min.x / mx).floor() * mx;
            let y0 = (vis.min.y / my).floor() * my;
            for j in 0..=rows + 1 {
                let wy = y0 + j as f32 * my;
                let sy = self.view.to_screen(Point::new(0.0, wy)).y;
                for i in 0..=cols + 1 {
                    let wx = x0 + i as f32 * mx;
                    let sx = self.view.to_screen(Point::new(wx, 0.0)).x;
                    painter.rect_filled(Rect::from_center_size(Pos2::new(sx, sy), vec2(1.5, 1.5)), 0.0, GRID_MAJOR);
                }
            }
        }
    }

    /// Horizontal and vertical scroll bars along the canvas edges.
    fn scrollbars(&mut self, ui: &mut Ui, ed: &Editor, full: Rect) {
        let page = ed.page();
        let extent = page.setup.extent(page.content_bounds());
        let vis = self.view.visible_world();
        let pad_x = vis.width() * 0.5;
        let pad_y = vis.height() * 0.5;
        let range = geometry::Rect::from_min_max(
            Point::new((extent.min.x - pad_x).min(vis.min.x), (extent.min.y - pad_y).min(vis.min.y)),
            Point::new((extent.max.x + pad_x).max(vis.max.x), (extent.max.y + pad_y).max(vis.max.y)),
        );
        let painter = ui.painter_at(full);
        let bg = Color32::from_rgb(232, 232, 232);
        let corner = Rect::from_min_max(full.max - vec2(SCROLLBAR, SCROLLBAR), full.max);
        painter.rect_filled(corner, 0.0, bg);
        for horizontal in [true, false] {
            let track = if horizontal {
                Rect::from_min_max(Pos2::new(full.min.x, full.max.y - SCROLLBAR), Pos2::new(full.max.x - SCROLLBAR, full.max.y))
            } else {
                Rect::from_min_max(Pos2::new(full.max.x - SCROLLBAR, full.min.y), Pos2::new(full.max.x, full.max.y - SCROLLBAR))
            };
            painter.rect_filled(track, 0.0, bg);
            let (len, total, start, vis_len) = if horizontal {
                (track.width(), range.width(), vis.min.x - range.min.x, vis.width())
            } else {
                (track.height(), range.height(), vis.min.y - range.min.y, vis.height())
            };
            if total <= 0.0 || len <= 0.0 {
                continue;
            }
            let k = len / total;
            let thumb_len = (vis_len * k).clamp(24.0, len);
            let thumb_start = (start * k).clamp(0.0, len - thumb_len);
            let thumb = if horizontal {
                Rect::from_min_size(Pos2::new(track.min.x + thumb_start, track.min.y + 3.0), vec2(thumb_len, SCROLLBAR - 6.0))
            } else {
                Rect::from_min_size(Pos2::new(track.min.x + 3.0, track.min.y + thumb_start), vec2(SCROLLBAR - 6.0, thumb_len))
            };
            let id = ui.make_persistent_id(("canvas-scroll", horizontal));
            let resp = ui.interact(track, id, Sense::click_and_drag());
            super::panels::remember(ui.ctx(), if horizontal { "scroll-h" } else { "scroll-v" }, track);
            let hot = resp.hovered() || resp.dragged();
            painter.rect_filled(thumb, 3.0, if hot { Color32::from_gray(150) } else { Color32::from_gray(190) });
            if resp.dragged() {
                let d = if horizontal { resp.drag_delta().x } else { resp.drag_delta().y };
                let world = d / k;
                if horizontal {
                    self.view.pan.x -= world * self.view.zoom;
                } else {
                    self.view.pan.y -= world * self.view.zoom;
                }
            } else if resp.clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let at = if horizontal { pos.x - track.min.x } else { pos.y - track.min.y };
                    let page_px = if horizontal { self.view.rect.width() } else { self.view.rect.height() } * 0.9;
                    let dir = if at < thumb_start { 1.0 } else if at > thumb_start + thumb_len { -1.0 } else { 0.0 };
                    if horizontal {
                        self.view.pan.x += dir * page_px;
                    } else {
                        self.view.pan.y += dir * page_px;
                    }
                }
            }
        }
    }

    fn stroke_path(&self, painter: &Painter, mut pts: Vec<Pos2>, closed: bool, style: &Style, color: Color32) {
        if style.stroke.is_transparent() || style.stroke_width <= 0.0 || pts.len() < 2 {
            return;
        }
        let stroke = stroke((style.stroke_width * self.view.zoom).max(0.6), color);
        match style.line_style.dash_pattern(style.stroke_width) {
            None => {
                if closed {
                    painter.add(EShape::closed_line(pts, stroke));
                } else {
                    painter.add(EShape::line(pts, stroke));
                }
            }
            Some((dash, gap)) => {
                if closed {
                    pts.push(pts[0]);
                }
                let z = self.view.zoom;
                painter.extend(EShape::dashed_line(&pts, stroke, dash * z, gap * z));
            }
        }
    }

    fn paint_text(&self, painter: &Painter, b: &TextBlock, anchor: Pos2, style: &Style, angle: f32) {
        let px = font_px(style.font_size, self.view.zoom);
        if b.text.is_empty() || px < 3.0 || style.text_color.is_transparent() {
            return;
        }
        let color = to_c32(style.text_color);
        let max_width = b.wrap.map(|w| w * self.view.zoom).unwrap_or(f32::INFINITY).max(8.0);
        let (family, synth_italic) = font_family(&style.font_family, style.bold, style.italic);
        let mut job = LayoutJob::default();
        job.wrap.max_width = max_width;
        job.append(
            &b.text,
            0.0,
            egui::TextFormat {
                font_id: FontId::new(px, family),
                color,
                italics: synth_italic,
                underline: if style.underline { stroke((px / 14.0).max(1.0), color) } else { Stroke::NONE },
                ..Default::default()
            },
        );
        job.halign = match b.h_align {
            HAlign::Left => Align::Min,
            HAlign::Center => Align::Center,
            HAlign::Right => Align::Max,
        };
        let galley = painter.layout_job(job);
        let size = galley.rect.size();
        let offset = vec2(
            match b.h_align {
                HAlign::Left => size.x * 0.5,
                HAlign::Center => 0.0,
                HAlign::Right => -size.x * 0.5,
            },
            match b.v_align {
                VAlign::Top => size.y * 0.5,
                VAlign::Middle => 0.0,
                VAlign::Bottom => -size.y * 0.5,
            },
        );
        let center = anchor + offset;
        let rot = Rot2::from_angle(angle);
        if let Some(bg) = style.text_bg {
            let half = size * 0.5 + vec2(3.0, 1.0);
            let corners: Vec<Pos2> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                .iter()
                .map(|(x, y)| center + rot * vec2(half.x * x, half.y * y))
                .collect();
            painter.add(EShape::convex_polygon(corners, to_c32(bg), Stroke::NONE));
        }
        let pos = center - rot * galley.rect.center().to_vec2();
        painter.add(TextShape::new(pos, galley, color).with_angle(angle));
    }

    fn paint_shape(&self, painter: &Painter, s: &Shape, hide_text: bool, alpha: f32, st: &mut Stencils, label_override: Option<Point>) {
        if s.style.shadow {
            let off = self.view.px(4.0);
            let pts: Vec<Pos2> = s.outline().into_iter().map(|p| self.view.to_screen(p + Point::new(off, off))).collect();
            painter.add(EShape::convex_polygon(pts, Color32::from_black_alpha((60.0 * alpha) as u8), Stroke::NONE));
        }
        match &s.kind {
            ShapeKind::Stencil(id) => self.paint_stencil(painter, s, id, alpha, st),
            ShapeKind::Picture => self.paint_picture(painter, s, alpha, st),
            _ => self.paint_basic_shape(painter, s, alpha),
        }
        if s.kind == ShapeKind::Container {
            // Title band across the top.
            let band = 24.0_f32.min(s.size.y * 0.4);
            let (hw, hh) = (s.size.x * 0.5, s.size.y * 0.5);
            let pts: Vec<Pos2> = [(-hw, -hh), (hw, -hh), (hw, -hh + band), (-hw, -hh + band)]
                .iter()
                .map(|(x, y)| self.view.to_screen(s.local_to_world(Point::new(*x, *y))))
                .collect();
            painter.add(EShape::convex_polygon(pts, to_c32(s.style.stroke).gamma_multiply(0.18 * alpha), Stroke::NONE));
        }
        if s.kind == ShapeKind::TitleBlock {
            let line = stroke((s.style.stroke_width * self.view.zoom).max(0.6), to_c32(s.style.stroke));
            let angle = s.rotation_radians();
            for cell in title_block_cells(s) {
                let r = cell.rect;
                let pts: Vec<Pos2> = [r.min, Point::new(r.max.x, r.min.y), r.max, Point::new(r.min.x, r.max.y), r.min]
                    .iter()
                    .map(|p| self.view.to_screen(s.local_to_world(*p)))
                    .collect();
                painter.add(EShape::line(pts, line));
                let small = font_px(s.style.font_size * 0.65, self.view.zoom);
                let big = font_px(if cell.label == "Title" { s.style.font_size * 1.4 } else { s.style.font_size }, self.view.zoom);
                if small >= 3.0 {
                    let lp = self.view.to_screen(s.local_to_world(Point::new(r.min.x + 3.0, r.min.y + 2.0)));
                    let g = painter.layout_no_wrap(cell.label.clone(), FontId::proportional(small), Color32::from_gray(110));
                    painter.add(TextShape::new(lp, g, Color32::from_gray(110)).with_angle(angle));
                }
                if big >= 3.0 && !cell.value.is_empty() {
                    let (fam, _) = font_family(&s.style.font_family, cell.label == "Title", false);
                    let g = painter.layout_no_wrap(cell.value.clone(), FontId::new(big, fam), to_c32(s.style.text_color));
                    let c = self.view.to_screen(s.local_to_world(Point::new(r.center().x, r.center().y + r.height() * 0.12)));
                    let rot = Rot2::from_angle(angle);
                    let pos = c - rot * g.rect.center().to_vec2();
                    painter.add(TextShape::new(pos, g, to_c32(s.style.text_color)).with_angle(angle));
                }
            }
        }
        if !hide_text {
            if let (Some(pos), true) = (label_override, s.unit_op.is_some() && s.text_offset == Point::ZERO && s.rotation == 0.0) {
                let px = font_px(s.style.font_size, self.view.zoom);
                if px >= 3.0 {
                    let color = to_c32(s.style.text_color).gamma_multiply(alpha);
                    let (fam, _) = font_family(&s.style.font_family, s.style.bold, s.style.italic);
                    let galley = painter.layout_no_wrap(s.text.clone(), FontId::new(px, fam), color);
                    let center = self.view.to_screen(pos);
                    painter.galley(center - galley.rect.center().to_vec2(), galley, color);
                }
            } else {
                let angle = text_angle(s).to_radians();
                for b in shape_text_blocks(s) {
                    let anchor = self.view.to_screen(s.local_to_world(b.anchor));
                    self.paint_text(painter, &b, anchor, &s.style, angle);
                }
            }
        }
    }

    /// A stencil symbol: its SVG rasterised (cached) and drawn as a rotated
    /// textured quad; a dashed placeholder when the symbol is not loaded.
    fn paint_stencil(&self, painter: &Painter, s: &Shape, id: &str, alpha: f32, st: &mut Stencils) {
        let ctx = painter.ctx().clone();
        let center = self.view.to_screen(s.center);
        let box_px = vec2(s.size.x, s.size.y) * self.view.zoom;
        let ppp = ctx.pixels_per_point();
        // A block symbol with a fillable body shows its state: outline colour and body fill (or a plain white body with state colours off).
        let mut style = s.style.clone();
        let mut fill = None;
        let has_body = st.lib.get(id).is_some_and(|d| d.has_body);
        if s.unit_op.is_some() && !has_body && self.risol_mode {
            // a symbol without a fillable body still gets its state outline (never plain black in RiSol)
            let look = self.look.borrow();
            if look.on {
                let state = look.states.get(&s.id).copied().unwrap_or(BlockState::Ready);
                let paint_state = if state == BlockState::Ready { BlockState::Solved } else { state };
                style.stroke = paint_state.outline_for(self.color_scheme);
            }
        }
        if s.unit_op.is_some() && has_body {
            let look = self.look.borrow();
            if look.on {
                let state = look.states.get(&s.id).copied().unwrap_or(BlockState::Ready);
                // RiSol: "Ready" (DOF 0, not run yet) is green like solved; red is only for DOF != 0 or errors.
                let paint_state = if self.risol_mode && state == BlockState::Ready {
                    BlockState::Solved
                } else {
                    state
                };
                style.stroke = paint_state.outline_for(self.color_scheme);
                fill = Some(BodyFill::for_state_scheme(paint_state, look.style, self.color_scheme));
            } else {
                fill = Some(BodyFill::plain());
            }
        }
        match st.texture(&ctx, id, &style, s.size, self.view.zoom * ppp, fill) {
            Some((tex, pad)) => {
                let mut quad = textured_quad(tex, center, box_px, pad, 0.0, Color32::WHITE.gamma_multiply(alpha));
                if let EShape::Mesh(m) = &mut quad {
                    let m = std::sync::Arc::make_mut(m);
                    // Mirror the texture for flipped shapes, then rotate.
                    if s.flip_x || s.flip_y {
                        for v in &mut m.vertices {
                            if s.flip_x {
                                v.pos.x = 2.0 * center.x - v.pos.x;
                            }
                            if s.flip_y {
                                v.pos.y = 2.0 * center.y - v.pos.y;
                            }
                        }
                    }
                    if s.rotation != 0.0 {
                        m.rotate(Rot2::from_angle(s.rotation_radians()), center);
                    }
                }
                painter.add(quad);
                if let Some(text) = st.lib.get(id).and_then(|d| d.body_text.as_deref()) {
                    // Short text centred on the symbol (not editable, not exported as shape text).
                    let size = (0.18 * box_px.y).clamp(8.0, 14.0);
                    let font = FontId::proportional(size);
                    let shown = if text.contains('\u{394}') && !painter.fonts(|f| f.has_glyph(&font, '\u{394}')) { text.replace('\u{394}', "") } else { text.to_string() };
                    painter.text(center, egui::Align2::CENTER_CENTER, shown, font, Color32::from_rgb(0x34, 0x40, 0x54).gamma_multiply(alpha));
                }
                // Column feed/draw stage numbers printed inside the column body (e.g. 1, 8, 18).
                if let Some(op) = s.unit_op.as_ref().filter(|u| id.ends_with("/column") || u.column.is_some()) {
                    let stage_px = (8.5 * self.view.zoom).clamp(6.0, 11.0);
                    let ink = Color32::from_rgb(0x34, 0x40, 0x54).gamma_multiply(alpha);
                    for (idx, p) in s.port_info.iter().enumerate() {
                        let stage_val = if p.id == "feed" {
                            op.column.as_ref().map(|c| c.feed_stage.to_string()).or_else(|| op.params.iter().find(|x| x.label == "feed_stage" && !x.value.is_empty()).map(|x| x.value.clone()))
                        } else if let Some((key, _)) = flowdraft::blocklook::column_stage_param(&p.id) {
                            op.params.iter().find(|x| x.label == key && !x.value.is_empty()).map(|x| x.value.clone())
                        } else {
                            None
                        };
                        if let (Some(sv), Some(wp)) = (stage_val, s.connection_point(idx)) {
                            let local = wp - s.center;
                            let inset_x = if local.x < 0.0 { -s.size.x * 0.14 } else if local.x > 0.0 { s.size.x * 0.14 } else { 0.0 };
                            let at = self.view.to_screen(s.local_to_world(Point::new(inset_x, local.y)));
                            painter.text(at, egui::Align2::CENTER_CENTER, sv, FontId::proportional(stage_px), ink);
                        }
                    }
                }
            }
            None => {
                let mut pts: Vec<Pos2> = s.outline().into_iter().map(|p| self.view.to_screen(p)).collect();
                pts.push(pts[0]);
                painter.extend(EShape::dashed_line(&pts, stroke(1.0, Color32::from_gray(150)), 4.0, 3.0));
                let name = id.rsplit('/').next().unwrap_or(id);
                painter.text(center, egui::Align2::CENTER_CENTER, format!("? {name}"), FontId::proportional(10.0), Color32::from_gray(130));
            }
        }
    }

    fn paint_picture(&self, painter: &Painter, s: &Shape, alpha: f32, st: &mut Stencils) {
        let ctx = painter.ctx().clone();
        let center = self.view.to_screen(s.center);
        let box_px = vec2(s.size.x, s.size.y) * self.view.zoom;
        match s.image.as_deref().and_then(|b64| st.picture(&ctx, b64)) {
            Some(tex) => {
                painter.add(textured_quad(tex, center, box_px, Vec2::ZERO, s.rotation_radians(), Color32::WHITE.gamma_multiply(alpha)));
            }
            None => {
                let mut pts: Vec<Pos2> = s.outline().into_iter().map(|p| self.view.to_screen(p)).collect();
                pts.push(pts[0]);
                painter.extend(EShape::dashed_line(&pts, stroke(1.0, Color32::from_gray(150)), 4.0, 3.0));
                painter.text(center, egui::Align2::CENTER_CENTER, "Picture", FontId::proportional(11.0), Color32::from_gray(130));
            }
        }
        if !s.style.stroke.is_transparent() {
            let pts: Vec<Pos2> = s.outline().into_iter().map(|p| self.view.to_screen(p)).collect();
            self.stroke_path(painter, pts, true, &s.style, to_c32(s.style.stroke));
        }
    }

    fn paint_basic_shape(&self, painter: &Painter, s: &Shape, alpha: f32) {
        let pts: Vec<Pos2> = s.outline().into_iter().map(|p| self.view.to_screen(p)).collect();
        let fill = to_c32(s.style.fill).gamma_multiply(alpha);
        if !s.style.fill.is_transparent() {
            painter.add(EShape::convex_polygon(pts.clone(), fill, Stroke::NONE));
        }
        let stroke_color = to_c32(s.style.stroke).gamma_multiply(alpha);
        self.stroke_path(painter, pts.clone(), true, &s.style, stroke_color);
        // Frameless, empty shapes (e.g. a cleared text box) get a faint frame
        // so they can still be found.
        if (s.style.stroke.is_transparent() && s.style.fill.is_transparent()) && (s.text.trim().is_empty() || alpha < 1.0) {
            let mut p = pts;
            p.push(p[0]);
            painter.extend(EShape::dashed_line(&p, stroke(1.0, Color32::from_gray(190)), 4.0, 3.0));
        }
    }

    fn paint_connector(&self, painter: &Painter, page: &Page, c: &Connector, hide_text: bool, label_override: Option<Point>) {
        let g = connector_geometry(page, c);
        let color = {
            let look = self.look.borrow();
            if look.on && c.stream.as_ref().is_some_and(|s| s.role == StreamRole::Material) {
                look.stream_colors.get(&c.id).copied().unwrap_or_else(|| to_c32(c.style.stroke))
            } else {
                to_c32(c.style.stroke)
            }
        };
        // Drawn piece by piece so line jumps (arcs or gaps) show.
        for piece in &g.pieces {
            let line: Vec<Pos2> = piece.iter().map(|p| self.view.to_screen(*p)).collect();
            self.stroke_path(painter, line, false, &c.style, color);
        }
        let marks = hatch_marks(&g.path, c.style.line_style.hatch_count(), HATCH_SPACING, hatch_size(c.style.stroke_width));
        for [a, b] in marks {
            painter.line_segment(
                [self.view.to_screen(a), self.view.to_screen(b)],
                stroke((c.style.stroke_width * self.view.zoom).max(0.6), color),
            );
        }
        for a in &g.arrows {
            let pts: Vec<Pos2> = a.points.iter().map(|p| self.view.to_screen(*p)).collect();
            match a.kind {
                ArrowHead::Filled => {
                    painter.add(EShape::convex_polygon(pts, color, Stroke::NONE));
                }
                ArrowHead::Open => {
                    painter.add(EShape::line(pts, stroke((c.style.stroke_width * self.view.zoom).max(0.6), color)));
                }
                ArrowHead::None => {}
            }
        }
        // The stream's short number or name centred ON the line with a white knock-out box.
        let label_world = label_override.unwrap_or(g.label_pos + c.text_offset);
        if let Some(st) = c.stream.as_ref().filter(|s| s.role != StreamRole::Line && !s.name.is_empty()) {
            let p = self.view.to_screen(label_world);
            let col = match st.role {
                StreamRole::Material => to_c32(MATERIAL_COLOR),
                StreamRole::Energy => to_c32(ENERGY_COLOR),
                _ => Color32::from_gray(90),
            };
            // R24: the name scales with the drawing (like the equipment), and is left out when too small to read.
            let px = 9.5 * self.view.zoom;
            if px >= MIN_LABEL_PX {
                let galley = painter.layout_no_wrap(st.name.clone(), FontId::proportional(px), col);
                let bg = Rect::from_center_size(p, galley.size() + vec2(8.0, 3.0) * self.view.zoom.min(1.0));
                painter.rect_filled(bg, 2.0, Color32::WHITE);
                painter.galley(p - galley.size() * 0.5, galley, col);
            }
        }
        if !hide_text && !c.text.trim().is_empty() {
            let px = font_px(c.style.font_size, self.view.zoom);
            if px >= 3.0 {
                let color = to_c32(c.style.text_color);
                let mut job = LayoutJob::simple(c.text.clone(), FontId::proportional(px), color, 220.0 * self.view.zoom);
                job.halign = Align::Center;
                let galley = painter.layout_job(job);
                // On a stream the text sits above the line, not on it.
                let off = if c.stream.as_ref().is_some_and(|s| s.role != StreamRole::Line) { vec2(0.0, -(galley.rect.height() * 0.5 + 12.0)) } else { vec2(0.0, 0.0) };
                let center = self.view.to_screen(label_world) + off;
                let bg = Rect::from_center_size(center, galley.rect.size() + vec2(6.0, 2.0));
                painter.rect_filled(bg, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 235));
                let pos = center - galley.rect.center().to_vec2();
                painter.galley(pos, galley, color);
            }
        }
    }

    fn paint_selection(&self, painter: &Painter, ed: &Editor) {
        let page = ed.page();
        let sel = ed.selection();
        let accent = stroke(1.0, ACCENT);
        for id in sel {
            match page.item(*id) {
                Some(ItemRef::Shape(s)) => {
                    let pad = self.view.px(3.0);
                    let (hw, hh) = (s.size.x * 0.5 + pad, s.size.y * 0.5 + pad);
                    let mut pts: Vec<Pos2> = [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh), (-hw, -hh)]
                        .iter()
                        .map(|(x, y)| self.view.to_screen(s.local_to_world(Point::new(*x, *y))))
                        .collect();
                    painter.extend(EShape::dashed_line(&pts, accent, 4.0, 3.0));
                    pts.clear();
                }
                Some(ItemRef::Connector(c)) => {
                    let path: Vec<Pos2> = page.connector_path(c).iter().map(|p| self.view.to_screen(*p)).collect();
                    painter.add(EShape::line(
                        path.clone(),
                        stroke((c.style.stroke_width * self.view.zoom).max(1.0) + 4.0, ACCENT_SOFT),
                    ));
                    for (ep, pos) in [(&c.start, path.first()), (&c.end, path.last())] {
                        if let Some(pos) = pos {
                            // Glued ends green, free ends red-outlined (like Visio's glue feedback).
                            let r = Rect::from_center_size(*pos, vec2(8.0, 8.0));
                            let glued = ep.attached_shape().is_some();
                            painter.rect_filled(r, 1.0, if glued { GLUE } else { Color32::WHITE });
                            painter.rect_stroke(r, 1.0, stroke(1.2, if glued { Color32::from_rgb(10, 110, 40) } else { Color32::from_rgb(200, 40, 40) }), StrokeKind::Middle);
                        }
                    }
                }
                None => {}
            }
        }
        if sel.len() == 1 {
            if let Some(s) = page.shape(sel[0]) {
                let top = self.resize_handle_pos(s, 0, -1);
                let rot = self.rotate_handle_pos(s);
                let _ = top;
                if self.pulse.get().map(|(id, _)| id) != Some(s.id) {
                    self.pulse.set(Some((s.id, painter.ctx().input(|i| i.time))));
                }
                self.paint_typed_ports(painter, page, s, true, false, true);
                // Rotation handle: a 10 px circle 24 px above the top edge.
                painter.circle(rot, 5.0, Color32::WHITE, stroke(1.2, ACCENT));
                painter.circle_filled(rot, 1.5, ACCENT);
                for (hx, hy) in HANDLES {
                    let p = self.resize_handle_pos(s, hx, hy);
                    let r = Rect::from_center_size(p, vec2(HANDLE_SIZE, HANDLE_SIZE));
                    painter.rect_filled(r, 0.0, Color32::WHITE);
                    painter.rect_stroke(r, 0.0, stroke(1.0, ACCENT), StrokeKind::Outside);
                }
            }
        } else if sel.len() > 1 {
            if let Some(b) = ed.selection_bounds() {
                let r = Rect::from_min_max(self.view.to_screen(b.min), self.view.to_screen(b.max)).expand(6.0);
                let pts = vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                painter.extend(EShape::dashed_line(&pts, stroke(1.0, ACCENT), 6.0, 4.0));
            }
            if let Some(b) = self.selection_box(ed) {
                for (hx, hy) in HANDLES {
                    let p = self.box_handle_pos(b, hx, hy);
                    let r = Rect::from_center_size(p, vec2(HANDLE_SIZE, HANDLE_SIZE));
                    painter.rect_filled(r, 0.0, Color32::WHITE);
                    painter.rect_stroke(r, 0.0, stroke(1.0, ACCENT), StrokeKind::Outside);
                }
            }
        }
        if let [id] = sel {
            if let Some(tp) = page.shape(*id).and_then(|s| self.text_handle_pos(s)) {
                let r = Rect::from_center_size(tp, vec2(7.0, 7.0));
                painter.rect_filled(r, 1.0, Color32::from_rgb(255, 214, 0));
                painter.rect_stroke(r, 1.0, stroke(1.0, Color32::from_gray(80)), StrokeKind::Middle);
            }
        }
    }

    /// Typed port markers (shown on hover and on selection): a material port is a filled 5 px blue square, an energy port an
    /// open red square with a small Q beside it, a signal port an open circle. Labels sit beside them. Ports that are not in
    /// use stay hidden: an optional port with no stream, and the slots of a multi port beyond the first free one.
    /// `all` shows them all (while a stream is being drawn). A required port with no stream pulses once when its block is selected.
    fn paint_typed_ports(&self, painter: &Painter, page: &Page, s: &Shape, labels: bool, all: bool, pulse: bool) {
        use flowdraft::blocklook::{is_slot, port_marker, PortMarker, PORT_MARKER_SIZE_PX};
        if s.port_info.iter().all(|p| p.is_untyped()) {
            return;
        }
        let connected = flowdraft::blocklook::connected_ports(page, s.id);
        let infos = s.port_infos();
        // The first free slot of each multi port stays visible, so there is always somewhere to connect the next stream.
        let mut free_slot_shown: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut visible = vec![true; infos.len()];
        if !all {
            for (i, p) in infos.iter().enumerate() {
                if connected.contains(&i) {
                    continue;
                }
                let optional = p.required == Some(false);
                if is_slot(&p.id) {
                    let base = flowdraft::blocklook::catalog_port(&p.id).to_string();
                    if !free_slot_shown.insert(base) {
                        visible[i] = false;
                    }
                } else if optional {
                    visible[i] = false;
                }
            }
        }
        let now = painter.ctx().input(|i| i.time);
        let pulse_age = if pulse { self.pulse.get().filter(|(id, _)| *id == s.id).map(|(_, t0)| now - t0) } else { None };
        for (i, p) in infos.iter().enumerate() {
            if !visible[i] {
                continue;
            }
            let Some(pos) = s.connection_point(i) else { continue };
            let sp = self.view.to_screen(pos);
            let (marker, c) = port_marker(p.kind);
            let col = to_c32(c);
            let half = PORT_MARKER_SIZE_PX * 0.5;
            match marker {
                PortMarker::FilledSquare => {
                    painter.rect_filled(Rect::from_center_size(sp, vec2(PORT_MARKER_SIZE_PX, PORT_MARKER_SIZE_PX)), 0.0, col);
                }
                PortMarker::OpenSquareQ => {
                    let r = Rect::from_center_size(sp, vec2(PORT_MARKER_SIZE_PX, PORT_MARKER_SIZE_PX));
                    painter.rect_filled(r, 0.0, Color32::WHITE);
                    painter.rect_stroke(r, 0.0, stroke(1.2, col), StrokeKind::Middle);
                }
                PortMarker::OpenCircle => {
                    painter.circle_filled(sp, half, Color32::WHITE);
                    painter.circle_stroke(sp, half, stroke(1.2, col));
                }
            }
            let out = s.connection_direction(i).map(|d| vec2(d.x, d.y)).unwrap_or(vec2(0.0, -1.0));
            if marker == PortMarker::OpenSquareQ {
                let n = vec2(-out.y, out.x);
                painter.text(sp + n * 8.0 + out * 4.0, egui::Align2::CENTER_CENTER, "Q", FontId::proportional(8.5), col);
            }
            if let Some(age) = pulse_age.filter(|a| *a < 0.6 && p.required != Some(false) && !connected.contains(&i) && p.kind == PortKind::Material) {
                // one expanding ring in the port colour
                let k = (age / 0.6) as f32;
                painter.circle_stroke(sp, 4.0 + 9.0 * k, stroke(1.6, col.gamma_multiply(1.0 - k)));
                painter.ctx().request_repaint();
            }
            if labels && !p.label.is_empty() {
                // Beside the line, not on it: a stream leaves the port along `out`, so the label sits off to one side
                // (above a side port, right of a top or bottom port), clear of the line and the rotation handle.
                let (at, align) = if out.x.abs() >= out.y.abs() {
                    let at = sp + out * 7.0 + vec2(0.0, -6.0);
                    (at, if out.x > 0.0 { egui::Align2::LEFT_BOTTOM } else { egui::Align2::RIGHT_BOTTOM })
                } else {
                    let at = sp + out * 7.0 + vec2(7.0, 0.0);
                    (at, if out.y > 0.0 { egui::Align2::LEFT_TOP } else { egui::Align2::LEFT_BOTTOM })
                };
                let galley = painter.layout_no_wrap(p.label.clone(), FontId::proportional(9.5), col);
                let r = align.anchor_size(at, galley.size()).expand(1.5);
                painter.rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 215));
                painter.galley(r.shrink(1.5).min, galley, col);
                // A column's feed and draw slots carry the stage they enter or leave: F12, D5.
                if let Some((key, letter)) = flowdraft::blocklook::column_stage_param(&p.id) {
                    if let Some(v) = s.unit_op.as_ref().and_then(|o| o.param(&key)).map(|u| u.value.trim().to_string()).filter(|v| !v.is_empty()) {
                        painter.text(sp + out * 14.0 + vec2(0.0, -10.0), align, format!("{letter}{v}"), FontId::proportional(9.0), Color32::from_rgb(0x34, 0x40, 0x54));
                    }
                }
            }
        }
    }

    /// The state badge of every block symbol (spec 10.5): a disc in the state's outline colour at the symbol's top right corner,
    /// radius 6 px at any zoom, with a glyph drawn in white. Each state has a glyph of its own shape, so a black-and-white print still tells them apart.
    fn paint_state_badges(&self, painter: &Painter, ed: &Editor, st: &Stencils) {
        let look = self.look.borrow();
        if !look.on || !self.show_badges || look.states.is_empty() {
            return;
        }
        let page = ed.page();
        for s in page.shapes.iter().filter(|s| page.layer_visible(s.layer)) {
            let (Some(state), ShapeKind::Stencil(id)) = (look.states.get(&s.id).copied(), &s.kind) else { continue };
            // Whole-solved diagram reads as one state colour without badge clutter; badges only for non-solved states.
            if state == BlockState::Solved {
                continue;
            }
            let Some(def) = st.lib.get(id) else { continue };
            let off = flowdraft::blocklook::badge_center(Point::ZERO, s.size, [def.view_box[2], def.view_box[3]]);
            let p = self.view.to_screen(s.local_to_world(off));
            let r = flowdraft::blocklook::BADGE_RADIUS_PX;
            painter.circle(p, r, to_c32(state.outline_for(self.color_scheme)), stroke(1.0, Color32::WHITE));
            let w = stroke(1.5, Color32::WHITE);
            match state {
                BlockState::Solved => {
                    painter.line_segment([p + vec2(-2.6, 0.2), p + vec2(-0.7, 2.2)], w);
                    painter.line_segment([p + vec2(-0.7, 2.2), p + vec2(2.8, -2.4)], w);
                }
                BlockState::Ready => {
                    painter.circle_stroke(p, 2.3, stroke(1.3, Color32::WHITE));
                }
                BlockState::Spec => {
                    painter.line_segment([p + vec2(0.0, -3.0), p + vec2(0.0, 0.6)], w);
                    painter.circle_filled(p + vec2(0.0, 2.7), 0.9, Color32::WHITE);
                }
                BlockState::Approx => {
                    painter.add(EShape::line(vec![p + vec2(-3.0, 0.8), p + vec2(-1.5, -1.0), p + vec2(0.0, 0.6), p + vec2(1.5, -1.0), p + vec2(3.0, 0.6)], stroke(1.3, Color32::WHITE)));
                }
                BlockState::Failed => {
                    painter.line_segment([p + vec2(-2.4, -2.4), p + vec2(2.4, 2.4)], w);
                    painter.line_segment([p + vec2(2.4, -2.4), p + vec2(-2.4, 2.4)], w);
                }
                BlockState::ZeroFlow => {
                    painter.text(p + vec2(0.0, 0.3), egui::Align2::CENTER_CENTER, "0", FontId::monospace(9.5), Color32::WHITE);
                }
            }
        }
    }

    /// The outline colour a block is painted with: its state colour when block looks are on, else its own stroke (R28).
    pub(super) fn block_outline_color(&self, s: &Shape) -> Color32 {
        let look = self.look.borrow();
        if s.unit_op.is_some() && look.on {
            let state = look.states.get(&s.id).copied().unwrap_or(BlockState::Ready);
            let paint_state = if self.risol_mode && state == BlockState::Ready { BlockState::Solved } else { state };
            return to_c32(paint_state.outline_for(self.color_scheme));
        }
        to_c32(s.style.stroke)
    }

    /// Compact column stage ticks/numbers and attached condenser / kettle reboiler sub-shapes with Q ports (R15).
    fn paint_column_subshapes_and_stages(&self, painter: &Painter, ed: &Editor) {
        let page = ed.page();
        let zoom = self.view.zoom.clamp(0.5, 1.8);
        for s in page.shapes.iter().filter(|s| page.layer_visible(s.layer)) {
            let Some(op) = s.unit_op.as_ref().filter(|o| o.kind == flowdraft::process::UnitOpKind::Column) else { continue };
            let col_cfg = op.column.as_ref();
            let stages = col_cfg.map(|c| c.stages).unwrap_or(10).max(2);
            let condenser = col_cfg.map(|c| c.condenser.as_str()).unwrap_or("total");
            let reboiler = col_cfg.map(|c| c.reboiler).unwrap_or(true);
            let water_draw = col_cfg.map(|c| c.water_draw).unwrap_or(false);
            let water_draw_stage = col_cfg.and_then(|c| c.water_draw_stage).unwrap_or(1);
            let b = s.bounds();
            let rect = Rect::from_min_max(self.view.to_screen(b.min), self.view.to_screen(b.max));
            // Connected port stub lines (only draw stubs for ports that actually have a connector) (R15b)
            let shell_left = rect.left() + rect.width() * (23.0 / 70.0);
            let shell_right = rect.left() + rect.width() * (47.0 / 70.0);
            let shell_top = rect.top() + rect.height() * (8.0 / 200.0);
            let shell_bot = rect.bottom() - rect.height() * (8.0 / 200.0);
            // Condenser / reboiler loops, stubs and sub-shapes follow the column's own state colour (R28).
            let col_color = self.block_outline_color(s);
            let sub_fill = Color32::from_rgb(
                (255.0 - (255.0 - col_color.r() as f32) * 0.12) as u8,
                (255.0 - (255.0 - col_color.g() as f32) * 0.12) as u8,
                (255.0 - (255.0 - col_color.b() as f32) * 0.12) as u8,
            );
            let stub_stroke = stroke(1.2, col_color);
            let mut cond_q_connected = false;
            let mut reb_q_connected = false;
            let mut drawn_ports = Vec::new();
            for c in &page.connectors {
                for ep in [&c.start, &c.end] {
                    if let Endpoint::Attached { shape, point } = ep {
                        if *shape == s.id && !drawn_ports.contains(point) {
                            drawn_ports.push(*point);
                            if let Some(pw) = s.connection_point(*point) {
                                let ps = self.view.to_screen(pw);
                                let pid = s.port_info.get(*point).map(|p| p.id.as_str()).unwrap_or("");
                                if pid.starts_with("feed.") {
                                    painter.line_segment([ps, Pos2::new(shell_left, ps.y)], stub_stroke);
                                } else if pid.starts_with("side_draw.") {
                                    painter.line_segment([ps, Pos2::new(shell_right, ps.y)], stub_stroke);
                                } else if pid == "overhead" {
                                    painter.line_segment([ps, Pos2::new(ps.x, shell_top)], stub_stroke);
                                } else if pid == "bottoms" {
                                    painter.line_segment([ps, Pos2::new(ps.x, shell_bot)], stub_stroke);
                                } else if pid == "condenser_duty" {
                                    cond_q_connected = true;
                                } else if pid == "reboiler_duty" {
                                    reb_q_connected = true;
                                }
                            }
                        }
                    }
                }
            }
            // Stage ticks & numbers (1, every 5th, N) strictly inside column shell (R15c)
            let tick_col = Color32::from_rgba_unmultiplied(52, 64, 84, 110);
            let font = FontId::proportional(7.5 * zoom);
            let top_y = rect.top() + rect.height() * 0.12;
            let bot_y = rect.bottom() - rect.height() * 0.12;
            let span_y = (bot_y - top_y).max(1.0);
            for st_num in 1..=stages {
                if st_num == 1 || st_num == stages || st_num % 5 == 0 {
                    let frac = (st_num - 1) as f32 / (stages - 1) as f32;
                    let y = top_y + frac * span_y;
                    painter.line_segment([Pos2::new(shell_left + 1.5 * zoom, y), Pos2::new(shell_right - 1.5 * zoom, y)], stroke(0.7, tick_col));
                    painter.text(Pos2::new(rect.center().x, y), egui::Align2::CENTER_CENTER, st_num.to_string(), font.clone(), Color32::from_rgb(52, 64, 84));
                }
            }
            // Attached condenser sub-shape (heat-exchanger cooling coil icon) with Q at condenser_duty port & reflux flow-back arrow (R15c)
            let sub_stroke = stroke(1.2, col_color);
            let flow_col = col_color;
            let flow_stroke = stroke(1.2, flow_col);
            let left_arrow = |tip: Pos2| {
                let aw = 4.5 * zoom;
                let ah = 3.0 * zoom;
                painter.add(egui::Shape::convex_polygon(
                    vec![tip, tip + vec2(aw, -ah), tip + vec2(aw, ah)],
                    flow_col,
                    egui::Stroke::NONE,
                ));
            };
            if condenser != "none" {
                let c_r = 8.0 * zoom;
                let c_pos = Pos2::new(rect.right() - c_r - 2.0 * zoom, rect.top() + rect.height() * 0.05);
                painter.line_segment([Pos2::new(rect.center().x, shell_top), Pos2::new(rect.center().x, rect.top() - 6.0 * zoom)], sub_stroke);
                painter.line_segment([Pos2::new(rect.center().x, rect.top() - 6.0 * zoom), Pos2::new(c_pos.x, rect.top() - 6.0 * zoom)], sub_stroke);
                painter.line_segment([Pos2::new(c_pos.x, rect.top() - 6.0 * zoom), Pos2::new(c_pos.x, c_pos.y - c_r)], sub_stroke);
                // Reflux flow-back stream from condenser to stage 1
                painter.line_segment([Pos2::new(c_pos.x, c_pos.y + c_r), Pos2::new(c_pos.x, top_y)], flow_stroke);
                painter.line_segment([Pos2::new(c_pos.x, top_y), Pos2::new(shell_right + 3.0 * zoom, top_y)], flow_stroke);
                left_arrow(Pos2::new(shell_right, top_y));
                painter.circle_filled(c_pos, c_r, sub_fill);
                painter.circle_stroke(c_pos, c_r, sub_stroke);
                let coil = [
                    Pos2::new(c_pos.x - c_r * 0.55, c_pos.y - c_r * 0.35),
                    Pos2::new(c_pos.x - c_r * 0.15, c_pos.y + c_r * 0.35),
                    Pos2::new(c_pos.x + c_r * 0.25, c_pos.y - c_r * 0.35),
                    Pos2::new(c_pos.x + c_r * 0.60, c_pos.y + c_r * 0.35),
                ];
                painter.add(egui::Shape::line(coil.to_vec(), stroke(1.1, col_color)));
                if !cond_q_connected {
                    let q_pos = Pos2::new(rect.right(), c_pos.y);
                    painter.rect_stroke(Rect::from_center_size(q_pos, vec2(6.0 * zoom, 6.0 * zoom)), 0.0, stroke(1.0, to_c32(ENERGY_COLOR)), StrokeKind::Outside);
                    painter.text(q_pos + vec2(5.0 * zoom, 0.0), egui::Align2::LEFT_CENTER, "Q", FontId::proportional(8.0 * zoom), to_c32(ENERGY_COLOR));
                }
                if water_draw {
                    let boot_top = Pos2::new(c_pos.x + c_r * 0.6, c_pos.y + c_r * 0.7);
                    let boot_bot = Pos2::new(c_pos.x + c_r * 0.6, c_pos.y + c_r * 0.7 + 7.0 * zoom);
                    painter.line_segment([boot_top, boot_bot], sub_stroke);
                    painter.text(boot_bot + vec2(3.0 * zoom, 0.0), egui::Align2::LEFT_CENTER, "W", FontId::proportional(7.5 * zoom), Color32::from_rgb(33, 94, 168));
                }
            } else if water_draw {
                let st = water_draw_stage.clamp(1, stages);
                let frac = (st - 1) as f32 / (stages - 1) as f32;
                let wy = top_y + frac * span_y;
                painter.line_segment([Pos2::new(shell_right, wy), Pos2::new(rect.right() + 6.0 * zoom, wy)], stroke(1.1, Color32::from_rgb(33, 94, 168)));
                painter.text(Pos2::new(rect.right() + 8.0 * zoom, wy), egui::Align2::LEFT_CENTER, "W", FontId::proportional(7.5 * zoom), Color32::from_rgb(33, 94, 168));
            }
            // Attached kettle reboiler sub-shape with Q at reboiler_duty port & boilup flow-back arrow (R15c)
            if reboiler {
                let r_sz = vec2(16.0 * zoom, 10.0 * zoom);
                let r_pos = Pos2::new(rect.right() - r_sz.x * 0.5 - 2.0 * zoom, rect.top() + rect.height() * 0.95);
                let k_rect = Rect::from_center_size(r_pos, r_sz);
                painter.line_segment([Pos2::new(rect.center().x, shell_bot), Pos2::new(rect.center().x, rect.bottom() + 6.0 * zoom)], sub_stroke);
                painter.line_segment([Pos2::new(rect.center().x, rect.bottom() + 6.0 * zoom), Pos2::new(r_pos.x, rect.bottom() + 6.0 * zoom)], sub_stroke);
                painter.line_segment([Pos2::new(r_pos.x, rect.bottom() + 6.0 * zoom), Pos2::new(r_pos.x, k_rect.bottom())], sub_stroke);
                // Boilup flow-back stream from reboiler to bottom stage
                painter.line_segment([Pos2::new(r_pos.x, k_rect.top()), Pos2::new(r_pos.x, bot_y)], flow_stroke);
                painter.line_segment([Pos2::new(r_pos.x, bot_y), Pos2::new(shell_right + 3.0 * zoom, bot_y)], flow_stroke);
                left_arrow(Pos2::new(shell_right, bot_y));
                painter.rect_filled(k_rect, 4.0 * zoom, sub_fill);
                painter.rect_stroke(k_rect, 4.0 * zoom, sub_stroke, StrokeKind::Inside);
                if !reb_q_connected {
                    let q_pos = Pos2::new(rect.right(), r_pos.y);
                    painter.rect_stroke(Rect::from_center_size(q_pos, vec2(6.0 * zoom, 6.0 * zoom)), 0.0, stroke(1.0, to_c32(ENERGY_COLOR)), StrokeKind::Outside);
                    painter.text(q_pos + vec2(5.0 * zoom, 0.0), egui::Align2::LEFT_CENTER, "Q", FontId::proportional(8.0 * zoom), to_c32(ENERGY_COLOR));
                }
            }
        }
    }

    /// Hover tooltip showing solved stream or block results; pressing Ctrl pins it (R14).
    fn paint_hover_tooltip(&self, painter: &Painter, ed: &Editor, hover: Option<Pos2>) {
        let Some(res) = ed.doc.results.as_ref() else { return };
        let uctx = UnitCtx::new(ed.doc.unit_set, &ed.doc.custom_units);
        let draw_box = |id: ItemId, at: Pos2| {
            let lines: Vec<String> = if let Some(c) = ed.page().connector(id).filter(|c| c.stream.is_some()) {
                let Some(r) = res.streams.get(&id_text(c.id)) else { return };
                let name = c.stream.as_ref().map(|s| s.name.as_str()).unwrap_or("");
                let mut l = vec![format!("Stream {name}")];
                l.extend(stream_tag_lines_in(r, &[TagField::Temperature, TagField::Pressure, TagField::MassFlow, TagField::VapourFraction], &uctx));
                l
            } else if let Some(s) = ed.page().shape(id).filter(|s| s.unit_op.is_some()) {
                let mut l = vec![s.tag().to_string()];
                if let Some(br) = res.blocks.get(&id_text(s.id)) {
                    if let Some(st) = &br.status {
                        l.push(format!("Status: {st}"));
                    }
                    if let Some(extra) = block_tag_lines_in(br, &uctx) {
                        l.extend(extra);
                    }
                }
                l
            } else {
                return;
            };
            if lines.is_empty() {
                return;
            }
            let galleys: Vec<_> = lines.iter().map(|l| painter.layout_no_wrap(l.clone(), FontId::proportional(11.0), Color32::from_gray(25))).collect();
            let w = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max) + 12.0;
            let h: f32 = galleys.iter().map(|g| g.size().y).sum::<f32>() + 8.0;
            let rect = Rect::from_min_size(at, vec2(w, h));
            painter.rect_filled(rect, 3.0, Color32::from_rgba_unmultiplied(255, 255, 255, 248));
            painter.rect_stroke(rect, 3.0, stroke(1.0, Color32::from_rgb(52, 64, 84)), StrokeKind::Inside);
            let mut y = rect.top() + 4.0;
            for g in galleys {
                let gh = g.size().y;
                painter.galley(Pos2::new(rect.left() + 6.0, y), g, Color32::from_gray(25));
                y += gh;
            }
        };
        for &(id, wp) in self.pinned_tooltips.borrow().iter() {
            draw_box(id, self.view.to_screen(wp) + vec2(10.0, 10.0));
        }
        let Some(hp) = hover else { return };
        if !matches!(self.interaction, Interaction::Idle) || self.lib_drag.is_some() {
            return;
        }
        let wp = self.view.to_world(hp);
        let Some(hit) = ed.hit_test(wp, self.view.px(6.0)) else { return };
        let id = hit.id();
        if painter.ctx().input(|i| i.modifiers.ctrl) && !self.pinned_tooltips.borrow().iter().any(|(pid, _)| *pid == id) {
            self.pinned_tooltips.borrow_mut().push((id, wp));
        }
        if !self.pinned_tooltips.borrow().iter().any(|(pid, _)| *pid == id) {
            draw_box(id, hp + vec2(14.0, 14.0));
        }
    }

    /// A spinner on the badge of every block the engine is solving: a blue disc with a turning `| / - \` glyph.
    fn paint_running(&self, painter: &Painter, ed: &Editor) {
        if self.running_blocks.is_empty() {
            return;
        }
        let page = ed.page();
        let zoom = self.view.zoom.clamp(0.6, 1.5);
        let t = painter.ctx().input(|i| i.time);
        let glyph = ["|", "/", "-", "\\"][((t * 8.0) as usize) % 4];
        for s in page.shapes.iter().filter(|s| s.unit_op.is_some() && self.running_blocks.contains(&s.id.0)) {
            let p = self.view.to_screen(s.center + Vec2::new(s.size.x * 0.5, -s.size.y * 0.5));
            painter.circle(p, 8.0 * zoom, Color32::from_rgb(30, 110, 200), stroke(1.2, Color32::WHITE));
            painter.text(p, egui::Align2::CENTER_CENTER, glyph, FontId::monospace(11.0 * zoom), Color32::WHITE);
        }
        painter.ctx().request_repaint_after(std::time::Duration::from_millis(60));
    }

    /// Simulator results drawn over the page: stream tags, block status
    /// badges and stream tables. The tags and badges follow the page's
    /// "Results" layer (hide the layer to hide them).
    fn paint_results(&self, painter: &Painter, ed: &Editor) {
        let doc = &ed.doc;
        let Some(res) = doc.results.as_ref() else { return };
        let page = ed.page();
        for s in page.shapes.iter().filter(|s| s.kind == ShapeKind::StreamTable && page.layer_visible(s.layer)) {
            self.paint_stream_table(painter, s, doc);
        }
        for s in page.shapes.iter().filter(|s| s.kind == ShapeKind::KpiBox && page.layer_visible(s.layer)) {
            self.paint_kpi_box(painter, s, doc);
        }
        if !page.layers.iter().find(|l| l.name == "Results").is_none_or(|l| l.visible) {
            return;
        }
        let uctx = UnitCtx::new(doc.unit_set, &doc.custom_units);
        // R24: tags scale with the drawing; below a readable size they are left out (the hover tooltip still works).
        let zoom = self.view.zoom;
        if 9.0 * zoom < MIN_LABEL_PX {
            return;
        }
        // R24-F request 6: in RiSol the data tables are a per-page choice, off by default (the hover tooltip still works).
        let tables_on = if self.risol_mode { page.show_data_tables } else { self.show_result_tags };
        // R24-D: tags are placed clear of every line, block, port label and other tag (tidy-PFD rule), every frame,
        // so they follow moved shapes.
        let mut placer = TagPlacer::new(self, page);
        if !self.tag_fields.is_empty() {
            for c in page.connectors.iter().filter(|c| c.stream.is_some() && (tables_on || c.show_callout) && page.layer_visible(c.layer)) {
                let Some(r) = res.streams.get(&id_text(c.id)) else { continue };
                let Some(st) = c.stream.as_ref() else { continue };
                let lines = stream_tag_lines_in(r, &self.tag_fields, &uctx);
                if lines.is_empty() {
                    continue;
                }
                let anchor_w = connector_geometry(page, c).label_pos + c.text_offset;
                let anchor = self.view.to_screen(anchor_w);
                if c.callout_plain || self.compact_tags {
                    let text = lines.join(" | ");
                    let g = painter.layout_no_wrap(text, FontId::proportional(9.5 * zoom), Color32::from_gray(25));
                    let size = g.size() + vec2(8.0, 4.0);
                    let rect = match c.callout_offset {
                        Some(off) => Rect::from_center_size(self.view.to_screen(anchor_w + off), size),
                        None => placer.place_beside_line(self, page, c, size),
                    };
                    placer.taken.push(rect);
                    painter.rect_filled(rect, 0.0, Color32::WHITE);
                    painter.rect_stroke(rect, 0.0, stroke(1.0, Color32::from_gray(60)), StrokeKind::Inside);
                    painter.galley(Pos2::new(rect.left() + 4.0, rect.top() + 2.0), g, Color32::from_gray(25));
                } else {
                    let cells = flowdraft::flowsheet::stream_callout_cells(r, &st.specs, &self.tag_fields, &uctx);
                    let rh = 13.0 * zoom;
                    let w = 112.0 * zoom;
                    let h = rh * cells.len() as f32;
                    let rect = match c.callout_offset {
                        // a box the person dragged stays where they put it
                        Some(off) => Rect::from_center_size(self.view.to_screen(anchor_w + off), vec2(w, h)),
                        None => placer.place_beside_line(self, page, c, vec2(w, h)),
                    };
                    placer.taken.push(rect);
                    // short leader from the stream to the nearest point of its box (§2.3)
                    let near = rect.clamp(anchor);
                    if near.distance(anchor) > 3.0 {
                        painter.line_segment([anchor, near], stroke(0.8, Color32::from_rgb(120, 130, 150)));
                    }
                    painter.rect_filled(rect, 0.0, Color32::WHITE);
                    let divider = stroke(1.0, Color32::from_rgb(208, 213, 221));
                    let c1 = rect.left() + w * 0.24;
                    let c2 = rect.left() + w * 0.72;
                    painter.line_segment([Pos2::new(c1, rect.top()), Pos2::new(c1, rect.bottom())], divider);
                    painter.line_segment([Pos2::new(c2, rect.top()), Pos2::new(c2, rect.bottom())], divider);
                    let font = FontId::proportional(9.0 * zoom);
                    for (i, (prop, val, unit, is_user)) in cells.iter().enumerate() {
                        let y = rect.top() + rh * i as f32;
                        if i > 0 {
                            painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], divider);
                        }
                        let val_col = if *is_user { Color32::from_rgb(29, 79, 145) } else { Color32::from_gray(25) };
                        painter.text(Pos2::new(rect.left() + 3.0, y + rh * 0.5), egui::Align2::LEFT_CENTER, prop, font.clone(), Color32::from_gray(60));
                        painter.text(Pos2::new(c2 - 3.0, y + rh * 0.5), egui::Align2::RIGHT_CENTER, val, font.clone(), val_col);
                        painter.text(Pos2::new(c2 + 3.0, y + rh * 0.5), egui::Align2::LEFT_CENTER, unit, font.clone(), Color32::from_gray(80));
                    }
                    painter.rect_stroke(rect, 0.0, stroke(1.0, Color32::from_rgb(52, 64, 84)), StrokeKind::Inside);
                }
            }
        }
        // R24-F request 8: an energy stream carries its duty after a run. Like the data tables it is hidden
        // until asked for: the page's Stream tags setting, or Show data table on the stream or its block.
        let shown = |c: &Connector| {
            tables_on
                || c.show_callout
                || [&c.start, &c.end].iter().any(|ep| ep.attached_shape().and_then(|id| page.shape(id)).is_some_and(|s| s.show_callout))
        };
        for c in page.connectors.iter().filter(|c| page.layer_visible(c.layer) && shown(c)) {
            let Some(w) = flowdraft::flowsheet::energy_stream_duty(page, res, c) else { continue };
            let Some(shown) = uctx.show(w, flowdraft::unitset::DisplayQuantity::Duty) else { continue };
            let unit = uctx.unit(flowdraft::unitset::DisplayQuantity::Duty);
            let digits = if unit == "W" || unit == "Btu/h" { 0 } else { 1 };
            let text = format!("{shown:.digits$} {unit}");
            let g = painter.layout_no_wrap(text, FontId::proportional(9.0 * zoom), to_c32(ENERGY_COLOR));
            let size = g.size() + vec2(6.0, 2.0);
            let rect = placer.place_beside_line(self, page, c, size);
            placer.taken.push(rect);
            painter.rect_filled(rect, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 235));
            painter.galley(rect.min + vec2(3.0, 1.0), g, to_c32(ENERGY_COLOR));
        }
        {
            // Shaft power / duty of a block in a small tag above or below the symbol, clear of its ports and lines.
            for s in page.shapes.iter().filter(|s| s.unit_op.is_some() && (tables_on || s.show_callout) && page.layer_visible(s.layer)) {
                let Some(lines) = res.blocks.get(&id_text(s.id)).and_then(|br| block_tag_lines_in(br, &uctx)) else { continue };
                let galleys: Vec<_> = lines.iter().map(|l| painter.layout_no_wrap(l.clone(), FontId::proportional(9.5 * zoom), Color32::from_gray(30))).collect();
                let w = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max) + 8.0;
                let h: f32 = galleys.iter().map(|g| g.size().y).sum::<f32>() + 4.0;
                let rect = placer.place_by_block(self, s, vec2(w, h));
                placer.taken.push(rect);
                painter.rect_filled(rect, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 240));
                painter.rect_stroke(rect, 2.0, stroke(1.0, Color32::from_gray(90)), StrokeKind::Inside);
                let mut y = rect.top() + 2.0;
                for g in galleys {
                    let hgt = g.size().y;
                    painter.galley(Pos2::new(rect.left() + 4.0, y), g, Color32::from_gray(30));
                    y += hgt;
                }
            }
        }
        if self.show_badges {
            for s in page.shapes.iter().filter(|s| s.unit_op.is_some() && page.layer_visible(s.layer)) {
                if self.block_state_of(s.id).is_some() && self.look.borrow().on {
                    continue; // a block symbol has its state badge (paint_state_badges)
                }
                let Some(r) = res.blocks.get(&id_text(s.id)) else { continue };
                let badge = block_badge(r);
                if badge == Badge::Ok {
                    continue;
                }
                let p = self.view.to_screen(s.center + Vec2::new(s.size.x * 0.5, -s.size.y * 0.5));
                let (col, glyph) = match badge {
                    Badge::Ok => (Color32::from_rgb(40, 150, 70), "ok"),
                    Badge::Warning => (Color32::from_rgb(220, 150, 0), "warn"),
                    Badge::Error => (Color32::from_rgb(210, 45, 45), "err"),
                };
                let rad = 7.0 * zoom;
                painter.circle(p, rad, col, stroke(1.2, Color32::WHITE));
                let st = stroke(1.6, Color32::WHITE);
                match glyph {
                    "ok" => {
                        painter.line_segment([p + vec2(-3.0, 0.5) * zoom, p + vec2(-0.8, 2.8) * zoom], st);
                        painter.line_segment([p + vec2(-0.8, 2.8) * zoom, p + vec2(3.2, -2.6) * zoom], st);
                    }
                    "warn" => {
                        painter.line_segment([p + vec2(0.0, -3.2) * zoom, p + vec2(0.0, 0.8) * zoom], st);
                        painter.circle_filled(p + vec2(0.0, 3.0) * zoom, 1.0 * zoom, Color32::WHITE);
                    }
                    _ => {
                        painter.line_segment([p + vec2(-2.8, -2.8) * zoom, p + vec2(2.8, 2.8) * zoom], st);
                        painter.line_segment([p + vec2(2.8, -2.8) * zoom, p + vec2(-2.8, 2.8) * zoom], st);
                    }
                }
            }
        }
    }

    /// A stream table shape: the first column names the properties, one
    /// column per stream that has results.
    fn paint_kpi_box(&self, painter: &Painter, s: &Shape, doc: &Document) {
        let b = s.bounds();
        let rect = Rect::from_min_max(self.view.to_screen(b.min), self.view.to_screen(b.max));
        painter.rect_filled(rect, 2.0, Color32::WHITE);
        let border = stroke(1.0, Color32::from_rgb(52, 64, 84));
        let div = stroke(1.0, Color32::from_rgb(208, 213, 221));
        let split_x = rect.left() + rect.width() * 0.48;
        painter.line_segment([Pos2::new(split_x, rect.top()), Pos2::new(split_x, rect.bottom())], div);
        let kpi = s.kpi.as_ref();
        let label = kpi.map(|k| k.label.as_str()).filter(|l| !l.is_empty()).unwrap_or("KPI");
        let uctx = UnitCtx::new(doc.unit_set, &doc.custom_units);
        let val = kpi
            .and_then(|k| {
                let id = k.target_id?;
                let res = doc.results.as_ref()?;
                if let Some(sr) = res.streams.get(&id_text(id)) {
                    let f = match k.field.as_str() {
                        "T" => TagField::Temperature,
                        "P" => TagField::Pressure,
                        "m" => TagField::MassFlow,
                        "n" => TagField::MolarFlow,
                        _ => TagField::VapourFraction,
                    };
                    f.number_text_in(sr, &uctx).map(|n| format!("{n} {}", f.unit_in(&uctx)))
                } else if let Some(br) = res.blocks.get(&id_text(id)) {
                    br.duty.map(|d| uctx.format_with_sig_figs(d, flowdraft::unitset::DisplayQuantity::Duty, 4))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "—".into());
        let font = FontId::proportional(10.0 * self.view.zoom.clamp(0.6, 1.5));
        painter.text(Pos2::new(rect.left() + 5.0, rect.center().y), egui::Align2::LEFT_CENTER, label, font.clone(), Color32::from_gray(70));
        painter.text(Pos2::new(rect.right() - 5.0, rect.center().y), egui::Align2::RIGHT_CENTER, val, font, Color32::from_rgb(29, 79, 145));
        painter.rect_stroke(rect, 2.0, border, StrokeKind::Inside);
    }

    fn paint_stream_table(&self, painter: &Painter, s: &Shape, doc: &Document) {
        let b = s.bounds();
        let rect = Rect::from_min_max(self.view.to_screen(b.min), self.view.to_screen(b.max));
        painter.rect_filled(rect, 0.0, Color32::WHITE);
        let table = flowdraft::flowsheet::stream_table_configured(doc, s.table_config.as_ref());
        let show_border = s.table_config.as_ref().is_none_or(|c| c.show_border);
        let line = stroke(1.0, Color32::from_rgb(52, 64, 84));
        if table.columns.is_empty() {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Stream table: no results yet", FontId::proportional(11.0 * self.view.zoom.clamp(0.6, 1.5)), Color32::from_gray(120));
            if show_border {
                painter.rect_stroke(rect, 0.0, line, StrokeKind::Inside);
            }
            return;
        }
        let rows = table.rows.len() + 1;
        let cols = table.columns.len();
        let rh = rect.height() / rows as f32;
        let c0 = (rect.width() * 0.34).min(rect.width() - 20.0 * cols as f32).max(30.0);
        let cw = (rect.width() - c0) / cols as f32;
        let fs = (rh * 0.62).min(s.style.font_size * self.view.zoom.max(0.3)).max(3.0);
        let font = FontId::proportional(fs);
        let ink = Color32::from_gray(25);
        painter.rect_filled(Rect::from_min_size(rect.min, vec2(rect.width(), rh)), 0.0, Color32::from_rgb(226, 232, 242));
        let corner = if s.table_config.as_ref().is_some_and(|c| c.transposed) { "Stream" } else { "Property" };
        painter.text(Pos2::new(rect.left() + 3.0, rect.top() + rh * 0.5), egui::Align2::LEFT_CENTER, corner, font.clone(), ink);
        for (j, name) in table.columns.iter().enumerate() {
            let cell = Rect::from_min_size(Pos2::new(rect.left() + c0 + cw * j as f32, rect.top()), vec2(cw, rh));
            painter.with_clip_rect(cell).text(cell.center(), egui::Align2::CENTER_CENTER, name, font.clone(), ink);
        }
        for (i, (title, cells)) in table.rows.iter().enumerate() {
            let y = rect.top() + rh * (i + 1) as f32;
            painter.with_clip_rect(Rect::from_min_size(Pos2::new(rect.left(), y), vec2(c0, rh))).text(Pos2::new(rect.left() + 3.0, y + rh * 0.5), egui::Align2::LEFT_CENTER, title, font.clone(), ink);
            for (j, t) in cells.iter().enumerate() {
                let cell = Rect::from_min_size(Pos2::new(rect.left() + c0 + cw * j as f32, y), vec2(cw, rh));
                painter.with_clip_rect(cell).text(Pos2::new(cell.right() - 3.0, cell.center().y), egui::Align2::RIGHT_CENTER, t, font.clone(), ink);
            }
        }
        for i in 0..=rows {
            let y = rect.top() + rh * i as f32;
            painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], line);
        }
        painter.line_segment([Pos2::new(rect.left() + c0, rect.top()), Pos2::new(rect.left() + c0, rect.bottom())], line);
        for j in 0..=cols {
            let x = rect.left() + c0 + cw * j as f32;
            painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], line);
        }
    }

    fn paint_x(&self, painter: &Painter, p: Pos2, color: Color32) {
        let d = 3.5;
        let s = stroke(1.5, color);
        painter.line_segment([p + vec2(-d, -d), p + vec2(d, d)], s);
        painter.line_segment([p + vec2(-d, d), p + vec2(d, -d)], s);
    }

    /// Blue "x" marks on the shape under the cursor show where lines glue.
    fn paint_connection_hints(&self, painter: &Painter, ed: &Editor, hover: Option<Pos2>) {
        let Some(hp) = hover else { return };
        if self.lib_drag.is_some() || matches!(self.interaction, Interaction::Move { .. } | Interaction::Pan | Interaction::Resize { .. } | Interaction::Rotate { .. } | Interaction::RubberBand { .. }) {
            return;
        }
        let w = self.view.to_world(hp);
        let drawing_line = matches!(self.interaction, Interaction::NewConnector { .. } | Interaction::MoveEndpoint { .. });
        let margin = if drawing_line || matches!(self.tool, Tool::Connector(_)) { 16.0 } else { 8.0 };
        let shape = ed.shape_at(w, self.view.px(margin)).and_then(|id| ed.page().shape(id)).filter(|_| self.show_connection_points);
        if let Some(s) = shape {
            if s.port_info.iter().any(|p| !p.is_untyped()) {
                self.paint_typed_ports(painter, ed.page(), s, true, drawing_line, false);
            } else {
                for p in s.connection_points() {
                    self.paint_x(painter, self.view.to_screen(p), ACCENT);
                }
            }
        }
        if drawing_line || matches!(self.tool, Tool::Connector(_)) {
            let exclude = match &self.interaction {
                Interaction::NewConnector { start_shape, .. } => *start_shape,
                _ => None,
            };
            if let Some((_, _, p)) = self.glue_target(ed, w, exclude, self.line_source(ed)) {
                painter.circle_stroke(self.view.to_screen(p), 7.0, stroke(2.0, GLUE));
            }
        } else if let Some((_, _, p)) = self.connection_point_at(ed, hp) {
            painter.circle_stroke(self.view.to_screen(p), 6.0, stroke(1.5, ACCENT));
        }
    }

    fn paint_previews(&self, painter: &Painter, ed: &Editor, hover: Option<Pos2>, st: &mut Stencils) {
        match &self.interaction {
            Interaction::RubberBand { start, current, .. } => {
                let r = Rect::from_two_pos(self.view.to_screen(*start), self.view.to_screen(*current));
                painter.rect_filled(r, 0.0, ACCENT_SOFT);
                painter.rect_stroke(r, 0.0, stroke(1.0, ACCENT), StrokeKind::Middle);
            }
            Interaction::NewConnector { start, start_pos, start_shape, current, routing } => {
                let page = ed.page();
                let start_dir = page.endpoint_position(start).and_then(|p| p.1);
                let role = match (self.stream_role, self.tool) {
                    (Some(role), Tool::Connector(_)) => role,
                    _ => StreamRole::Line,
                };
                let cand_ep = self.drop_endpoint(ed, *current, *start_shape, role, End::End);
                let refused = cand_ep.as_ref().and_then(|ep| ed.glue_allowed(role, End::End, ep).err());
                let (end, end_dir) = match cand_ep {
                    Some(Endpoint::Attached { shape, point }) => {
                        let s = page.shape(shape);
                        (s.and_then(|s| s.connection_point(point)).unwrap_or(*current), s.and_then(|s| s.connection_direction(point)))
                    }
                    Some(Endpoint::Dynamic { shape }) => match page.shape(shape).and_then(|s| s.best_connection_point(*start_pos).map(|i| (s, i))) {
                        Some((s, i)) => (s.connection_point(i).unwrap_or(*current), s.connection_direction(i)),
                        None => (*current, None),
                    },
                    _ => (if self.snap { snap_point(*current, GRID) } else { *current }, None),
                };
                let path = routing::route(*start_pos, start_dir, end, end_dir, *routing);
                let pts: Vec<Pos2> = path.iter().map(|p| self.view.to_screen(*p)).collect();
                let line_col = if refused.is_some() { Color32::from_rgb(180, 35, 24) } else { ACCENT };
                painter.add(EShape::line(pts, stroke(1.5, line_col)));
                painter.circle_filled(self.view.to_screen(*start_pos), 3.5, line_col);
                if let Some(msg) = refused {
                    let cur = self.view.to_screen(*current) + vec2(12.0, 12.0);
                    let galley = painter.layout_no_wrap(msg, FontId::proportional(11.0), Color32::from_rgb(180, 35, 24));
                    let r = Rect::from_min_size(cur, galley.size() + vec2(10.0, 6.0));
                    painter.rect_filled(r, 3.0, Color32::from_rgb(251, 234, 234));
                    painter.rect_stroke(r, 3.0, stroke(1.0, Color32::from_rgb(180, 35, 24)), StrokeKind::Outside);
                    painter.galley(cur + vec2(5.0, 3.0), galley, Color32::from_rgb(180, 35, 24));
                } else if let Some(sid) = ed.shape_at(*current, 0.0) {
                    if let Some(col_sh) = page.shape(sid).filter(|s| s.unit_op.as_ref().is_some_and(|o| o.kind == flowdraft::process::UnitOpKind::Column)) {
                        if let Some(cfg) = col_sh.unit_op.as_ref().and_then(|o| o.column.as_ref()) {
                            let frac = ((current.y - (col_sh.center.y - col_sh.size.y * 0.5)) / col_sh.size.y.max(1.0)).clamp(0.0, 1.0);
                            let stg = cfg.stage_at_fraction(frac);
                            let cur = self.view.to_screen(*current) + vec2(12.0, -18.0);
                            let galley = painter.layout_no_wrap(format!("Stage {stg}"), FontId::proportional(10.5), Color32::from_rgb(29, 79, 145));
                            let r = Rect::from_min_size(cur, galley.size() + vec2(8.0, 4.0));
                            painter.rect_filled(r, 3.0, Color32::from_rgb(232, 239, 249));
                            painter.rect_stroke(r, 3.0, stroke(1.0, Color32::from_rgb(29, 79, 145)), StrokeKind::Outside);
                            painter.galley(cur + vec2(4.0, 2.0), galley, Color32::from_rgb(29, 79, 145));
                        }
                    }
                }
            }
            _ => {}
        }
        // Ghost of a shape being dragged in from the library.
        if let (Some(template), Some(hp)) = (&self.lib_drag, hover) {
            let size = template.size;
            let w = self.view.to_world(hp);
            let tl = w - size * 0.5;
            let tl = if self.snap { snap_point(tl, GRID) } else { tl };
            let mut ghost = template.clone();
            ghost.center = tl + size * 0.5;
            self.paint_shape(painter, &ghost, false, 0.55, st, None);
        }
    }

    // ------------------------------------------------------------------
    // In-place text editor
    // ------------------------------------------------------------------

    pub fn show_text_editor(&mut self, ctx: &egui::Context, ed: &mut Editor) {
        let Some(st) = &mut self.text_edit else { return };
        let page = ed.page();
        let zoom = self.view.zoom;
        let (rect, size) = match page.item(st.id) {
            Some(ItemRef::Shape(s)) => {
                let c = self.view.to_screen(s.center);
                let sz = (vec2(s.size.x, s.size.y) * zoom).max(vec2(110.0, 34.0));
                (Rect::from_center_size(c, sz), s.style.font_size)
            }
            Some(ItemRef::Connector(c)) => {
                let g = connector_geometry(page, c);
                (Rect::from_center_size(self.view.to_screen(g.label_pos), vec2(180.0, 34.0)), c.style.font_size)
            }
            None => {
                self.text_edit = None;
                return;
            }
        };
        let px = (size * zoom).clamp(10.0, 40.0);
        let mut commit = false;
        egui::Area::new(Id::new("flowdraft-text-edit"))
            .fixed_pos(rect.min)
            .order(Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(Color32::WHITE)
                    .stroke(stroke(1.5, ACCENT))
                    .inner_margin(4.0)
                    .corner_radius(2.0)
                    .show(ui, |ui| {
                        let inner = rect.size() - vec2(8.0, 8.0);
                        ui.set_min_size(inner);
                        let r = ui.add(
                            egui::TextEdit::multiline(&mut st.text)
                                .font(FontId::proportional(px))
                                .desired_width(inner.x)
                                .desired_rows(1)
                                .frame(false)
                                .horizontal_align(Align::Center),
                        );
                        // The click that opened the editor can take focus away in
                        // the same frame, so keep asking until we have it; after
                        // that, losing focus (click elsewhere, Esc) finishes editing.
                        st.frames += 1;
                        // (Read focus from memory: the response's own flag is
                        // computed before the text box takes focus.)
                        let on_mini = ui
                            .input(|i| i.pointer.interact_pos())
                            .is_some_and(|p| self.mini_rect.is_some_and(|m| m.expand(2.0).contains(p)));
                        if ui.memory(|m| m.has_focus(r.id)) {
                            st.had_focus = true;
                        } else if on_mini {
                            // Clicking the mini toolbar keeps the editor open.
                            r.request_focus();
                        } else if st.had_focus || st.frames > 30 {
                            commit = true;
                        } else {
                            r.request_focus();
                        }
                        if ui.input(|i| i.key_pressed(Key::Enter) && i.modifiers.command) {
                            commit = true;
                        }
                    });
            });
        // Mini toolbar above the text being edited: bold, italic, underline,
        // size and colour of the text.
        if !commit {
            let id = self.text_edit.as_ref().map(|t| t.id).unwrap();
            let style = match ed.page().item(id) {
                Some(ItemRef::Shape(s)) => s.style.clone(),
                Some(ItemRef::Connector(c)) => c.style.clone(),
                None => Style::default(),
            };
            if !ed.is_selected(id) {
                ed.select(id, false);
            }
            let pos = rect.min - vec2(0.0, 34.0);
            let area = egui::Area::new(Id::new("flowdraft-mini-toolbar")).fixed_pos(pos).order(Order::Foreground).show(ctx, |ui| {
                egui::Frame::popup(ui.style()).inner_margin(3.0).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let b = ui.add(egui::Button::new(egui::RichText::new("B").strong()).selected(style.bold).min_size(vec2(22.0, 20.0)));
                        super::panels::remember(ui.ctx(), "mini-bold", b.rect);
                        if b.clicked() {
                            let v = !style.bold;
                            ed.edit_selected_styles("bold", move |s| s.bold = v);
                        }
                        if ui.add(egui::Button::new(egui::RichText::new("I").italics()).selected(style.italic).min_size(vec2(22.0, 20.0))).clicked() {
                            let v = !style.italic;
                            ed.edit_selected_styles("italic", move |s| s.italic = v);
                        }
                        if ui.add(egui::Button::new(egui::RichText::new("U").underline()).selected(style.underline).min_size(vec2(22.0, 20.0))).clicked() {
                            let v = !style.underline;
                            ed.edit_selected_styles("underline", move |s| s.underline = v);
                        }
                        if ui.add(egui::Button::new("A−").min_size(vec2(24.0, 20.0))).on_hover_text("Smaller text").clicked() {
                            let v = (style.font_size - 1.0).max(6.0);
                            ed.edit_selected_styles("font", move |s| s.font_size = v);
                        }
                        ui.label(egui::RichText::new(format!("{:.0} pt", style.font_size)).small());
                        if ui.add(egui::Button::new("A+").min_size(vec2(24.0, 20.0))).on_hover_text("Larger text").clicked() {
                            let v = (style.font_size + 1.0).min(96.0);
                            ed.edit_selected_styles("font", move |s| s.font_size = v);
                        }
                        for c in [Color::BLACK, Color::rgb(43, 87, 154), Color::rgb(192, 0, 0), Color::rgb(84, 130, 53)] {
                            let (r, resp) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                            ui.painter().rect_filled(r, 2.0, to_c32(c));
                            if style.text_color == c {
                                ui.painter().rect_stroke(r.expand(1.0), 2.0, stroke(1.0, ACCENT), StrokeKind::Outside);
                            }
                            if resp.on_hover_text("Text colour").clicked() {
                                ed.edit_selected_styles("text-color", move |s| s.text_color = c);
                            }
                        }
                    });
                });
            });
            self.mini_rect = Some(area.response.rect);
        }
        if commit {
            let st = self.text_edit.take().unwrap();
            ed.set_text(st.id, st.text.trim_end_matches('\n'));
            self.mini_rect = None;
            if let Some((zoom, pan)) = self.zoom_restore.take() {
                self.view.zoom = zoom;
                self.view.pan = pan;
            }
        }
    }
}

fn context_menu(ui: &mut Ui, has_sel: bool, shapes: usize, can_paste: bool, cmds: &mut Vec<Command>) {
    let mut item = |ui: &mut Ui, enabled: bool, label: &str, shortcut: &str, cmd: Command| {
        if ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(shortcut)).clicked() {
            cmds.push(cmd);
            ui.close_menu();
        }
    };
    item(ui, has_sel, "Edit text", "F2", Command::EditText);
    ui.separator();
    item(ui, has_sel, "Cut", "Ctrl+X", Command::Cut);
    item(ui, has_sel, "Copy", "Ctrl+C", Command::Copy);
    item(ui, can_paste, "Paste", "Ctrl+V", Command::Paste);
    item(ui, has_sel, "Duplicate", "Ctrl+D", Command::Duplicate);
    item(ui, has_sel, "Delete", "Del", Command::Delete);
    ui.separator();
    item(ui, shapes > 0, "Bring to front", "", Command::BringToFront);
    item(ui, shapes > 0, "Send to back", "", Command::SendToBack);
    item(ui, shapes > 0, "Rotate 90° right", "", Command::Rotate(90.0));
    item(ui, shapes > 0, "Rotate 90° left", "", Command::Rotate(-90.0));
    ui.separator();
    item(ui, true, "Select all", "Ctrl+A", Command::SelectAll);
}

/// Ink of the canvas background mark (R24-D request 1): black at 8 % on the white sheet. Drawn as the opaque grey that 8 %
/// black gives on white, so the round caps and bubbles that overlap the outline do not show darker spots. The sheet is
/// white in the light and the dark theme, so the mark is the same faint grey in both.
pub const FLASK_INK: Color32 = Color32::from_gray(235);

/// The approved R24 flask (queued/audit-ux/risol-flask-rounder.svg; logo units, `scale` = page pixels per unit): lip,
/// rounded shoulders and bottom corners, a gently curved base, the liquid line and five reaction bubbles. No wordmark.
pub fn paint_risol_flask(p: &Painter, pos: Pos2, scale: f32) {
    use egui::epaint::{PathShape, QuadraticBezierShape};
    let at = |x: f32, y: f32| pos + vec2(x, y) * scale;
    let ink = FLASK_INK;
    let outline = Stroke::new(1.8 * scale, ink);
    let tol = Some(0.05 * scale.max(0.5));
    let quad = |a: Pos2, c: Pos2, b: Pos2| QuadraticBezierShape::from_points_stroke([a, c, b], false, Color32::TRANSPARENT, Stroke::NONE).flatten(tol);
    // the body, one open path from the top of the left neck to the top of the right neck
    let mut pts: Vec<Pos2> = vec![at(-6.0, -15.0), at(-6.0, -7.5)];
    let mut push = |v: Vec<Pos2>, pts: &mut Vec<Pos2>| pts.extend(v.into_iter().skip(1));
    push(quad(at(-6.0, -7.5), at(-6.0, -5.5), at(-7.0, -4.0)), &mut pts);
    pts.push(at(-12.5, 5.0));
    push(quad(at(-12.5, 5.0), at(-16.0, 12.0), at(-10.0, 12.0)), &mut pts);
    push(quad(at(-10.0, 12.0), at(0.0, 13.0), at(10.0, 12.0)), &mut pts);
    push(quad(at(10.0, 12.0), at(16.0, 12.0), at(12.5, 5.0)), &mut pts);
    pts.push(at(7.0, -4.0));
    push(quad(at(7.0, -4.0), at(6.0, -5.5), at(6.0, -7.5)), &mut pts);
    pts.push(at(6.0, -15.0));
    let (a, b) = (pts[0], *pts.last().unwrap());
    p.add(PathShape::line(pts, outline));
    // the lip, a slightly wider rim
    p.add(PathShape::line(vec![at(-7.0, -15.0), at(7.0, -15.0)], outline));
    // round caps (egui strokes end square)
    for e in [a, b, at(-7.0, -15.0), at(7.0, -15.0)] {
        p.circle_filled(e, outline.width * 0.5, ink);
    }
    // liquid line with round ends
    let liquid = Stroke::new(1.5 * scale, ink);
    p.add(PathShape::line(vec![at(-9.0, 4.0), at(9.0, 4.0)], liquid));
    for e in [at(-9.0, 4.0), at(9.0, 4.0)] {
        p.circle_filled(e, liquid.width * 0.5, ink);
    }
    // reaction bubbles: two in the liquid, three rising through the neck
    let bubble = Stroke::new(1.0 * scale, ink);
    for (x, y, r) in [(-4.0, 8.0, 1.6), (3.5, 9.0, 1.2), (1.0, 0.5, 1.2), (-1.5, -5.0, 0.9), (1.5, -10.5, 0.7)] {
        p.circle_stroke(at(x, y), r * scale, bubble);
    }
}

/// Places result tags so they cross no line (R24-D, the tidy-PFD rule): every connector segment, every block body and
/// its port labels and stream labels, and the tags already placed are obstacles; the first candidate position that is
/// clear wins, else the one with the fewest hits.
struct TagPlacer {
    segments: Vec<(Pos2, Pos2, ItemId)>,
    blocks: Vec<(Rect, ItemId)>,
    pub taken: Vec<Rect>,
}

impl TagPlacer {
    fn new(cv: &Canvas, page: &flowdraft::model::Page) -> Self {
        let mut segments = Vec::new();
        for c in page.connectors.iter().filter(|c| page.layer_visible(c.layer)) {
            let path: Vec<Pos2> = page.connector_path(c).iter().map(|p| cv.view.to_screen(*p)).collect();
            for w in path.windows(2) {
                segments.push((w[0], w[1], c.id));
            }
        }
        let mut blocks = Vec::new();
        let mut taken = Vec::new();
        for s in page.shapes.iter().filter(|s| page.layer_visible(s.layer) && !matches!(s.kind, ShapeKind::Container | ShapeKind::TitleBlock)) {
            let b = s.bounds();
            // the body plus a margin for its text label and port labels
            let r = Rect::from_min_max(cv.view.to_screen(b.min), cv.view.to_screen(b.max)).expand(4.0);
            blocks.push((r, s.id));
            if !s.text.is_empty() {
                // the tag text sits below the symbol (or centred on it)
                let lab = Rect::from_center_size(Pos2::new(r.center().x, r.bottom() + 8.0), vec2(r.width().max(40.0), 14.0));
                taken.push(lab);
            }
        }
        for c in page.connectors.iter().filter(|c| c.stream.is_some()) {
            // the stream number/name label
            let lp = cv.view.to_screen(connector_geometry(page, c).label_pos + c.text_offset);
            taken.push(Rect::from_center_size(lp, vec2(22.0, 14.0)));
        }
        Self { segments, blocks, taken }
    }

    fn hits(&self, r: Rect, own: Option<ItemId>) -> usize {
        let r = r.expand(2.0);
        let seg = self.segments.iter().filter(|(a, b, _)| segment_hits_rect(*a, *b, r)).count();
        let blk = self.blocks.iter().filter(|(b, id)| Some(*id) != own && b.intersects(r)).count();
        let own_blk = self.blocks.iter().filter(|(b, id)| Some(*id) == own && b.intersects(r)).count();
        let tags = self.taken.iter().filter(|t| t.intersects(r)).count();
        seg * 3 + blk * 3 + own_blk * 4 + tags * 2
    }

    fn best(&self, cands: Vec<Rect>, own: Option<ItemId>) -> Rect {
        let mut best = cands[0];
        let mut best_h = usize::MAX;
        for c in cands {
            let h = self.hits(c, own);
            if h == 0 {
                return c;
            }
            if h < best_h {
                best_h = h;
                best = c;
            }
        }
        best
    }

    /// A stream's tag sits beside its line: above or below a horizontal run, left or right of a vertical one, at the
    /// middle of the longest segment first, then nearer its ends.
    fn place_beside_line(&self, cv: &Canvas, page: &flowdraft::model::Page, c: &flowdraft::model::Connector, size: egui::Vec2) -> Rect {
        let path: Vec<Pos2> = page.connector_path(c).iter().map(|p| cv.view.to_screen(*p)).collect();
        let gap = 6.0;
        let mut segs: Vec<(Pos2, Pos2)> = path.windows(2).map(|w| (w[0], w[1])).collect();
        segs.sort_by(|a, b| b.0.distance(b.1).total_cmp(&a.0.distance(a.1)));
        let mut cands = Vec::new();
        for (a, b) in segs.iter().take(3) {
            let horizontal = (b.x - a.x).abs() >= (b.y - a.y).abs();
            for t in [0.5_f32, 0.3, 0.7] {
                let m = a.lerp(*b, t);
                if horizontal {
                    cands.push(Rect::from_min_size(Pos2::new(m.x - size.x * 0.5, m.y - gap - size.y), size));
                    cands.push(Rect::from_min_size(Pos2::new(m.x - size.x * 0.5, m.y + gap), size));
                } else {
                    cands.push(Rect::from_min_size(Pos2::new(m.x + gap, m.y - size.y * 0.5), size));
                    cands.push(Rect::from_min_size(Pos2::new(m.x - gap - size.x, m.y - size.y * 0.5), size));
                }
            }
        }
        if cands.is_empty() {
            let p = path.first().copied().unwrap_or_default();
            return Rect::from_min_size(p, size);
        }
        self.best(cands, None)
    }

    /// A block's tag sits above or below the symbol (then left or right of it), clear of its ports and lines.
    fn place_by_block(&self, cv: &Canvas, s: &flowdraft::model::Shape, size: egui::Vec2) -> Rect {
        let b = s.bounds();
        let r = Rect::from_min_max(cv.view.to_screen(b.min), cv.view.to_screen(b.max));
        let g = 6.0;
        let cx = r.center().x - size.x * 0.5;
        let cy = r.center().y - size.y * 0.5;
        let cands = vec![
            Rect::from_min_size(Pos2::new(cx, r.top() - g - size.y), size),
            Rect::from_min_size(Pos2::new(cx, r.bottom() + g + 14.0), size),
            Rect::from_min_size(Pos2::new(r.right() + g, r.top() - g - size.y), size),
            Rect::from_min_size(Pos2::new(r.left() - g - size.x, r.top() - g - size.y), size),
            Rect::from_min_size(Pos2::new(r.right() + g, cy), size),
            Rect::from_min_size(Pos2::new(r.left() - g - size.x, cy), size),
            Rect::from_min_size(Pos2::new(cx, r.top() - 2.0 * g - 2.0 * size.y), size),
            Rect::from_min_size(Pos2::new(cx, r.bottom() + 2.0 * g + 14.0 + size.y), size),
        ];
        self.best(cands, Some(s.id))
    }
}

/// Does segment a–b cross or touch rectangle r?
fn segment_hits_rect(a: Pos2, b: Pos2, r: Rect) -> bool {
    if r.contains(a) || r.contains(b) {
        return true;
    }
    let (min, max) = (a.min(b), a.max(b));
    if max.x < r.left() || min.x > r.right() || max.y < r.top() || min.y > r.bottom() {
        return false;
    }
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    let side = |p: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let s0 = side(corners[0]);
    corners.iter().any(|c| side(*c).signum() != s0.signum()) || s0 == 0.0
}


/// R30: `p` (a free end of connector `id`) moved onto the level of the connector's other end when it is within `reach`
/// horizontally or vertically, so a feed or product line can be made straight even when the port is off the grid.
fn level_with_other_end(ed: &Editor, id: ItemId, which: End, p: Point, reach: f32) -> Point {
    let page = ed.page();
    let Some(c) = page.connector(id) else { return p };
    let other = c.endpoint(if which == End::Start { End::End } else { End::Start });
    let Some((q, _)) = page.endpoint_position(other) else { return p };
    let mut out = p;
    if (p.y - q.y).abs() <= reach {
        out.y = q.y;
    }
    if (p.x - q.x).abs() <= reach {
        out.x = q.x;
    }
    out
}

/// R30: the stream role a line takes when it starts or ends on a process block's port (material, energy or signal);
/// None for a free end, a plain drawing shape or an untyped port.
fn port_stream_role(ed: &Editor, ep: &Endpoint) -> Option<StreamRole> {
    let Endpoint::Attached { shape, point } = ep else { return None };
    let s = ed.page().shape(*shape).filter(|s| s.unit_op.is_some())?;
    match s.port_info.get(*point)?.kind {
        PortKind::Material => Some(StreamRole::Material),
        PortKind::Energy => Some(StreamRole::Energy),
        PortKind::Signal => Some(StreamRole::Signal),
        PortKind::Any => None,
    }
}

/// R30: the flow direction of the block port an endpoint is glued to.
fn port_dir(ed: &Editor, ep: &Endpoint) -> Option<PortDirection> {
    let Endpoint::Attached { shape, point } = ep else { return None };
    let s = ed.page().shape(*shape).filter(|s| s.unit_op.is_some())?;
    Some(s.port_info.get(*point)?.direction)
}
