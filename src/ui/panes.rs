//! Visio-style panes: the Shapes window (left), docked task panes (right:
//! Format Shape, Size & Position, Shape Data, Layers) and the floating
//! Find and Replace, Print and Pan & Zoom windows.

use super::app::DiagramApp;
use super::commands::{Command, Pane, Tool};
use super::panels::{self, remember};
use super::theme::*;
use super::icons::{self, Icon, INK};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, CursorIcon, FontId, Pos2, Rect, RichText, Sense, StrokeKind, Ui};
use flowdraft::editor::AUTOCONNECT_DIRS;
use flowdraft::geometry::{Point, Vec2};
use flowdraft::model::*;
use flowdraft::stencil::StencilDef;

/// Find and Replace dialog state.
#[derive(Default)]
pub struct FindState {
    pub needle: String,
    pub replace: String,
    pub match_case: bool,
    pub all_pages: bool,
    pub cursor: usize,
    pub message: String,
}

/// Print dialog state.
pub struct PrintState {
    pub all_pages: bool,
    /// Paper to print on ("Same as page" = no tiling).
    pub paper: String,
    pub orientation: Orientation,
}

impl Default for PrintState {
    fn default() -> Self {
        Self { all_pages: false, paper: "A4".into(), orientation: Orientation::Landscape }
    }
}

/// Where a pin point sits on a shape (Size & Position pane).
const PINS: [(&str, f32, f32); 9] = [
    ("Center", 0.0, 0.0),
    ("Top-left", -0.5, -0.5),
    ("Top-center", 0.0, -0.5),
    ("Top-right", 0.5, -0.5),
    ("Middle-left", -0.5, 0.0),
    ("Middle-right", 0.5, 0.0),
    ("Bottom-left", -0.5, 0.5),
    ("Bottom-center", 0.0, 0.5),
    ("Bottom-right", 0.5, 0.5),
];

fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).small().strong().color(Color32::from_gray(90)));
}

/// One master in list view: 24 px icon + full name on a 26 px row.
fn list_row(ui: &mut Ui, thumb: Option<egui::TextureId>, aspect: f32, name: &str, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click_and_drag());
    let bg = if selected {
        Color32::from_rgb(204, 228, 247)
    } else if resp.hovered() {
        Color32::from_rgb(229, 241, 251)
    } else {
        Color32::TRANSPARENT
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, bg);
    let icon = Rect::from_min_size(rect.min + vec2(6.0, 1.0), vec2(24.0, 24.0));
    if let Some(t) = thumb {
        let (w, h) = if aspect >= 1.0 { (icon.width(), icon.width() / aspect) } else { (icon.height() * aspect, icon.height()) };
        p.image(t, Rect::from_center_size(icon.center(), vec2(w, h)), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    }
    let text_rect = Rect::from_min_max(Pos2::new(icon.max.x + 8.0, rect.min.y), rect.max);
    let galley = p.layout_no_wrap(name.to_string(), FontId::proportional(12.0), Color32::from_gray(30));
    let pos = Pos2::new(text_rect.min.x, rect.center().y - galley.size().y * 0.5);
    p.with_clip_rect(text_rect).galley(pos, galley, Color32::from_gray(30));
    if selected {
        p.rect_stroke(rect, 0.0, stroke(1.0, ACCENT), StrokeKind::Inside);
    }
    resp
}

/// A 28 px pane header: title (optionally with a menu chevron), then pin or
/// minimise and close buttons on the right. Returns the header response and
/// which buttons were clicked: (title, pin/minimise, close).
pub(super) fn pane_header(ui: &mut Ui, key: &str, title: &str, chevron: bool, second: Icon, second_tip: &str) -> (egui::Response, bool, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 0.0, PANEL_BG);
    p.line_segment([rect.left_bottom(), rect.right_bottom()], stroke(1.0, HAIRLINE));
    let tw = p.layout_no_wrap(title.to_string(), FontId::proportional(14.0), Color32::from_gray(50)).size().x;
    let tr = Rect::from_min_size(rect.min + vec2(6.0, 3.0), vec2(tw + if chevron { 20.0 } else { 6.0 }, 22.0));
    let title_resp = ui.interact(tr, ui.make_persistent_id(("pane-title", key)), if chevron { Sense::click() } else { Sense::hover() });
    remember(ui.ctx(), &format!("{key}-title"), tr);
    if chevron && title_resp.hovered() {
        ui.painter().rect_filled(tr, 2.0, Color32::from_rgb(225, 236, 249));
    }
    ui.painter().text(pos2(tr.left() + 3.0, rect.center().y), Align2::LEFT_CENTER, title, FontId::proportional(14.0), Color32::from_gray(50));
    if chevron {
        icons::chevron(ui.painter(), pos2(tr.right() - 9.0, rect.center().y + 1.0), 7.0, INK);
    }
    let mut out = [false; 2];
    for (i, (icon, tip, name)) in [(Icon::Close, "Close", "close"), (second, second_tip, "second")].into_iter().enumerate() {
        let r = Rect::from_center_size(pos2(rect.right() - 14.0 - i as f32 * 24.0, rect.center().y), vec2(22.0, 22.0));
        let resp = ui.interact(r, ui.make_persistent_id(("pane-btn", key, name)), Sense::click()).on_hover_text(tip);
        remember(ui.ctx(), &format!("{key}-{name}"), r);
        if resp.hovered() {
            ui.painter().rect_filled(r, 2.0, Color32::from_rgb(225, 236, 249));
        }
        icons::draw(ui.painter(), icon, r.shrink(5.0), INK);
        out[i] = resp.clicked();
    }
    (title_resp, out[1], out[0])
}

impl DiagramApp {
    // ------------------------------------------------------------------
    // Shapes window
    // ------------------------------------------------------------------

    fn stencil_open(&self, category: &str) -> bool {
        match self.editor.doc.open_stencils.as_ref() {
            // "Drawing only" starts closed (R24-F)
            None => category != flowdraft::stencil::DRAWING_ONLY,
            Some(l) => l.iter().any(|c| c == category),
        }
    }

    fn set_stencil_open(&mut self, category: &str, open: bool) {
        let all: Vec<String> = self.stencils.lib.categories().into_iter().map(str::to_string).collect();
        let mut list = self.editor.doc.open_stencils.clone().unwrap_or_else(|| all.iter().filter(|c| self.stencil_open(c)).cloned().collect());
        list.retain(|c| c != category);
        if open {
            list.push(category.to_string());
        }
        list.sort_by_key(|c| all.iter().position(|a| a == c).unwrap_or(usize::MAX));
        let default: Vec<String> = all.iter().filter(|c| *c != flowdraft::stencil::DRAWING_ONLY).cloned().collect();
        self.editor.doc.open_stencils = if list == default { None } else { Some(list) };
        self.editor.dirty = true;
    }

    fn master_widget(&mut self, ui: &mut Ui, def: &StencilDef, cmds: &mut Vec<Command>, list: bool, tile_w: f32) {
        let ctx = ui.ctx().clone();
        let thumb = self.stencils.thumbnail(&ctx, def);
        let aspect = def.default_size.x / def.default_size.y;
        let selected = self.canvas.quick_master.as_ref().is_some_and(|m| m.kind == ShapeKind::Stencil(def.id.clone()));
        let resp = if list {
            list_row(ui, thumb, aspect, &def.name, selected)
        } else {
            panels::tile(ui, vec2(tile_w, 66.0), selected, &panels::short_label(&def.name, 34), |p, r| {
                if let Some(tex) = thumb {
                    let (w, h) = if aspect >= r.width() / r.height() { (r.width(), r.width() / aspect) } else { (r.height() * aspect, r.height()) };
                    p.image(tex, Rect::from_center_size(r.center(), vec2(w, h)), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
            })
        };
        let resp = resp
            .on_hover_text(format!("{}\n{}\nClick: use with AutoConnect · drag onto the page · double-click to add", def.name, def.id))
            .on_hover_cursor(CursorIcon::Grab);
        remember(&ctx, &format!("stencil-{}", def.id), resp.rect);
        if resp.drag_started() {
            self.canvas.lib_drag = Some(def.make_shape(ItemId(0), Point::ZERO));
        }
        if resp.double_clicked() {
            cmds.push(Command::AddTemplate(def.make_shape(ItemId(0), Point::ZERO)));
        } else if resp.clicked() {
            self.canvas.quick_master = Some(def.make_shape(ItemId(0), Point::ZERO));
            self.status = format!("{} selected: hover a shape and click a blue arrow to add it connected.", def.name);
        }
    }

    pub(super) fn shapes_window(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (_, minimise, close) = pane_header(ui, "shapes", "Shapes", false, Icon::Minimise, "Minimise the Shapes window");
        if minimise {
            self.shapes_minimised = true;
        }
        if close {
            cmds.push(Command::ToggleShapesWindow);
        }
        let cats: Vec<String> = self.stencils.lib.categories().into_iter().map(str::to_string).collect();
        let open_cats: Vec<String> = cats.iter().filter(|c| self.stencil_open(c)).cloned().collect();
        if let Some(a) = &self.active_stencil {
            if !open_cats.contains(a) {
                self.active_stencil = None;
            }
        }

        // More Shapes ▾ : open/close stencils for this document, and the view.
        let (mr, mresp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
        remember(ui.ctx(), "more-shapes", mr);
        if mresp.hovered() {
            ui.painter().rect_filled(mr, 0.0, Color32::from_rgb(229, 241, 251));
        }
        icons::draw(ui.painter(), Icon::ShapesWindow, Rect::from_min_size(mr.min + vec2(8.0, 5.0), vec2(16.0, 16.0)), INK);
        ui.painter().text(pos2(mr.left() + 32.0, mr.center().y), Align2::LEFT_CENTER, "More Shapes", FontId::proportional(12.0), Color32::from_gray(40));
        icons::chevron(ui.painter(), pos2(mr.left() + 112.0, mr.center().y + 1.0), 7.0, INK);
        let id = ui.make_persistent_id("more-shapes-menu");
        if mresp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        egui::popup_below_widget(ui, id, &mresp, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
            ui.set_min_width(230.0);
            ui.label(RichText::new(if self.risol { "Shape groups" } else { "P&ID stencils" }).small().strong());
            for c in &cats {
                let mut open = self.stencil_open(c);
                let r = ui.checkbox(&mut open, c);
                remember(ui.ctx(), &format!("more-{c}"), r.rect);
                if r.changed() {
                    self.set_stencil_open(c, open);
                    if open {
                        self.active_stencil = Some(c.clone());
                    }
                }
            }
            ui.separator();
            ui.label(RichText::new("View").small().strong());
            let r = ui.radio(self.shapes_list, "Icons and names");
            remember(ui.ctx(), "shapes-view", r.rect);
            if r.clicked() {
                self.shapes_list = true;
            }
            if ui.radio(!self.shapes_list, "Icons only").clicked() {
                self.shapes_list = false;
            }
            ui.separator();
            if ui.button("Reload stencil folder").clicked() {
                cmds.push(Command::ReloadStencils);
            }
            if ui.button("Choose stencil folder…").clicked() {
                cmds.push(Command::ChooseStencilFolder);
            }
        });

        // Search shapes.
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let r = ui.add(egui::TextEdit::singleline(&mut self.stencils.search).hint_text("Search shapes").desired_width(ui.available_width() - 46.0));
            remember(ui.ctx(), "shapes-search", r.rect);
            let (sr, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
            icons::draw(ui.painter(), Icon::Search, sr, CAPTION);
        });
        ui.add_space(4.0);

        // Stacked stencil title bars (Quick Shapes first, then each open stencil).
        let titles: Vec<Option<String>> = std::iter::once(None).chain(open_cats.iter().cloned().map(Some)).collect();
        // never more than about a third of the pane, so a small window still shows rows of shapes (the list scrolls)
        let bars_h = (titles.len() as f32 * 22.0).min(self.stencil_split.max(44.0)).min((ui.available_height() * 0.34).max(66.0));
        egui::ScrollArea::vertical().id_salt("stencil-titles").drag_to_scroll(false).max_height(bars_h).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for t in &titles {
                let name = t.clone().unwrap_or_else(|| "Quick Shapes".to_string());
                let active = *t == self.active_stencil;
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                remember(ui.ctx(), &format!("stencil-title-{name}"), r);
                let bg = if active {
                    Color32::WHITE
                } else if resp.hovered() {
                    Color32::from_rgb(229, 241, 251)
                } else {
                    PANEL_BG
                };
                ui.painter().rect_filled(r, 0.0, bg);
                ui.painter().line_segment([r.left_bottom(), r.right_bottom()], stroke(1.0, HAIRLINE));
                if active {
                    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 0.0, ACCENT);
                }
                let color = if active { ACCENT } else { Color32::from_gray(60) };
                ui.painter().text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, name.to_uppercase(), FontId::proportional(11.0), color);
                if resp.clicked() {
                    self.active_stencil = t.clone();
                    self.stencils.search.clear();
                }
            }
        });

        // Draggable divider between the title bars and the shapes list.
        let (dr, dresp) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::drag());
        remember(ui.ctx(), "stencil-divider", dr);
        ui.painter().line_segment([pos2(dr.left(), dr.center().y), pos2(dr.right(), dr.center().y)], stroke(1.0, Color32::from_gray(200)));
        if dresp.hovered() || dresp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
        if dresp.dragged() {
            self.stencil_split = (self.stencil_split + dresp.drag_delta().y).clamp(44.0, 400.0);
        }

        // The active stencil's masters (or search results).
        let list = self.shapes_list;
        let tile_w = ((ui.available_width() - 4.0 - 18.0) / 2.0).floor().clamp(72.0, 112.0);
        let filter = self.stencils.search.trim().to_string();
        egui::Frame::new().fill(Color32::WHITE).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            egui::ScrollArea::vertical().id_salt("stencil-masters").drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = if list { 0.0 } else { 4.0 };
                if !filter.is_empty() {
                    caption(ui, "SEARCH RESULTS");
                    let mut seen = std::collections::HashSet::new();
                    let hits: Vec<StencilDef> = cats
                        .iter()
                        .flat_map(|c| self.stencils.lib.search(c, &filter).cloned().collect::<Vec<_>>())
                        .filter(|d| seen.insert(d.id.clone()))
                        .collect();
                    if hits.is_empty() {
                        ui.label(RichText::new("No matching shapes.").small().color(Color32::from_gray(110)));
                    }
                    self.master_grid(ui, &hits, cmds, list, tile_w);
                } else {
                    match self.active_stencil.clone() {
                        None => panels::quick_shapes(ui, &mut self.canvas, cmds, tile_w, list),
                        Some(c) => {
                            let mut defs: Vec<StencilDef> = self.stencils.lib.search(&c, "").cloned().collect();
                            if self.canvas.risol_mode {
                                defs.sort_by_cached_key(flowdraft::stencil::beginner_rank);
                            }
                            self.master_grid(ui, &defs, cmds, list, tile_w);
                        }
                    }
                }
                if !self.stencils.warnings.is_empty() {
                    ui.label(RichText::new(format!("! {} file(s) skipped", self.stencils.warnings.len())).small().color(Color32::from_rgb(170, 90, 0)))
                        .on_hover_text(self.stencils.warnings.join("\n"));
                }
            });
        });
    }

    /// The minimised Shapes window: a narrow rail with the expand button and
    /// one button per open stencil.
    pub(super) fn shapes_rail(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        let _ = &cmds;
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add_space(4.0);
        let (r, resp) = ui.allocate_exact_size(vec2(26.0, 24.0), Sense::click());
        remember(ui.ctx(), "shapes-expand", r);
        if resp.hovered() {
            ui.painter().rect_filled(r, 2.0, Color32::from_rgb(225, 236, 249));
        }
        icons::draw(ui.painter(), Icon::Expand, r.shrink(4.0), INK);
        if resp.on_hover_text("Expand the Shapes window").clicked() {
            self.shapes_minimised = false;
        }
        ui.add_space(4.0);
        let cats: Vec<String> = self.stencils.lib.categories().into_iter().filter(|c| self.stencil_open(c)).map(str::to_string).collect();
        for t in std::iter::once(None).chain(cats.into_iter().map(Some)) {
            let name = t.clone().unwrap_or_else(|| "Quick Shapes".to_string());
            let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
            let active = t == self.active_stencil;
            if active || resp.hovered() {
                ui.painter().rect_filled(r, 2.0, if active { Color32::WHITE } else { Color32::from_rgb(225, 236, 249) });
            }
            let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).filter(|c| c.is_alphanumeric()).take(2).collect();
            ui.painter().rect_stroke(r.shrink(4.0), 2.0, stroke(1.0, if active { ACCENT } else { Color32::from_gray(150) }), StrokeKind::Inside);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, initials, FontId::proportional(9.5), if active { ACCENT } else { INK });
            if resp.on_hover_text(&name).clicked() {
                self.active_stencil = t;
                self.shapes_minimised = false;
            }
        }
        let rest = ui.available_rect_before_wrap();
        let g = ui.painter().layout_no_wrap("Shapes".into(), FontId::proportional(12.0), Color32::from_gray(90));
        let pos = pos2(rest.center().x - g.size().y * 0.5, rest.top() + 12.0 + g.size().x);
        ui.painter().add(egui::epaint::TextShape::new(pos, g, Color32::from_gray(90)).with_angle(-std::f32::consts::FRAC_PI_2));
    }

    fn master_grid(&mut self, ui: &mut Ui, defs: &[StencilDef], cmds: &mut Vec<Command>, list: bool, tile_w: f32) {
        if list {
            for d in defs {
                self.master_widget(ui, d, cmds, true, tile_w);
            }
        } else {
            let id = ui.next_auto_id();
            egui::Grid::new(id).spacing(vec2(4.0, 4.0)).show(ui, |ui| {
                for (i, d) in defs.iter().enumerate() {
                    self.master_widget(ui, d, cmds, false, tile_w);
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        }
    }

    // ------------------------------------------------------------------
    // Task panes
    // ------------------------------------------------------------------

    pub(super) fn pane_open(&self, p: Pane) -> bool {
        if p == Pane::MessageLog {
            self.show_message_log
        } else {
            self.show_task_pane && self.pane == p
        }
    }

    /// The docked pane on the right: a 28 px header (title with a menu to
    /// switch panes, pin, close) over the pane's content.
    pub(super) fn task_panes(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let is_stream_sel = !self.editor.selected_connector_ids().is_empty() && self.editor.selected_shape_ids().is_empty();
        let title = if self.pane == Pane::ShapeData && is_stream_sel { "Stream Data" } else { self.pane.title() };
        let (tresp, pin, close) = pane_header(ui, "pane", title, true, Icon::Unpin, "Unpin: the pane slides away to the edge");
        let id = ui.make_persistent_id("pane-switch");
        if tresp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        egui::popup_below_widget(ui, id, &tresp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(170.0);
            for p in Pane::ALL {
                let lbl = if p == Pane::ShapeData && is_stream_sel { "Stream Data" } else { p.title() };
                let r = ui.selectable_label(self.pane == p, lbl);
                remember(ui.ctx(), &format!("pane-{}", p.title()), r.rect);
                if r.clicked() {
                    self.pane = p;
                }
            }
        });
        if pin {
            self.pane_pinned = false;
        }
        if close {
            cmds.push(Command::ToggleTaskPane);
        }
        ui.add_space(4.0);
        egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 0)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            egui::ScrollArea::vertical().show(ui, |ui| match self.pane {
                Pane::Format => {
                    self.text_and_effects(ui);
                    ui.separator();
                    panels::properties(ui, &mut self.editor, cmds);
                }
                Pane::SizePosition => self.size_position(ui),
                Pane::ShapeData => self.shape_data(ui),
                Pane::Layers => self.layers(ui),
                Pane::Flowsheet => self.flowsheet_pane(ui, cmds),
                Pane::MessageLog => self.message_log_pane(ui, cmds, true),
                Pane::Data => self.data_pane(ui),
                Pane::ProjectViewer => self.project_viewer_pane(ui),
            });
        });
    }

    /// An unpinned pane: a narrow strip with its title; clicking it pins it again.
    pub(super) fn pane_strip(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let resp = ui.interact(rect, ui.make_persistent_id("pane-strip"), Sense::click()).on_hover_text("Pin the pane again");
        remember(ui.ctx(), "pane-strip", rect);
        if resp.hovered() {
            ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(229, 241, 251));
        }
        let g = ui.painter().layout_no_wrap(self.pane.title().to_string(), FontId::proportional(12.0), Color32::from_gray(60));
        let pos = pos2(rect.center().x - g.size().y * 0.5, rect.top() + 12.0 + g.size().x);
        ui.painter().add(egui::epaint::TextShape::new(pos, g, Color32::from_gray(60)).with_angle(-std::f32::consts::FRAC_PI_2));
        if resp.clicked() {
            self.pane_pinned = true;
        }
    }

    /// Font family, bold/italic/underline, alignment, text angle and
    /// background, shadow. Used by the Format pane and the ribbon.
    pub(super) fn text_and_effects(&mut self, ui: &mut Ui) {
        let ed = &mut self.editor;
        let Some(style) = ed.selection().first().and_then(|id| match ed.page().item(*id)? {
            ItemRef::Shape(s) => Some(s.style.clone()),
            ItemRef::Connector(c) => Some(c.style.clone()),
        }) else {
            caption(ui, "TEXT & EFFECTS");
            ui.label(RichText::new("Select a shape to format it.").color(Color32::from_gray(110)));
            return;
        };
        caption(ui, "TEXT");
        let fonts = font_names();
        let current = if style.font_family.is_empty() { "(Default)".to_string() } else { style.font_family.clone() };
        let mut chosen = None;
        egui::ComboBox::from_id_salt("pane-font").selected_text(&current).width(150.0).show_ui(ui, |ui| {
            for f in &fonts {
                if ui.selectable_label(*f == current, f).clicked() {
                    chosen = Some(f.clone());
                }
            }
        });
        if let Some(f) = chosen {
            let f = if f == "(Default)" { String::new() } else { f };
            ed.edit_selected_styles("font-family", move |s| s.font_family = f.clone());
        }
        ui.horizontal(|ui| {
            let mut b = style.bold;
            if ui.toggle_value(&mut b, RichText::new("B").strong()).on_hover_text("Bold").changed() {
                ed.edit_selected_styles("bold", move |s| s.bold = b);
            }
            let mut i = style.italic;
            if ui.toggle_value(&mut i, RichText::new("I").italics()).on_hover_text("Italic").changed() {
                ed.edit_selected_styles("italic", move |s| s.italic = i);
            }
            let mut u = style.underline;
            if ui.toggle_value(&mut u, RichText::new("U").underline()).on_hover_text("Underline").changed() {
                ed.edit_selected_styles("underline", move |s| s.underline = u);
            }
            ui.separator();
            for (a, l) in [(HAlign::Left, "Left"), (HAlign::Center, "Center"), (HAlign::Right, "Right")] {
                if ui.selectable_label(style.h_align == a, l).clicked() {
                    ed.edit_selected_styles("h-align", move |s| s.h_align = a);
                }
            }
        });
        ui.horizontal(|ui| {
            for (a, l) in [(VAlign::Top, "Top"), (VAlign::Middle, "Middle"), (VAlign::Bottom, "Bottom")] {
                if ui.selectable_label(style.v_align == a, l).clicked() {
                    ed.edit_selected_styles("v-align", move |s| s.v_align = a);
                }
            }
            ui.separator();
            ui.label("Angle");
            let mut a = style.text_angle;
            if ui.add(egui::DragValue::new(&mut a).speed(1.0).range(-180.0..=180.0).suffix("°")).changed() {
                ed.edit_selected_styles("text-angle", move |s| s.text_angle = a);
            }
        });
        ui.horizontal(|ui| {
            let mut on = style.text_bg.is_some();
            if ui.checkbox(&mut on, "Text background").changed() {
                let v = if on { Some(Color::WHITE) } else { None };
                ed.edit_selected_styles("text-bg", move |s| s.text_bg = v);
            }
            if let Some(bg) = style.text_bg {
                let mut c = to_c32(bg);
                if ui.color_edit_button_srgba(&mut c).changed() {
                    let v = from_c32(c);
                    ed.edit_selected_styles("text-bg", move |s| s.text_bg = Some(v));
                }
            }
        });
        caption(ui, "EFFECTS");
        let mut sh = style.shadow;
        let r = ui.checkbox(&mut sh, "Shadow");
        remember(ui.ctx(), "pane-shadow", r.rect);
        if r.changed() {
            ed.edit_selected_styles("shadow", move |s| s.shadow = sh);
        }
    }

    fn size_position(&mut self, ui: &mut Ui) {
        let ed = &mut self.editor;
        let setup = ed.page().setup.clone();
        let unit = setup.units.label();
        let Some(s) = (match ed.selection() {
            [id] => ed.page().shape(*id).cloned(),
            _ => None,
        }) else {
            caption(ui, "SIZE & POSITION");
            ui.label(RichText::new("Select one shape.").color(Color32::from_gray(110)));
            return;
        };
        caption(ui, "SIZE & POSITION");
        let (pin_name, px, py) = PINS[self.pin.min(PINS.len() - 1)];
        let pin_world = s.local_to_world(Point::new(px * s.size.x, py * s.size.y));
        let mut x = setup.to_real(pin_world.x);
        let mut y = setup.to_real(pin_world.y);
        let mut w = setup.to_real(s.size.x);
        let mut h = setup.to_real(s.size.y);
        let mut a = s.rotation;
        let mut changed = false;
        egui::Grid::new("size-pos").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
            ui.label("X");
            changed |= ui.add(egui::DragValue::new(&mut x).speed(0.5).suffix(format!(" {unit}"))).changed();
            ui.end_row();
            ui.label("Y");
            changed |= ui.add(egui::DragValue::new(&mut y).speed(0.5).suffix(format!(" {unit}"))).changed();
            ui.end_row();
            ui.label("Width");
            let r = ui.add(egui::DragValue::new(&mut w).speed(0.5).range(0.1..=1.0e6).suffix(format!(" {unit}")));
            remember(ui.ctx(), "pane-width", r.rect);
            changed |= r.changed();
            ui.end_row();
            ui.label("Height");
            changed |= ui.add(egui::DragValue::new(&mut h).speed(0.5).range(0.1..=1.0e6).suffix(format!(" {unit}"))).changed();
            ui.end_row();
            ui.label("Angle");
            changed |= ui.add(egui::DragValue::new(&mut a).speed(1.0).range(-360.0..=360.0).suffix("°")).changed();
            ui.end_row();
            ui.label("Pin position");
            egui::ComboBox::from_id_salt("pin-pos").selected_text(pin_name).show_ui(ui, |ui| {
                for (i, (n, _, _)) in PINS.iter().enumerate() {
                    ui.selectable_value(&mut self.pin, i, *n);
                }
            });
            ui.end_row();
        });
        if changed {
            let size = Vec2::new(setup.from_real(w).max(MIN_SHAPE_SIZE), setup.from_real(h).max(MIN_SHAPE_SIZE));
            // Keep the pin where the user typed it.
            let pin = Point::new(setup.from_real(x), setup.from_real(y));
            let local = Point::new(px * size.x, py * size.y).rotate(a.to_radians());
            ed.set_geometry("size-pos", s.id, pin - local, size, a);
        }
        ui.label(RichText::new(format!("Measured from the page's top-left corner at scale {}.", setup.scale_label())).small().color(Color32::from_gray(120)));
    }

    fn shape_data(&mut self, ui: &mut Ui) {
        // A selected stream shows its own section instead of the property list.
        if self.stream_if_selected(ui) {
            return;
        }
        caption(ui, "SHAPE DATA");
        let ed = &mut self.editor;
        let Some(s) = (match ed.selection() {
            [id] => ed.page().shape(*id).cloned(),
            _ => None,
        }) else {
            ui.label(RichText::new("Select one shape to see its data (Tag, Description, Size, Material, Service ...).").color(Color32::from_gray(110)));
            return;
        };
        if s.kind == ShapeKind::StreamTable {
            let mut cfg = s.table_config.clone().unwrap_or_default();
            let mut changed = false;
            ui.horizontal(|ui| {
                if ui.checkbox(&mut cfg.transposed, "Transpose").changed() {
                    changed = true;
                }
                if ui.checkbox(&mut cfg.show_border, "Border").changed() {
                    changed = true;
                }
            });
            ui.label(RichText::new("Streams (empty = all):").small());
            ui.horizontal_wrapped(|ui| {
                for name in ed.doc.stream_names() {
                    let mut on = cfg.streams.iter().any(|x| x == name);
                    if ui.checkbox(&mut on, name).changed() {
                        if on {
                            cfg.streams.push(name.into());
                        } else {
                            cfg.streams.retain(|x| x != name);
                        }
                        changed = true;
                    }
                }
            });
            ui.label(RichText::new("Properties (empty = all):").small());
            ui.horizontal_wrapped(|ui| {
                for f in ["Temperature", "Pressure", "Mass flow", "Molar flow", "Vapour fraction"] {
                    let mut on = cfg.fields.iter().any(|x| x == f);
                    if ui.checkbox(&mut on, f).changed() {
                        if on {
                            cfg.fields.push(f.into());
                        } else {
                            cfg.fields.retain(|x| x != f);
                        }
                        changed = true;
                    }
                }
            });
            if changed {
                ed.checkpoint();
                if let Some(sm) = ed.page_mut_live().shape_mut(s.id) {
                    sm.table_config = Some(cfg.clone());
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let open_btn = ui.button("Open table window").on_hover_text("Scrollable table: first column stays fixed, streams scroll sideways");
                remember(ui.ctx(), "stream-table-open", open_btn.rect);
                if open_btn.clicked() {
                    self.stream_table_win = Some(s.id);
                }
                if ui.button("Copy for Excel").on_hover_text("Copy as tab-separated text; paste into a spreadsheet").clicked() {
                    ui.ctx().copy_text(flowdraft::flowsheet::stream_table_configured(&ed.doc, Some(&cfg)).to_tsv());
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Export CSV…").clicked() {
                    if let Some(path) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name("stream-table.csv").save_file() {
                        let csv = flowdraft::flowsheet::stream_table_configured(&ed.doc, Some(&cfg)).to_csv();
                        let _ = std::fs::write(path, csv);
                    }
                }
                if ui.button("Export XLSX…").clicked() {
                    if let Some(path) = rfd::FileDialog::new().add_filter("Excel Workbook", &["xlsx"]).set_file_name("stream-table.xlsx").save_file() {
                        let xlsx = flowdraft::flowsheet::stream_table_configured(&ed.doc, Some(&cfg)).to_xlsx();
                        let _ = std::fs::write(path, xlsx);
                    }
                }
            });
            ui.separator();
        }
        if s.kind == ShapeKind::KpiBox {
            let mut kpi = s.kpi.clone().unwrap_or_default();
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("Label:");
                if ui.text_edit_singleline(&mut kpi.label).changed() {
                    changed = true;
                }
            });
            ui.horizontal(|ui| {
                ui.label("Field:");
                egui::ComboBox::from_id_salt(("kpi-field", s.id.0)).selected_text(&kpi.field).show_ui(ui, |ui| {
                    for f in ["T", "P", "m", "n", "VF", "duty"] {
                        if ui.selectable_value(&mut kpi.field, f.into(), f).changed() {
                            changed = true;
                        }
                    }
                });
            });
            if changed {
                ed.checkpoint();
                if let Some(sm) = ed.page_mut_live().shape_mut(s.id) {
                    sm.kpi = Some(kpi);
                }
            }
            ui.separator();
        }
        // RiSol: the block's simulation settings come first; the drawing (P&ID) fields fold away under them.
        if self.canvas.risol_mode && s.unit_op.is_some() {
            ui.horizontal(|ui| {
                ui.label("Tag");
                let mut v = s.data_value("Tag").unwrap_or_default().to_string();
                let r = ui.add(egui::TextEdit::singleline(&mut v).desired_width(140.0));
                remember(ui.ctx(), "data-Tag", r.rect);
                if r.changed() {
                    self.editor.set_shape_data(s.id, "Tag", &v);
                }
            });
            self.unit_op_section(ui, &s);
            ui.add_space(6.0);
            egui::CollapsingHeader::new(RichText::new("Drawing data (description, size, material …)").color(Color32::from_gray(90)))
                .id_salt(("pid-data", s.id.0))
                .default_open(false)
                .show(ui, |ui| self.shape_data_fields(ui, &s));
            return;
        }
        self.shape_data_fields(ui, &s);
        self.unit_op_section(ui, &s);
    }

    /// The free-form property list of a shape (Tag, Description, Size ...) and the box to add one.
    fn shape_data_fields(&mut self, ui: &mut Ui, s: &flowdraft::model::Shape) {
        let ed = &mut self.editor;
        let mut remove = None;
        egui::Grid::new("shape-data").num_columns(3).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
            for d in &s.data {
                ui.label(&d.label);
                let mut v = d.value.clone();
                let r = ui.add(egui::TextEdit::singleline(&mut v).desired_width(140.0));
                remember(ui.ctx(), &format!("data-{}", d.label), r.rect);
                if r.changed() {
                    ed.set_shape_data(s.id, &d.label, &v);
                }
                if ui.small_button("x").on_hover_text("Remove this property").clicked() {
                    remove = Some(d.label.clone());
                }
                ui.end_row();
            }
        });
        if let Some(l) = remove {
            ed.remove_shape_data_field(s.id, &l);
        }
        if s.data.is_empty() {
            ui.label(RichText::new("No properties yet.").small().color(Color32::from_gray(110)));
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_field).hint_text("New property").desired_width(130.0));
            if ui.button("Add").clicked() {
                let label = std::mem::take(&mut self.new_field);
                self.editor.add_shape_data_field(s.id, &label);
            }
        });
    }

    fn layers(&mut self, ui: &mut Ui) {
        caption(ui, "LAYERS");
        let ed = &mut self.editor;
        let layers = ed.page().layers.clone();
        let has_sel = !ed.selection().is_empty();
        let mut remove = None;
        egui::Grid::new("layers").num_columns(6).spacing(vec2(6.0, 6.0)).show(ui, |ui| {
            ui.label(RichText::new("Name").small());
            ui.label(RichText::new("Show").small());
            ui.label(RichText::new("Print").small());
            ui.label(RichText::new("Lock").small());
            ui.label(RichText::new("Colour").small());
            ui.label("");
            ui.end_row();
            for (i, l) in layers.iter().enumerate() {
                let mut name = l.name.clone();
                if ui.add(egui::TextEdit::singleline(&mut name).desired_width(90.0)).changed() {
                    ed.update_layer(i, |x| x.name = name.clone());
                }
                let mut v = l.visible;
                let r = ui.checkbox(&mut v, "");
                remember(ui.ctx(), &format!("layer-visible-{i}"), r.rect);
                if r.changed() {
                    ed.update_layer(i, |x| x.visible = v);
                }
                let mut p = l.print;
                if ui.checkbox(&mut p, "").changed() {
                    ed.update_layer(i, |x| x.print = p);
                }
                let mut k = l.locked;
                let r = ui.checkbox(&mut k, "");
                remember(ui.ctx(), &format!("layer-lock-{i}"), r.rect);
                if r.changed() {
                    ed.update_layer(i, |x| x.locked = k);
                }
                ui.horizontal(|ui| {
                    let mut on = l.color.is_some();
                    if ui.checkbox(&mut on, "").changed() {
                        let c = if on { Some(Color::rgb(200, 0, 0)) } else { None };
                        ed.update_layer(i, |x| x.color = c);
                    }
                    if let Some(c) = l.color {
                        let mut c32 = to_c32(c);
                        if ui.color_edit_button_srgba(&mut c32).changed() {
                            let v = from_c32(c32);
                            ed.update_layer(i, |x| x.color = Some(v));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    let r = ui.add_enabled(has_sel, egui::Button::new("Assign").small()).on_hover_text("Move the selection to this layer");
                    remember(ui.ctx(), &format!("layer-assign-{i}"), r.rect);
                    if r.clicked() {
                        ed.assign_selection_to_layer(i);
                    }
                    if layers.len() > 1 && ui.small_button("x").on_hover_text("Delete layer (its shapes move to the first layer)").clicked() {
                        remove = Some(i);
                    }
                });
                ui.end_row();
            }
        });
        if let Some(i) = remove {
            ed.remove_layer(i);
        }
        let r = ui.button("New layer");
        remember(ui.ctx(), "layer-new", r.rect);
        if r.clicked() {
            let n = ed.page().layers.len() + 1;
            ed.add_layer(&format!("Layer {n}"));
        }
        ui.label(RichText::new("Hidden layers are not drawn; locked layers can't be selected; non-printing layers are left out of print and PDF.").small().color(Color32::from_gray(120)));
    }

    // ------------------------------------------------------------------
    // Floating windows
    // ------------------------------------------------------------------

    pub(super) fn find_window(&mut self, ctx: &egui::Context) {
        let Some(mut st) = self.find.take() else { return };
        let mut open = true;
        let mut select: Option<(usize, ItemId)> = None;
        egui::Window::new("Find and Replace").default_pos(ctx.screen_rect().center() - vec2(170.0, 120.0)).open(&mut open).collapsible(false).resizable(false).default_width(320.0).show(ctx, |ui| {
            egui::Grid::new("find-grid").num_columns(2).show(ui, |ui| {
                ui.label("Find what");
                let r = ui.add(egui::TextEdit::singleline(&mut st.needle).desired_width(200.0));
                remember(ctx, "find-text", r.rect);
                ui.end_row();
                ui.label("Replace with");
                let r = ui.add(egui::TextEdit::singleline(&mut st.replace).desired_width(200.0));
                remember(ctx, "replace-text", r.rect);
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut st.match_case, "Match case");
                ui.checkbox(&mut st.all_pages, "All pages");
            });
            ui.horizontal(|ui| {
                let r = ui.button("Find next");
                remember(ctx, "find-next", r.rect);
                if r.clicked() {
                    let hits = self.editor.find_text(&st.needle, st.match_case, st.all_pages);
                    if hits.is_empty() {
                        st.message = "Not found.".into();
                    } else {
                        let hit = hits[st.cursor % hits.len()];
                        st.message = format!("Match {} of {}", st.cursor % hits.len() + 1, hits.len());
                        st.cursor += 1;
                        select = Some(hit);
                    }
                }
                let r = ui.button("Replace all");
                remember(ctx, "replace-all", r.rect);
                if r.clicked() {
                    let n = self.editor.replace_text(&st.needle, &st.replace, st.match_case, st.all_pages);
                    st.message = format!("Replaced {n} occurrence(s).");
                }
            });
            if !st.message.is_empty() {
                ui.label(RichText::new(&st.message).color(Color32::from_gray(90)));
            }
        });
        if let Some((page, id)) = select {
            self.editor.set_page(page);
            self.editor.set_selection(vec![id]);
        }
        if open {
            self.find = Some(st);
        }
    }

    /// The Print page of the backstage. Returns true once printing is done.
    pub(super) fn print_page(&mut self, ui: &mut Ui) -> bool {
        let mut st = self.print.take().unwrap_or_default();
        let mut open = true;
        let mut go: Option<bool> = None; // Some(true) print, Some(false) save PDF
        {
            ui.horizontal(|ui| {
                ui.radio_value(&mut st.all_pages, false, "Current page");
                ui.radio_value(&mut st.all_pages, true, "All pages");
            });
            ui.horizontal(|ui| {
                ui.label("Paper");
                egui::ComboBox::from_id_salt("print-paper").selected_text(&st.paper).show_ui(ui, |ui| {
                    for p in ["Same as page", "A4", "A3", "Letter", "Tabloid"] {
                        ui.selectable_value(&mut st.paper, p.to_string(), p);
                    }
                });
                ui.radio_value(&mut st.orientation, Orientation::Portrait, "Portrait");
                ui.radio_value(&mut st.orientation, Orientation::Landscape, "Landscape");
            });
            let sheet = self.editor.page().setup.clone();
            if let Some(t) = print_tile(&st) {
                let cols = (sheet.width_mm / t.0 - 0.01).ceil().max(1.0);
                let rows = (sheet.height_mm / t.1 - 0.01).ceil().max(1.0);
                if cols * rows > 1.0 {
                    ui.label(format!("The page is tiled across {} sheets of paper ({} x {}).", cols * rows, cols, rows));
                }
            }
            let pdf_note = if self.risol {
                "RiSol makes a PDF and opens it in your PDF viewer, where you pick the printer."
            } else {
                "FlowDraft makes a PDF and opens it in your PDF viewer, where you pick the printer."
            };
            ui.label(RichText::new(pdf_note).small().color(Color32::from_gray(110)));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(RichText::new("  Print  ").color(Color32::WHITE)).fill(ACCENT).min_size(vec2(90.0, 30.0)));
                remember(ui.ctx(), "backstage-print-go", r.rect);
                if r.clicked() {
                    go = Some(true);
                }
                if ui.add(egui::Button::new("Save as PDF…").min_size(vec2(0.0, 30.0))).clicked() {
                    go = Some(false);
                }
            });
        }
        if let Some(print) = go {
            let pages: Vec<usize> = if st.all_pages {
                (0..self.editor.doc.pages.len()).filter(|i| !self.editor.doc.pages[*i].is_background).collect()
            } else {
                vec![self.editor.page_index()]
            };
            let tile = print_tile(&st);
            let path = if print {
                Some(std::env::temp_dir().join(format!("flowdraft-print-{}.pdf", std::process::id())))
            } else {
                rfd::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(format!("{}.pdf", self.doc_title())).save_file()
            };
            if let Some(path) = path {
                match flowdraft::export::export_pdf(&self.editor.doc, &self.stencils.lib, &pages, tile, &path) {
                    Ok(()) => {
                        self.status = format!("PDF written to {}", path.display());
                        if print {
                            open_with_system(&path);
                        }
                        open = false;
                    }
                    Err(e) => self.message = Some(("Print failed".into(), e)),
                }
            }
        }
        self.print = Some(st);
        !open
    }

    /// R25: a scrollable Stream Table window. The property column stays fixed and the stream
    /// columns scroll sideways, so a table with 50 streams stays readable.
    pub(super) fn stream_table_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.stream_table_win else {
            return;
        };
        let Some(shape) = self.editor.page().shape(id).cloned() else {
            self.stream_table_win = None;
            return;
        };
        let table = flowdraft::flowsheet::stream_table_configured(&self.editor.doc, shape.table_config.as_ref());
        let mut open = true;
        let title = if shape.text.trim().is_empty() { "Stream Table".to_string() } else { format!("Stream Table — {}", shape.text.trim()) };
        egui::Window::new(title)
            .id(egui::Id::new("stream-table-window"))
            .open(&mut open)
            .default_pos(ctx.screen_rect().center() - vec2(420.0, 220.0))
            .default_size([840.0, 420.0])
            .resizable(true)
            .show(ctx, |ui| {
                remember(ctx, "stream-table-window", ui.max_rect());
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("stream-table-window-cols"), table.columns.len()));
                ui.horizontal(|ui| {
                    if ui.button("Copy for Excel").on_hover_text("Copy as tab-separated text; paste into a spreadsheet").clicked() {
                        ctx.copy_text(table.to_tsv());
                    }
                    if ui.button("Export CSV…").clicked() {
                        if let Some(path) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name("stream-table.csv").save_file() {
                            let _ = std::fs::write(path, table.to_csv());
                        }
                    }
                    if ui.button("Export XLSX…").clicked() {
                        if let Some(path) = rfd::FileDialog::new().add_filter("Excel Workbook", &["xlsx"]).set_file_name("stream-table.xlsx").save_file() {
                            let _ = std::fs::write(path, table.to_xlsx());
                        }
                    }
                    ui.label(RichText::new(format!("{} streams × {} properties", table.columns.len(), table.rows.len())).small().color(Color32::from_gray(110)));
                });
                ui.separator();
                const ROW_H: f32 = 18.0;
                const FIRST_W: f32 = 150.0;
                const COL_W: f32 = 96.0;
                let cell = |ui: &mut Ui, w: f32, text: &str, strong: bool, right: bool| {
                    let layout = if right { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
                    ui.allocate_ui_with_layout(vec2(w, ROW_H), layout, |ui| {
                        ui.set_width(w);
                        ui.set_height(ROW_H);
                        let rt = if strong { RichText::new(text).strong() } else { RichText::new(text) };
                        ui.add(egui::Label::new(rt).truncate()).on_hover_text(text);
                    });
                };
                egui::ScrollArea::vertical().id_salt("stream-table-v").auto_shrink([false, false]).show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        // Fixed first column.
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                            cell(ui, FIRST_W, "Property", true, false);
                            for (title, _) in &table.rows {
                                cell(ui, FIRST_W, title, false, false);
                            }
                        });
                        ui.separator();
                        egui::ScrollArea::horizontal().id_salt("stream-table-h").auto_shrink([false, true]).show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                                ui.horizontal(|ui| {
                                    for c in &table.columns {
                                        cell(ui, COL_W, c, true, true);
                                    }
                                });
                                for (_, cells) in &table.rows {
                                    ui.horizontal(|ui| {
                                        for v in cells {
                                            cell(ui, COL_W, v, false, true);
                                        }
                                    });
                                }
                            });
                        });
                    });
                });
            });
        if !open {
            self.stream_table_win = None;
        }
    }

    pub(super) fn pan_zoom_window(&mut self, ctx: &egui::Context) {
        if !self.show_pan_zoom {
            return;
        }
        let mut open = true;
        egui::Window::new("Pan & Zoom").default_pos(ctx.screen_rect().right_bottom() - vec2(560.0, 300.0)).open(&mut open).default_size([260.0, 190.0]).resizable(true).show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(160.0), 150.0), Sense::click_and_drag());
            remember(ctx, "panzoom", rect);
            let page = self.editor.page();
            let extent = page.setup.extent(page.content_bounds());
            let world = page.content_bounds().map(|b| b.union(&extent)).unwrap_or(extent).expand(30.0);
            let k = (rect.width() / world.width()).min(rect.height() / world.height());
            let origin = rect.center() - vec2(world.center().x, world.center().y) * k;
            let to = |p: Point| origin + vec2(p.x, p.y) * k;
            let from = |q: Pos2| {
                let v = (q - origin) / k;
                Point::new(v.x, v.y)
            };
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 0.0, CANVAS_BG);
            p.rect_filled(Rect::from_min_max(to(extent.min), to(extent.max)), 0.0, Color32::WHITE);
            for s in &page.shapes {
                let b = s.bounds();
                p.rect_filled(Rect::from_min_max(to(b.min), to(b.max)), 0.0, Color32::from_gray(150));
            }
            let v = self.canvas.view.visible_world();
            let vr = Rect::from_min_max(to(v.min), to(v.max));
            p.rect_stroke(vr, 0.0, stroke(2.0, Color32::from_rgb(220, 40, 40)), StrokeKind::Middle);
            if let Some(pos) = resp.interact_pointer_pos() {
                if resp.dragged() || resp.clicked() {
                    // Centre the view on the clicked/dragged point.
                    let target = from(pos);
                    let view = &mut self.canvas.view;
                    let c = view.rect.center();
                    view.pan = c - view.rect.min - vec2(target.x, target.y) * view.zoom;
                }
            }
            ui.horizontal(|ui| {
                let mut z = self.canvas.view.zoom * 100.0;
                if ui.add(egui::Slider::new(&mut z, 10.0..=800.0).logarithmic(true).suffix("%").fixed_decimals(0)).changed() {
                    self.canvas.view.set_zoom_centered(z / 100.0);
                }
            });
        });
        self.show_pan_zoom = open;
    }

    /// AutoConnect from the canvas: uses the master selected in the Shapes window.
    pub(super) fn autoconnect(&mut self, id: ItemId, dir: usize) {
        let template = self.canvas.quick_master.clone();
        if let Some(new) = self.editor.autoconnect(id, AUTOCONNECT_DIRS[dir % 4], template.as_ref()) {
            self.status = format!("Added and connected shape {}.", new.0);
        }
        self.canvas.tool = Tool::Select;
    }

    /// SimData data-preparation pane (D1): lists each method with its checker status,
    /// what is missing, opens the template folder, and validates + confirms CSV imports.
    pub(super) fn data_pane(&mut self, ui: &mut Ui) {
        let Some(root) = flowdraft::data_prep::find_simdata_root() else {
            ui.label(RichText::new("SimData folder not found.").color(Color32::from_rgb(180, 35, 24)));
            ui.label(RichText::new("Set SIMDATA_ROOT or place SimData at C:\\Claude\\05_Code\\SimData.").small().color(CAPTION));
            return;
        };
        if self.data_prep.report.is_none() && self.data_prep.error.is_none() {
            match flowdraft::data_prep::run_check(&root) {
                Ok(r) => self.data_prep.report = Some(r),
                Err(e) => self.data_prep.error = Some(e),
            }
        }
        ui.horizontal(|ui| {
            let ref_btn = ui.button("Refresh check");
            remember(ui.ctx(), "data-refresh", ref_btn.rect);
            if ref_btn.clicked() {
                self.data_prep.error = None;
                self.data_prep.import_errors.clear();
                match flowdraft::data_prep::run_check(&root) {
                    Ok(r) => self.data_prep.report = Some(r),
                    Err(e) => self.data_prep.error = Some(e),
                }
            }
            let tpl_btn = ui.button("Open templates");
            remember(ui.ctx(), "data-open-templates", tpl_btn.rect);
            if tpl_btn.clicked() {
                open_with_system(&root.join("templates"));
            }
        });
        if let Some(err) = &self.data_prep.error {
            ui.label(RichText::new(err).color(Color32::from_rgb(180, 35, 24)));
            return;
        }
        if !self.data_prep.import_errors.is_empty() {
            egui::Frame::new()
                .fill(Color32::from_rgb(251, 234, 234))
                .stroke(egui::Stroke::new(1.0, Color32::from_rgb(180, 35, 24)))
                .inner_margin(6.0)
                .show(ui, |ui| {
                    ui.label(RichText::new("CSV validation failed (SimData was not modified):").strong().color(Color32::from_rgb(180, 35, 24)));
                    for e in &self.data_prep.import_errors {
                        ui.label(RichText::new(format!("• {e}")).small());
                    }
                });
            ui.add_space(4.0);
        }
        if let Some((mid, mname, src, res)) = self.data_prep.pending_import.clone() {
            let mut action = 0;
            egui::Frame::new()
                .fill(Color32::from_rgb(231, 244, 236))
                .stroke(egui::Stroke::new(1.0, Color32::from_rgb(31, 111, 67)))
                .inner_margin(6.0)
                .show(ui, |ui| {
                    ui.label(RichText::new(format!("Validated {} row(s) for {mname}.", res.rows)).strong());
                    ui.label(RichText::new(format!("Write into {}?", res.target)).small());
                    ui.horizontal(|ui| {
                        if ui.button("Confirm & Import").clicked() {
                            action = 1;
                        }
                        if ui.button("Cancel").clicked() {
                            action = 2;
                        }
                    });
                });
            if action == 1 {
                match flowdraft::data_prep::import_csv(&root, &mid, &src) {
                    Ok(ir) if ir.ok => {
                        self.data_prep.pending_import = None;
                        self.data_prep.import_errors.clear();
                        self.status = format!("Imported {} row(s) into {mid}; re-running check.", ir.rows);
                        if let Ok(r) = flowdraft::data_prep::run_check(&root) {
                            self.data_prep.report = Some(r);
                        }
                    }
                    Ok(ir) => {
                        self.data_prep.import_errors = ir.errors;
                        self.data_prep.pending_import = None;
                    }
                    Err(e) => {
                        self.data_prep.import_errors = vec![e];
                        self.data_prep.pending_import = None;
                    }
                }
            } else if action == 2 {
                self.data_prep.pending_import = None;
            }
            ui.add_space(4.0);
        }
        let Some(report) = self.data_prep.report.clone() else { return };
        // R31: these are optional data sets for special packages; a missing one is not a broken installation
        ui.label(
            RichText::new("Optional data sets for special property methods (amine, sour water, binary parameters ...). A normal simulation does not need them; import a CSV only when a method asks for it.")
                .small()
                .color(CAPTION),
        );
        ui.label(
            RichText::new(format!(
                "{} loaded · {} not loaded · {} to be checked",
                report.counts.ready, report.counts.missing_rows, report.counts.unverified
            ))
            .small()
            .color(CAPTION),
        );
        ui.separator();
        for m in &report.methods {
            let (badge_col, badge_text) = match m.status.as_str() {
                "ready" => (Color32::from_rgb(31, 111, 67), "Loaded"),
                "unverified" => (Color32::from_rgb(181, 71, 8), "To check"),
                _ => (Color32::from_gray(120), "Not loaded"),
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(badge_text).small().strong().color(badge_col));
                ui.label(RichText::new(&m.name).strong());
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} rows", m.rows)).small().color(CAPTION));
                if ui.small_button("Import CSV…").clicked() {
                    if let Some(csv_path) = rfd::FileDialog::new().add_filter("CSV", &["csv"]).pick_file() {
                        match flowdraft::data_prep::validate_csv(&root, &m.id, &csv_path) {
                            Ok(vr) if vr.ok => {
                                self.data_prep.import_errors.clear();
                                self.data_prep.pending_import = Some((m.id.clone(), m.name.clone(), csv_path, vr));
                            }
                            Ok(vr) => {
                                self.data_prep.pending_import = None;
                                self.data_prep.import_errors = vr.errors;
                            }
                            Err(e) => {
                                self.data_prep.pending_import = None;
                                self.data_prep.import_errors = vec![e];
                            }
                        }
                    }
                }
            });
            if !m.missing.is_empty() {
                ui.label(RichText::new(&m.missing).small().color(CAPTION));
            }
            ui.add_space(4.0);
        }
    }
}

fn print_tile(st: &PrintState) -> Option<(f32, f32)> {
    if st.paper == "Same as page" {
        return None;
    }
    let s = PageSetup::paper(&st.paper, st.orientation);
    Some((s.width_mm, s.height_mm))
}

/// Open a file with the system's default program (PDF viewer for printing).
pub fn open_with_system(path: &std::path::Path) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd").args(["/C", "start", ""]).arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}
