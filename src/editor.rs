//! The editor: a document plus everything needed to edit it (current page,
//! selection, clipboard, undo history). All changes to the document go
//! through here so each one is undoable. GUI-independent.

use crate::geometry::{distance_to_polyline, snap_point, Point, Rect, Vec2};
use crate::history::History;
use crate::flowsheet::{self, ApplyReport, ResultsFile};
use crate::model::*;
use crate::process::{kind_accepts, Component, PortDirection, PortKind, RuleError, Stream, StreamRole};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What a click on the page hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Shape(ItemId),
    Connector(ItemId),
}

impl Hit {
    pub fn id(&self) -> ItemId {
        match self {
            Hit::Shape(id) | Hit::Connector(id) => *id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
}

impl Align {
    pub const ALL: [Align; 6] = [Align::Left, Align::Center, Align::Right, Align::Top, Align::Middle, Align::Bottom];
    pub fn label(&self) -> &'static str {
        match self {
            Align::Left => "Align left",
            Align::Center => "Align center",
            Align::Right => "Align right",
            Align::Top => "Align top",
            Align::Middle => "Align middle",
            Align::Bottom => "Align bottom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// Copied items. Ends glued to shapes that were not copied are made free.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Clipboard {
    pub shapes: Vec<Shape>,
    pub connectors: Vec<Connector>,
}

/// Prefix used when a clipboard is written to the system clipboard as text.
pub const CLIPBOARD_MARKER: &str = "FLOWDRAFT-CLIPBOARD:";

impl Clipboard {
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.connectors.is_empty()
    }
    pub fn to_text(&self) -> String {
        format!("{CLIPBOARD_MARKER}{}", serde_json::to_string(self).unwrap_or_default())
    }
    pub fn from_text(text: &str) -> Option<Clipboard> {
        let json = text.trim().strip_prefix(CLIPBOARD_MARKER)?;
        serde_json::from_str(json).ok()
    }
}

/// Distance pasted copies are offset from the originals.
pub const PASTE_OFFSET: f32 = 20.0;

pub struct Editor {
    pub doc: Document,
    page: usize,
    selection: Vec<ItemId>,
    pub history: History<Document>,
    clipboard: Option<Clipboard>,
    /// True when there are changes not yet saved.
    pub dirty: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new(Document::new())
    }
}

impl Editor {
    pub fn new(mut doc: Document) -> Self {
        doc.repair_ids();
        Self { doc, page: 0, selection: Vec::new(), history: History::new(200), clipboard: None, dirty: false }
    }

    /// Replace the whole document (New / Open). Clears undo history.
    pub fn load(&mut self, mut doc: Document) {
        doc.repair_ids();
        self.doc = doc;
        self.page = 0;
        self.selection.clear();
        self.history.clear();
        self.dirty = false;
    }

    // ----- pages ---------------------------------------------------------

    pub fn page_index(&self) -> usize {
        self.page.min(self.doc.pages.len().saturating_sub(1))
    }

    pub fn page(&self) -> &Page {
        &self.doc.pages[self.page_index()]
    }

    /// Mutable access to the current page *without* an undo checkpoint.
    /// Callers doing live edits (dragging) must call [`checkpoint`] first.
    pub fn page_mut_live(&mut self) -> &mut Page {
        let i = self.page_index();
        self.dirty = true;
        &mut self.doc.pages[i]
    }

    pub fn set_page(&mut self, index: usize) {
        if index < self.doc.pages.len() && index != self.page {
            self.page = index;
            self.selection.clear();
        }
    }

    pub fn add_page(&mut self) -> usize {
        self.checkpoint();
        let name = self.doc.unique_page_name("Page");
        self.doc.pages.push(Page::new(name));
        self.page = self.doc.pages.len() - 1;
        self.selection.clear();
        self.page
    }

    /// Copy of the page with fresh ids, inserted after it.
    pub fn duplicate_page(&mut self, index: usize) {
        if index >= self.doc.pages.len() {
            return;
        }
        self.checkpoint();
        let mut page = self.doc.pages[index].clone();
        let mut map = HashMap::new();
        for s in &mut page.shapes {
            let id = self.doc.alloc_id();
            map.insert(s.id, id);
            s.id = id;
        }
        for c in &mut page.connectors {
            c.id = self.doc.alloc_id();
            for ep in [&mut c.start, &mut c.end] {
                if let Endpoint::Attached { shape, .. } = ep {
                    if let Some(n) = map.get(shape) {
                        *shape = *n;
                    }
                }
            }
        }
        page.name = format!("{} (copy)", page.name);
        self.doc.pages.insert(index + 1, page);
        self.page = index + 1;
        self.selection.clear();
    }

    /// Delete a page. The last remaining page cannot be deleted.
    pub fn remove_page(&mut self, index: usize) -> bool {
        if self.doc.pages.len() <= 1 || index >= self.doc.pages.len() {
            return false;
        }
        self.checkpoint();
        self.doc.pages.remove(index);
        if self.page >= self.doc.pages.len() || self.page > index {
            self.page = self.page.saturating_sub(1);
        }
        self.page = self.page.min(self.doc.pages.len() - 1);
        self.selection.clear();
        true
    }

    pub fn rename_page(&mut self, index: usize, name: &str) {
        let name = name.trim();
        if name.is_empty() || index >= self.doc.pages.len() || self.doc.pages[index].name == name {
            return;
        }
        self.checkpoint();
        self.doc.pages[index].name = name.to_string();
    }

    /// Replace the current page's setup (paper, orientation, scale, units,
    /// line jumps). Continuous dialog edits merge into one undo step.
    pub fn set_page_setup(&mut self, setup: PageSetup, tag: &str) {
        if self.page().setup == setup {
            return;
        }
        self.checkpoint_merged(tag);
        self.page_mut_live().setup = setup;
    }

    /// Page-level line jump style (arc, gap or none).
    pub fn set_line_jumps(&mut self, style: LineJumps) {
        if self.page().setup.line_jumps == style {
            return;
        }
        self.checkpoint();
        self.page_mut_live().setup.line_jumps = style;
    }

    /// Show `uid` as this page's background page (None clears it).
    pub fn set_page_background(&mut self, uid: Option<u64>) {
        let valid = uid.and_then(|u| self.doc.page_by_uid(u)).is_some_and(|p| p.is_background);
        let uid = if valid { uid } else { None };
        if self.page().background == uid {
            return;
        }
        self.checkpoint();
        self.page_mut_live().background = uid;
    }

    /// Add a guide line to the current page (dragged out of a ruler).
    pub fn add_guide(&mut self, guide: Guide) -> usize {
        self.checkpoint_merged("guide");
        let page = self.page_mut_live();
        page.guides.push(guide);
        page.guides.len() - 1
    }

    /// Move the guide at `index` (merges with the previous drag step).
    pub fn move_guide(&mut self, index: usize, pos: f32) {
        let page = self.page_mut_live();
        if let Some(g) = page.guides.get_mut(index) {
            g.pos = pos;
        }
    }

    /// Delete the guide at `index`.
    pub fn remove_guide(&mut self, index: usize) {
        let page = self.page_mut_live();
        if index < page.guides.len() {
            self.checkpoint();
            self.page_mut_live().guides.remove(index);
        }
    }

    /// Add a new page and mark it as a background page (title block, border).
    pub fn add_background_page(&mut self) -> usize {
        let index = self.add_page();
        self.doc.pages[index].is_background = true;
        self.doc.pages[index].name = self.doc.unique_page_name("Background");
        index
    }

    /// Move a page one step left (-1) or right (+1).
    pub fn move_page(&mut self, index: usize, step: isize) {
        let to = index as isize + step;
        if index >= self.doc.pages.len() || to < 0 || to as usize >= self.doc.pages.len() {
            return;
        }
        self.checkpoint();
        self.doc.pages.swap(index, to as usize);
        if self.page == index {
            self.page = to as usize;
        } else if self.page == to as usize {
            self.page = index;
        }
    }

    // ----- history -------------------------------------------------------

    /// Record the current state so the next change can be undone.
    pub fn checkpoint(&mut self) {
        self.history.checkpoint(&self.doc);
        self.dirty = true;
        if self.doc.results.is_some() {
            self.doc.results_stale = true;
        }
    }

    /// Checkpoint that merges with the previous one while `tag` repeats
    /// (continuous edits such as dragging a slider become one undo step).
    pub fn checkpoint_merged(&mut self, tag: &str) {
        self.history.checkpoint_merged(&self.doc, tag);
        self.dirty = true;
        if self.doc.results.is_some() {
            self.doc.results_stale = true;
        }
    }

    pub fn undo(&mut self) -> bool {
        let ok = self.history.undo(&mut self.doc);
        if ok {
            self.after_history_jump();
        }
        ok
    }

    pub fn redo(&mut self) -> bool {
        let ok = self.history.redo(&mut self.doc);
        if ok {
            self.after_history_jump();
        }
        ok
    }

    fn after_history_jump(&mut self) {
        self.dirty = true;
        self.page = self.page.min(self.doc.pages.len().saturating_sub(1));
        let page = &self.doc.pages[self.page];
        self.selection.retain(|id| page.contains_item(*id));
    }

    // ----- selection -----------------------------------------------------

    pub fn selection(&self) -> &[ItemId] {
        &self.selection
    }

    pub fn is_selected(&self, id: ItemId) -> bool {
        self.selection.contains(&id)
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    /// Select one item; with `additive` (Ctrl+click) toggle it instead.
    pub fn select(&mut self, id: ItemId, additive: bool) {
        if !self.page().contains_item(id) {
            return;
        }
        if additive {
            if let Some(i) = self.selection.iter().position(|s| *s == id) {
                self.selection.remove(i);
            } else {
                self.selection.push(id);
            }
        } else {
            self.selection = vec![id];
        }
    }

    pub fn set_selection(&mut self, ids: Vec<ItemId>) {
        let page = self.page();
        let mut ids: Vec<ItemId> = ids.into_iter().filter(|id| page.contains_item(*id)).collect();
        ids.dedup();
        self.selection = ids;
    }

    pub fn select_all(&mut self) {
        let page = self.page();
        self.selection = page.shapes.iter().map(|s| s.id).chain(page.connectors.iter().map(|c| c.id)).collect();
    }

    /// Box selection: everything fully inside `rect`.
    pub fn select_in_rect(&mut self, rect: Rect, additive: bool) {
        let page = self.page();
        let mut found: Vec<ItemId> = page
            .shapes
            .iter()
            .filter(|s| page.layer_editable(s.layer) && rect.contains_rect(&s.bounds()))
            .map(|s| s.id)
            .collect();
        for c in page.connectors.iter().filter(|c| page.layer_editable(c.layer)) {
            let path = page.connector_path(c);
            if !path.is_empty() && path.iter().all(|p| rect.contains(*p)) {
                found.push(c.id);
            }
        }
        if additive {
            for id in found {
                if !self.selection.contains(&id) {
                    self.selection.push(id);
                }
            }
        } else {
            self.selection = found;
        }
    }

    pub fn selected_shape_ids(&self) -> Vec<ItemId> {
        let page = self.page();
        self.selection.iter().copied().filter(|id| page.shape(*id).is_some()).collect()
    }

    pub fn selected_connector_ids(&self) -> Vec<ItemId> {
        let page = self.page();
        self.selection.iter().copied().filter(|id| page.connector(*id).is_some()).collect()
    }

    /// Bounding box of the selection.
    pub fn selection_bounds(&self) -> Option<Rect> {
        let page = self.page();
        self.selection
            .iter()
            .filter_map(|id| match page.item(*id)? {
                ItemRef::Shape(s) => Some(s.bounds()),
                ItemRef::Connector(c) => Rect::from_points(page.connector_path(c)),
            })
            .reduce(|a, b| a.union(&b))
    }

    // ----- hit testing ---------------------------------------------------

    /// Topmost item at `p`. `tolerance` is in page units (for thin lines).
    pub fn hit_test(&self, p: Point, tolerance: f32) -> Option<Hit> {
        let page = self.page();
        for c in page.connectors.iter().rev().filter(|c| page.layer_editable(c.layer)) {
            if distance_to_polyline(p, &page.connector_path(c)) <= tolerance {
                return Some(Hit::Connector(c.id));
            }
        }
        for s in page.shapes.iter().rev().filter(|s| page.layer_editable(s.layer)) {
            if s.contains(p) {
                return Some(Hit::Shape(s.id));
            }
        }
        None
    }

    /// Topmost shape at `p`, slightly enlarged by `margin`.
    pub fn shape_at(&self, p: Point, margin: f32) -> Option<ItemId> {
        let page = self.page();
        page.shapes
            .iter()
            .rev()
            .filter(|s| page.layer_editable(s.layer))
            .find(|s| s.contains(p) || (margin > 0.0 && s.bounds().expand(margin).contains(p) && {
                let l = s.world_to_local(p);
                l.x.abs() <= s.size.x * 0.5 + margin && l.y.abs() <= s.size.y * 0.5 + margin
            }))
            .map(|s| s.id)
    }

    /// Nearest connection point within `radius` of `p`, skipping `exclude`.
    pub fn nearest_connection_point(&self, p: Point, radius: f32, exclude: Option<ItemId>) -> Option<(ItemId, usize, Point)> {
        let mut best: Option<(ItemId, usize, Point, f32)> = None;
        let page = self.page();
        for s in &page.shapes {
            if Some(s.id) == exclude || !page.layer_editable(s.layer) {
                continue;
            }
            for (i, cp) in s.connection_points().into_iter().enumerate() {
                let d = cp.distance(p);
                if d <= radius && best.map_or(true, |b| d < b.3) {
                    best = Some((s.id, i, cp, d));
                }
            }
        }
        best.map(|(id, i, cp, _)| (id, i, cp))
    }

    // ----- creating and deleting ----------------------------------------

    /// Add a shape centred at `center` and select it.
    pub fn add_shape(&mut self, kind: ShapeKind, center: Point) -> ItemId {
        self.checkpoint();
        let id = self.doc.alloc_id();
        let shape = Shape::new(id, kind, center);
        self.page_mut_live().shapes.push(shape);
        self.selection = vec![id];
        id
    }

    /// Add a shape whose top-left corner is snapped to `grid` (0 = no snap).
    pub fn add_shape_snapped(&mut self, kind: ShapeKind, center: Point, grid: f32) -> ItemId {
        let size = kind.default_size();
        let top_left = center - size * 0.5;
        let snapped = if grid > 0.0 { snap_point(top_left, grid) } else { top_left };
        self.add_shape(kind, snapped + size * 0.5)
    }

    pub fn add_connector(&mut self, start: Endpoint, end: Endpoint, routing: Routing) -> ItemId {
        self.add_connector_with(start, end, routing, None)
    }

    /// Add a connector styled as a P&ID line type (`None` = default look).
    pub fn add_connector_with(
        &mut self,
        start: Endpoint,
        end: Endpoint,
        routing: Routing,
        preset: Option<ConnectorPreset>,
    ) -> ItemId {
        self.checkpoint();
        let id = self.doc.alloc_id();
        let mut c = Connector::new(id, start, end, routing);
        if let Some(p) = preset {
            p.apply(&mut c);
        }
        self.page_mut_live().connectors.push(c);
        self.selection = vec![id];
        id
    }

    /// Add a copy of `template` (e.g. a stencil symbol) centred near
    /// `center`, its top-left corner snapped to `grid` (0 = no snap).
    pub fn add_shape_template(&mut self, template: &Shape, center: Point, grid: f32) -> ItemId {
        let size = template.size;
        let top_left = center - size * 0.5;
        let snapped = if grid > 0.0 { snap_point(top_left, grid) } else { top_left };
        self.checkpoint();
        let id = self.doc.alloc_id();
        let mut s = template.clone();
        s.id = id;
        s.center = snapped + size * 0.5;
        s.group = None;
        if let Some(op) = s.unit_op.as_ref() {
            let cur = s.tag().to_string();
            if cur.is_empty() || self.doc.validate_object_name(&cur, None).is_err() {
                let tag = self.doc.next_block_tag(op.kind);
                s.text = tag;
            }
        }
        self.finish_new_block(&mut s);
        let is_block = s.unit_op.is_some();
        self.page_mut_live().shapes.push(s);
        if is_block {
            self.attach_energy_stream(id);
        }
        self.selection = vec![id];
        id
    }

    /// Show or hide the result data tables of the current page (R24-F request 6; saved with the page, one undo step).
    /// R24-E: make the current page hold everything drawn on it.
    pub fn enlarge_page_to_fit(&mut self) -> bool {
        let mut probe = self.page().clone();
        if !probe.enlarge_to_fit() {
            return false;
        }
        self.checkpoint();
        *self.page_mut_live() = probe;
        true
    }

    pub fn set_page_data_tables(&mut self, on: bool) {
        if self.page().show_data_tables != on {
            self.checkpoint();
            self.page_mut_live().show_data_tables = on;
        }
    }

    /// Show or hide one stream's or block's data table (right-click "Show data table").
    pub fn toggle_data_table(&mut self, id: ItemId) {
        self.checkpoint();
        let page = self.page_mut_live();
        if let Some(c) = page.connector_mut(id) {
            c.show_callout = !c.show_callout;
        } else if let Some(s) = page.shape_mut(id) {
            s.show_callout = !s.show_callout;
        }
    }

    /// What every newly placed block gets (R24): its Shape Data "Tag" mirrors the canvas tag, a flash drum is adiabatic
    /// (DOF 0 as dropped), and its parameter units are the document's unit set (kg/cm²(g), kW … under the default set).
    pub fn finish_new_block(&mut self, s: &mut Shape) {
        let Some(op) = s.unit_op.as_mut() else { return };
        op.apply_drop_defaults();
        let ctx = crate::unitset::UnitCtx::new(self.doc.unit_set, &self.doc.custom_units);
        for p in op.params.iter_mut() {
            crate::unitset::convert_param_to_set(p, &ctx);
        }
        let tag = s.text.clone();
        if !tag.is_empty() {
            s.set_data("Tag", &tag);
        }
    }

    /// Energy streams that come with a block (R24-F request 8): a pump, compressor, expander, heater, cooler, air cooler or
    /// fired heater gets an energy stream `Q-<tag>` on its energy port, placed clear of the block. A heat exchanger (two
    /// process sides) gets none. Returns the new stream's id.
    pub fn attach_energy_stream(&mut self, block: ItemId) -> Option<ItemId> {
        use crate::process::{PortDirection, PortKind, UnitOpKind};
        let page = self.page();
        let s = page.shape(block)?;
        let op = s.unit_op.as_ref()?;
        if !matches!(op.kind, UnitOpKind::Pump | UnitOpKind::Compressor | UnitOpKind::Expander | UnitOpKind::Heater | UnitOpKind::Cooler) {
            return None;
        }
        let infos = s.port_infos();
        let (pi, info) = infos.iter().enumerate().find(|(_, p)| p.kind == PortKind::Energy)?;
        // the port must be free
        if page.connectors.iter().any(|c| c.start.attached_shape() == Some(block) && matches!(c.start, Endpoint::Attached { point, .. } if point == pi)
            || c.end.attached_shape() == Some(block) && matches!(c.end, Endpoint::Attached { point, .. } if point == pi))
        {
            return None;
        }
        let port_pt = s.connection_point(pi)?;
        let center = s.center;
        // the port says which way the energy flows (pump power and heater duty in; cooler duty and expander power out)
        let into_block = info.direction != PortDirection::Outlet;
        // the free end sits 18 mm out from the port, away from the block centre (below for a port on the bottom)
        let d = port_pt - center;
        let away = if d.y.abs() >= d.x.abs() { Vec2::new(0.0, if d.y >= 0.0 { 18.0 } else { -18.0 }) } else { Vec2::new(if d.x >= 0.0 { 18.0 } else { -18.0 }, 0.0) };
        let free = port_pt + away;
        let tag = s.tag().replace('-', "");
        let name = self.doc.next_energy_stream_name(&format!("Q-{tag}"));
        let id = self.doc.alloc_id();
        let (start, end) = if into_block {
            (Endpoint::Free { at: free }, Endpoint::Attached { shape: block, point: pi })
        } else {
            (Endpoint::Attached { shape: block, point: pi }, Endpoint::Free { at: free })
        };
        let mut conn = Connector::new(id, start, end, crate::model::Routing::Orthogonal);
        conn.stream = Some(crate::process::Stream::new(crate::process::StreamRole::Energy, name));
        crate::process::StreamRole::Energy.apply_look(&mut conn);
        self.page_mut_live().connectors.push(conn);
        Some(id)
    }

    /// Change shape-only properties (e.g. text position) of the selection.
    pub fn edit_selected_shapes(&mut self, tag: &str, f: impl Fn(&mut Shape)) {
        let ids = self.selected_shape_ids();
        if ids.is_empty() {
            return;
        }
        self.checkpoint_merged(tag);
        let page = self.page_mut_live();
        for s in page.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            f(s);
        }
    }

    /// Restyle the selected connectors as a P&ID line type.
    pub fn apply_preset_to_selection(&mut self, preset: ConnectorPreset) {
        self.edit_selected_connectors("preset", move |c| preset.apply(c));
    }

    pub fn delete_selection(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        self.checkpoint();
        let ids = std::mem::take(&mut self.selection);
        self.page_mut_live().remove_items(&ids);
        true
    }

    // ----- moving, resizing, rotating -----------------------------------

    /// Move items by `delta` without a checkpoint (for live dragging).
    /// Free ends of selected connectors move too; glued ends follow shapes.
    pub fn translate_live(&mut self, ids: &[ItemId], delta: Vec2) {
        let page = self.page_mut_live();
        for s in page.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            s.center += delta;
        }
        for c in page.connectors.iter_mut().filter(|c| ids.contains(&c.id)) {
            for ep in [&mut c.start, &mut c.end] {
                if let Endpoint::Free { at } = ep {
                    *at += delta;
                }
            }
        }
        // R24-F: an energy stream with one free end (Q-P101 and the like) travels with its block.
        for c in page.connectors.iter_mut().filter(|c| !ids.contains(&c.id) && c.stream.as_ref().is_some_and(|st| st.role == StreamRole::Energy)) {
            let glued_to_moved = [&c.start, &c.end].iter().any(|ep| ep.attached_shape().is_some_and(|s| ids.contains(&s)));
            if glued_to_moved {
                for ep in [&mut c.start, &mut c.end] {
                    if let Endpoint::Free { at } = ep {
                        *at += delta;
                    }
                }
            }
        }
    }

    /// Move the selection by `delta` as one undoable step (merged while
    /// `tag` repeats, e.g. arrow-key nudges).
    pub fn nudge_selection(&mut self, delta: Vec2) {
        if self.selection.is_empty() {
            return;
        }
        self.checkpoint_merged("nudge");
        let ids = self.selection.clone();
        self.translate_live(&ids, delta);
    }

    /// Set a shape's geometry without a checkpoint (live resize / rotate).
    pub fn set_geometry_live(&mut self, id: ItemId, center: Point, size: Vec2, rotation: f32) {
        if let Some(s) = self.page_mut_live().shape_mut(id) {
            s.center = center;
            s.size = Vec2::new(size.x.max(MIN_SHAPE_SIZE), size.y.max(MIN_SHAPE_SIZE));
            s.rotation = normalize_degrees(rotation);
        }
    }

    /// Set a shape's geometry as an undoable (mergeable) edit.
    pub fn set_geometry(&mut self, tag: &str, id: ItemId, center: Point, size: Vec2, rotation: f32) {
        if self.page().shape(id).is_none() {
            return;
        }
        self.checkpoint_merged(tag);
        self.set_geometry_live(id, center, size, rotation);
    }

    /// Rotate each selected shape around its own centre.
    pub fn rotate_selection(&mut self, degrees: f32) {
        let ids = self.selected_shape_ids();
        if ids.is_empty() {
            return;
        }
        self.checkpoint();
        let page = self.page_mut_live();
        for s in page.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            s.rotation = normalize_degrees(s.rotation + degrees);
        }
    }

    pub fn set_endpoint_live(&mut self, id: ItemId, which: End, ep: Endpoint) {
        if let Some(c) = self.page_mut_live().connector_mut(id) {
            *c.endpoint_mut(which) = ep;
        }
    }

    // ----- process streams and port rules ---------------------------------

    /// May end `which` of a stream with `role` be glued to `ep`? Only typed
    /// ports are checked (outlet -> inlet, kind fits the role); free ends and
    /// glue to a whole shape are always fine, and plain lines are never
    /// restricted. The error text is meant for the status bar.
    pub fn glue_allowed(&self, role: StreamRole, which: End, ep: &Endpoint) -> Result<(), String> {
        if role == StreamRole::Line {
            return Ok(());
        }
        let Endpoint::Attached { shape, point } = ep else { return Ok(()) };
        let Some(s) = self.page().shape(*shape) else { return Ok(()) };
        let info = s.port_info(*point);
        let err = match which {
            End::Start if info.direction == PortDirection::Inlet => Some(RuleError::FromInlet),
            End::End if info.direction == PortDirection::Outlet => Some(RuleError::ToOutlet),
            End::Start if !kind_accepts(info.kind, role) => Some(RuleError::StartKind(info.kind, role)),
            End::End if !kind_accepts(info.kind, role) => Some(RuleError::EndKind(info.kind, role)),
            _ => None,
        };
        match err {
            Some(e) => Err(e.to_string()),
            None => Ok(()),
        }
    }

    /// A stream on a column's feed or side-draw slot (`feed.2`, `side_draw.1`) gets its stage parameter in Shape Data
    /// (`feed_stage.2`, `draw_stage.1`), empty until the person fills it in; the slot then shows it as F12 / D5.
    /// Idempotent; returns whether anything was added.
    pub fn sync_slot_params(&mut self) -> bool {
        let mut wanted: Vec<(ItemId, String)> = Vec::new();
        {
            let page = self.page();
            for c in page.connectors.iter().filter(|c| c.stream.is_some()) {
                for ep in [&c.start, &c.end] {
                    if let Endpoint::Attached { shape, point } = ep {
                        if let Some(s) = page.shape(*shape).filter(|s| s.unit_op.is_some()) {
                            if let Some((key, _)) = crate::blocklook::column_stage_param(&s.port_info(*point).id) {
                                wanted.push((*shape, key));
                            }
                        }
                    }
                }
            }
        }
        let mut changed = false;
        for (shape, key) in wanted {
            if let Some(op) = self.page_mut_live().shape_mut(shape).and_then(|s| s.unit_op.as_mut()) {
                if op.param(&key).is_none() {
                    op.params.push(crate::process::UnitParam::spec(&key, "", "-"));
                    changed = true;
                }
            }
        }
        changed
    }

    /// Where a stream end dropped on the body of a block should glue: the first free port whose direction fits the end
    /// (a stream starts at an outlet, ends at an inlet) and whose kind fits the stream (material, energy, signal), lowest
    /// slot first. `None` for a plain line, a shape without typed ports, or when no such port is free (the caller then
    /// glues to the whole shape as before).
    pub fn free_port_for_drop(&self, shape: ItemId, role: StreamRole, which: End) -> Option<usize> {
        if role == StreamRole::Line {
            return None;
        }
        let s = self.page().shape(shape)?;
        s.unit_op.as_ref()?;
        if s.port_info.iter().all(|p| p.is_untyped()) {
            return None;
        }
        let used = crate::blocklook::connected_ports(self.page(), shape);
        (0..s.connection_point_count()).find(|i| {
            let p = s.port_info(*i);
            !used.contains(i)
                && kind_accepts(p.kind, role)
                && match which {
                    End::Start => p.direction != PortDirection::Inlet,
                    End::End => p.direction != PortDirection::Outlet,
                }
        })
    }

    /// Move one end of an existing connector (during a drag, no undo step)
    /// unless the connector is a stream and the new glue breaks the port
    /// rules; then nothing changes and the reason is returned.
    pub fn try_set_endpoint_live(&mut self, id: ItemId, which: End, ep: Endpoint) -> Result<(), String> {
        let role = self.page().connector(id).map(|c| c.stream_role()).unwrap_or(StreamRole::Line);
        self.glue_allowed(role, which, &ep)?;
        self.set_endpoint_live(id, which, ep);
        Ok(())
    }

    /// Add a connector that is a stream of `role` (named automatically).
    /// Refuses glue that breaks the port rules. `StreamRole::Line` adds a
    /// plain connector.
    pub fn add_stream(&mut self, start: Endpoint, end: Endpoint, routing: Routing, role: StreamRole) -> Result<ItemId, String> {
        self.glue_allowed(role, End::Start, &start)?;
        self.glue_allowed(role, End::End, &end)?;
        let name = self.doc.next_stream_name_for(role);
        let id = self.add_connector(start, end, routing);
        if role != StreamRole::Line {
            if let Some(c) = self.page_mut_live().connector_mut(id) {
                c.stream = Some(Stream::new(role, name));
                role.apply_look(c);
            }
        }
        Ok(id)
    }

    /// Rename a block tag or stream name uniquely across the project, propagating
    /// references (text labels, callouts, monikers) in one undoable step.
    /// Returns the number of dependent references updated.
    pub fn rename_object(&mut self, id: ItemId, new_name: &str) -> Result<usize, String> {
        let valid = self.doc.validate_object_name(new_name, Some(id))?;
        let old_name = if let Some(s) = self.page().shape(id) {
            s.tag().to_string()
        } else if let Some(c) = self.page().connector(id) {
            c.stream.as_ref().map(|st| st.name.clone()).unwrap_or_else(|| c.text.clone())
        } else {
            return Err("Object no longer exists.".into());
        };
        if old_name == valid {
            return Ok(0);
        }
        self.checkpoint();
        let mut propagated = 0usize;
        for page in &mut self.doc.pages {
            for s in &mut page.shapes {
                if s.id == id {
                    s.text = valid.clone();
                    // R24-D: the Shape Data "Tag" field follows the canvas tag of a block
                    if s.unit_op.is_some() && s.data_value("Tag").is_some() {
                        s.set_data("Tag", &valid);
                    }
                } else if !old_name.is_empty() && s.text.contains(&format!("!{old_name}!")) {
                    s.text = s.text.replace(&format!("!{old_name}!"), &format!("!{valid}!"));
                    propagated += 1;
                }
            }
            for c in &mut page.connectors {
                if c.id == id {
                    if let Some(st) = c.stream.as_mut() {
                        st.name = valid.clone();
                    }
                    if c.text == old_name {
                        c.text = valid.clone();
                    }
                } else if !old_name.is_empty() && c.text.contains(&format!("!{old_name}!")) {
                    c.text = c.text.replace(&format!("!{old_name}!"), &format!("!{valid}!"));
                    propagated += 1;
                }
            }
        }
        Ok(propagated)
    }

    /// Drop a two-port (material inlet + outlet) block onto an existing material
    /// stream, splitting the stream into two halves in a single undo step.
    pub fn split_stream_with_block(&mut self, conn_id: ItemId, template: &Shape, center: Point, grid: f32) -> Result<ItemId, String> {
        let op = template.unit_op.as_ref().ok_or("Only a process block can split a stream.")?;
        let in_port = template
            .port_info
            .iter()
            .position(|p| p.kind == PortKind::Material && p.direction == PortDirection::Inlet)
            .ok_or("This block has no material inlet port.")?;
        let out_port = template
            .port_info
            .iter()
            .position(|p| p.kind == PortKind::Material && p.direction == PortDirection::Outlet)
            .ok_or("This block has no material outlet port.")?;
        let orig = self.page().connector(conn_id).cloned().ok_or("Stream no longer exists.")?;
        let Some(orig_st) = orig.stream.as_ref().filter(|s| s.role == StreamRole::Material) else {
            return Err("Only a material stream can be split.".into());
        };
        let _ = orig_st;

        self.checkpoint();
        let size = template.size;
        let top_left = center - size * 0.5;
        let snapped = if grid > 0.0 { snap_point(top_left, grid) } else { top_left };
        let block_id = self.doc.alloc_id();
        let mut s = template.clone();
        s.id = block_id;
        s.center = snapped + size * 0.5;
        s.group = None;
        let tag = self.doc.next_block_tag(op.kind);
        s.text = tag;
        self.finish_new_block(&mut s);
        self.page_mut_live().shapes.push(s);
        self.attach_energy_stream(block_id);

        let orig_end = orig.end.clone();
        if let Some(c) = self.page_mut_live().connector_mut(conn_id) {
            c.end = Endpoint::Attached { shape: block_id, point: in_port };
        }
        let next_name = self.doc.next_stream_name_for(StreamRole::Material);
        let new_conn_id = self.doc.alloc_id();
        let mut new_conn = Connector::new(
            new_conn_id,
            Endpoint::Attached { shape: block_id, point: out_port },
            orig_end,
            orig.routing,
        );
        new_conn.stream = Some(Stream::new(StreamRole::Material, next_name));
        StreamRole::Material.apply_look(&mut new_conn);
        self.page_mut_live().connectors.push(new_conn);
        self.selection = vec![block_id];
        Ok(block_id)
    }

    /// Make a connector a stream (or, with None, a plain line again), or
    /// change its role, name or specs. Names must be unique; the new role
    /// must fit the ports the connector is already glued to.
    pub fn set_stream(&mut self, id: ItemId, stream: Option<Stream>) -> Result<(), String> {
        let c = self.page().connector(id).ok_or("That line no longer exists.")?;
        if let Some(st) = &stream {
            if st.role != StreamRole::Line {
                if st.name.trim().is_empty() {
                    return Err("A stream needs a name.".into());
                }
                if !self.doc.stream_name_is_free(&st.name, Some(id)) {
                    return Err(format!("The stream name \"{}\" is already used.", st.name));
                }
                self.glue_allowed(st.role, End::Start, &c.start)?;
                self.glue_allowed(st.role, End::End, &c.end)?;
            }
        }
        if c.stream == stream {
            return Ok(());
        }
        let role_changed = c.stream_role() != stream.as_ref().map(|s| s.role).unwrap_or(StreamRole::Line);
        self.checkpoint();
        if let Some(c) = self.page_mut_live().connector_mut(id) {
            if role_changed {
                if let Some(st) = &stream {
                    st.role.apply_look(c);
                }
            }
            c.stream = stream;
        }
        Ok(())
    }

    /// Edit a shape's process data (unit operation, ports); typing merges
    /// into one undo step per `tag`.
    pub fn edit_process_shape(&mut self, id: ItemId, tag: &str, f: impl FnOnce(&mut Shape)) {
        if self.page().shape(id).is_none() {
            return;
        }
        self.checkpoint_merged(tag);
        if let Some(s) = self.page_mut_live().shape_mut(id) {
            f(s);
        }
    }

    /// Edit a stream's specs (not its name or role: use `set_stream`).
    pub fn edit_stream(&mut self, id: ItemId, tag: &str, f: impl FnOnce(&mut Stream)) {
        if self.page().connector(id).is_none_or(|c| c.stream.is_none()) {
            return;
        }
        self.checkpoint_merged(tag);
        if let Some(st) = self.page_mut_live().connector_mut(id).and_then(|c| c.stream.as_mut()) {
            f(st);
        }
    }

    /// Replace the document's component list (one undo step).
    pub fn set_components(&mut self, components: Vec<Component>) {
        if self.doc.components == components {
            return;
        }
        self.checkpoint();
        self.doc.components = components;
    }

    /// Set the property environment and the active unit set (one undo step).
    pub fn set_environment(&mut self, environment: crate::contract::Environment, unit_set: crate::contract::UnitSetName) {
        if self.doc.environment == environment && self.doc.unit_set == unit_set {
            return;
        }
        self.checkpoint();
        self.doc.environment = environment;
        self.doc.unit_set = unit_set;
    }

    /// Set the units of the Custom set (one undo step); a unit is kept only when it fits its quantity.
    pub fn set_custom_units(&mut self, custom: std::collections::BTreeMap<String, String>) {
        if self.doc.custom_units != custom {
            self.checkpoint();
            self.doc.custom_units = custom;
        }
    }

    /// Set the active unit set only.
    /// Change the unit set. Everything follows it at once (R24-A): stream specs and block parameters are converted to the
    /// set's units (per-cell unit choices are reset); the numbers mean the same thing in SI.
    pub fn set_unit_set(&mut self, unit_set: crate::contract::UnitSetName) {
        if self.doc.unit_set != unit_set {
            self.checkpoint();
            self.doc.unit_set = unit_set;
            self.doc.apply_unit_set_to_inputs();
        }
    }

    /// Set the engine's iteration options.
    pub fn set_solver_options(&mut self, options: crate::contract::SolverOptions) {
        if self.doc.solver_options != options {
            self.checkpoint();
            self.doc.solver_options = options;
        }
    }

    /// The index of this page's "Results" layer, adding it if needed.
    pub fn ensure_results_layer(&mut self) -> usize {
        if let Some(i) = self.page().layers.iter().position(|l| l.name == "Results") {
            return i;
        }
        self.add_layer("Results")
    }

    /// Add a stream table (a shape that shows the results of every stream)
    /// on the page's Results layer.
    pub fn add_stream_table(&mut self, center: Point) -> ItemId {
        let layer = self.ensure_results_layer() as u32;
        let id = self.add_shape(ShapeKind::StreamTable, center);
        if let Some(s) = self.page_mut_live().shape_mut(id) {
            s.layer = layer;
        }
        id
    }

    /// Store simulator results in the document (one undo step).
    pub fn apply_results(&mut self, results: &ResultsFile) -> ApplyReport {
        self.checkpoint();
        let report = flowsheet::apply_results(&mut self.doc, results);
        self.doc.results_stale = false;
        // Every page with process data gets a "Results" layer, so the tags,
        // badges and tables can be hidden together.
        for p in &mut self.doc.pages {
            let has_process = p.shapes.iter().any(|s| s.unit_op.is_some()) || p.connectors.iter().any(|c| c.stream.is_some());
            if has_process && !p.layers.iter().any(|l| l.name == "Results") {
                p.layers.push(Layer::named("Results"));
            }
        }
        report
    }

    /// Remove stored results (not an undo step per R13). Returns whether there were any.
    pub fn clear_results(&mut self) -> bool {
        if self.doc.results.is_none() {
            return false;
        }
        self.doc.results_stale = false;
        flowsheet::clear_results(&mut self.doc)
    }

    // ----- text and style ------------------------------------------------

    /// Set the text of a shape or connector (one undo step).
    pub fn set_text(&mut self, id: ItemId, text: &str) {
        let current = match self.page().item(id) {
            Some(ItemRef::Shape(s)) => &s.text,
            Some(ItemRef::Connector(c)) => &c.text,
            None => return,
        };
        if current == text {
            return;
        }
        self.checkpoint();
        self.set_text_live(id, text);
    }

    /// Set text as a mergeable edit (typing in the properties panel).
    pub fn set_text_merged(&mut self, id: ItemId, text: &str) {
        self.checkpoint_merged("text");
        self.set_text_live(id, text);
    }

    fn set_text_live(&mut self, id: ItemId, text: &str) {
        let page = self.page_mut_live();
        if let Some(s) = page.shape_mut(id) {
            // R24-D: a block whose Tag field mirrored its canvas tag keeps mirroring it
            if s.unit_op.is_some() && s.data_value("Tag").is_some_and(|t| t == s.text) {
                s.set_data("Tag", text);
            }
            s.text = text.to_string();
        } else if let Some(c) = page.connector_mut(id) {
            c.text = text.to_string();
        }
    }

    /// Change the style of every selected item. Consecutive edits with the
    /// same `tag` merge into one undo step.
    pub fn edit_selected_styles(&mut self, tag: &str, f: impl Fn(&mut Style)) {
        if self.selection.is_empty() {
            return;
        }
        self.checkpoint_merged(tag);
        let ids = self.selection.clone();
        let page = self.page_mut_live();
        for s in page.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            f(&mut s.style);
        }
        for c in page.connectors.iter_mut().filter(|c| ids.contains(&c.id)) {
            f(&mut c.style);
        }
    }

    /// Change connector-only properties (routing, arrowheads) of the selection.
    pub fn edit_selected_connectors(&mut self, tag: &str, f: impl Fn(&mut Connector)) {
        let ids = self.selected_connector_ids();
        if ids.is_empty() {
            return;
        }
        self.checkpoint_merged(tag);
        let page = self.page_mut_live();
        for c in page.connectors.iter_mut().filter(|c| ids.contains(&c.id)) {
            f(c);
        }
    }

    // ----- z-order --------------------------------------------------------

    pub fn bring_to_front(&mut self) {
        self.reorder(true);
    }
    pub fn send_to_back(&mut self) {
        self.reorder(false);
    }

    fn reorder(&mut self, front: bool) {
        let ids = self.selected_shape_ids();
        if ids.is_empty() {
            return;
        }
        self.checkpoint();
        let page = self.page_mut_live();
        let (picked, rest): (Vec<Shape>, Vec<Shape>) = page.shapes.drain(..).partition(|s| ids.contains(&s.id));
        page.shapes = if front { rest.into_iter().chain(picked).collect() } else { picked.into_iter().chain(rest).collect() };
    }

    // ----- align & distribute -------------------------------------------

    /// Align selected shapes to the edge/centre of their combined bounds.
    pub fn align(&mut self, how: Align) -> bool {
        let ids = self.selected_shape_ids();
        if ids.len() < 2 {
            return false;
        }
        let page = self.page();
        let bounds: Vec<(ItemId, Rect)> = ids.iter().filter_map(|id| page.shape(*id).map(|s| (*id, s.bounds()))).collect();
        let all = bounds.iter().map(|b| b.1).reduce(|a, b| a.union(&b)).unwrap();
        self.checkpoint();
        let page = self.page_mut_live();
        for (id, b) in bounds {
            let delta = match how {
                Align::Left => Vec2::new(all.min.x - b.min.x, 0.0),
                Align::Center => Vec2::new(all.center().x - b.center().x, 0.0),
                Align::Right => Vec2::new(all.max.x - b.max.x, 0.0),
                Align::Top => Vec2::new(0.0, all.min.y - b.min.y),
                Align::Middle => Vec2::new(0.0, all.center().y - b.center().y),
                Align::Bottom => Vec2::new(0.0, all.max.y - b.max.y),
            };
            if let Some(s) = page.shape_mut(id) {
                s.center += delta;
            }
        }
        true
    }

    /// Space selected shapes evenly (equal gaps) between the outermost two.
    pub fn distribute(&mut self, axis: Axis) -> bool {
        let ids = self.selected_shape_ids();
        if ids.len() < 3 {
            return false;
        }
        let page = self.page();
        let mut items: Vec<(ItemId, Rect)> = ids.iter().filter_map(|id| page.shape(*id).map(|s| (*id, s.bounds()))).collect();
        let key = |r: &Rect| match axis {
            Axis::Horizontal => r.center().x,
            Axis::Vertical => r.center().y,
        };
        items.sort_by(|a, b| key(&a.1).total_cmp(&key(&b.1)));
        let (lo, hi, extent): (f32, f32, f32) = match axis {
            Axis::Horizontal => (
                items[0].1.min.x,
                items.iter().map(|i| i.1.max.x).fold(f32::MIN, f32::max),
                items.iter().map(|i| i.1.width()).sum(),
            ),
            Axis::Vertical => (
                items[0].1.min.y,
                items.iter().map(|i| i.1.max.y).fold(f32::MIN, f32::max),
                items.iter().map(|i| i.1.height()).sum(),
            ),
        };
        let gap = ((hi - lo) - extent) / (items.len() - 1) as f32;
        self.checkpoint();
        let page = self.page_mut_live();
        let mut cursor = lo;
        for (id, r) in items {
            let delta = match axis {
                Axis::Horizontal => Vec2::new(cursor - r.min.x, 0.0),
                Axis::Vertical => Vec2::new(0.0, cursor - r.min.y),
            };
            if let Some(s) = page.shape_mut(id) {
                s.center += delta;
            }
            cursor += match axis {
                Axis::Horizontal => r.width(),
                Axis::Vertical => r.height(),
            } + gap;
        }
        true
    }

    // ----- clipboard -------------------------------------------------------

    /// Copy the selection. Returns the copied items (also kept internally).
    pub fn copy(&mut self) -> Option<Clipboard> {
        if self.selection.is_empty() {
            return None;
        }
        let page = self.page();
        let shapes: Vec<Shape> = page.shapes.iter().filter(|s| self.selection.contains(&s.id)).cloned().collect();
        let shape_ids: Vec<ItemId> = shapes.iter().map(|s| s.id).collect();
        let connectors: Vec<Connector> = page
            .connectors
            .iter()
            .filter(|c| self.selection.contains(&c.id))
            .map(|c| {
                let mut c = c.clone();
                for which in [End::Start, End::End] {
                    let ep = c.endpoint(which).clone();
                    if let Some(sid) = ep.attached_shape() {
                        if !shape_ids.contains(&sid) {
                            let (a, b) = page.connector_ends(&c);
                            let at = if which == End::Start { a.0 } else { b.0 };
                            *c.endpoint_mut(which) = Endpoint::Free { at };
                        }
                    }
                }
                c
            })
            .collect();
        let clip = Clipboard { shapes, connectors };
        self.clipboard = Some(clip.clone());
        Some(clip)
    }

    pub fn cut(&mut self) -> Option<Clipboard> {
        let clip = self.copy()?;
        self.delete_selection();
        Some(clip)
    }

    pub fn clipboard(&self) -> Option<&Clipboard> {
        self.clipboard.as_ref()
    }

    /// Paste the internal clipboard.
    pub fn paste(&mut self) -> bool {
        match self.clipboard.clone() {
            Some(clip) => self.paste_clipboard(clip),
            None => false,
        }
    }

    /// Paste `clip` offset from where it was copied; the pasted items become
    /// the selection, and the next paste is offset again.
    pub fn paste_clipboard(&mut self, clip: Clipboard) -> bool {
        self.paste_offset(clip, Vec2::new(PASTE_OFFSET, PASTE_OFFSET), true)
    }

    fn paste_offset(&mut self, mut clip: Clipboard, offset: Vec2, remember: bool) -> bool {
        if clip.is_empty() {
            return false;
        }
        for s in &mut clip.shapes {
            s.center += offset;
        }
        for c in &mut clip.connectors {
            for ep in [&mut c.start, &mut c.end] {
                if let Endpoint::Free { at } = ep {
                    *at += offset;
                }
            }
        }
        if remember {
            self.clipboard = Some(clip.clone());
        }
        self.checkpoint();
        let mut map = HashMap::new();
        let mut groups = HashMap::new();
        let mut new_sel = Vec::new();
        for mut s in clip.shapes {
            let id = self.doc.alloc_id();
            map.insert(s.id, id);
            s.id = id;
            if let Some(g) = s.group {
                let ng = *groups.entry(g).or_insert_with(|| self.doc.alloc_id());
                s.group = Some(ng);
            }
            new_sel.push(id);
            self.page_mut_live().shapes.push(s);
        }
        for mut c in clip.connectors {
            c.id = self.doc.alloc_id();
            new_sel.push(c.id);
            if let Some(g) = c.group {
                let ng = *groups.entry(g).or_insert_with(|| self.doc.alloc_id());
                c.group = Some(ng);
            }
            for which in [End::Start, End::End] {
                let ep = c.endpoint(which).clone();
                if let Some(shape) = ep.attached_shape() {
                    *c.endpoint_mut(which) = match map.get(&shape) {
                        Some(n) => ep.with_shape(*n),
                        // Should not happen (copy frees such ends) - keep it safe.
                        None => Endpoint::Free { at: Point::ZERO },
                    };
                }
            }
            self.page_mut_live().connectors.push(c);
        }
        self.selection = new_sel;
        true
    }

    /// Copy + paste in one step (Ctrl+D).
    pub fn duplicate(&mut self) -> bool {
        let saved = self.clipboard.clone();
        let ok = match self.copy() {
            Some(clip) => self.paste_clipboard(clip),
            None => false,
        };
        self.clipboard = saved;
        ok
    }
}

/// One of the four AutoConnect directions.
pub const AUTOCONNECT_DIRS: [Vec2; 4] = [Vec2::new(0.0, -1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(-1.0, 0.0)];

/// Gap AutoConnect leaves between a shape and the new one (page units).
pub const AUTOCONNECT_GAP: f32 = 60.0;

impl Editor {
    // ----- groups ---------------------------------------------------------

    /// Group the selection (Ctrl+G). Returns the new group id.
    pub fn group_selection(&mut self) -> Option<ItemId> {
        if self.selection.len() < 2 {
            return None;
        }
        self.checkpoint();
        let g = self.doc.alloc_id();
        let ids = self.selection.clone();
        let page = self.page_mut_live();
        for s in page.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            s.group = Some(g);
        }
        for c in page.connectors.iter_mut().filter(|c| ids.contains(&c.id)) {
            c.group = Some(g);
        }
        Some(g)
    }

    /// Ungroup every group touched by the selection (Ctrl+Shift+U).
    pub fn ungroup_selection(&mut self) -> bool {
        let page = self.page();
        let groups: Vec<ItemId> = self.selection.iter().filter_map(|id| page.group_of(*id)).collect();
        if groups.is_empty() {
            return false;
        }
        self.checkpoint();
        let page = self.page_mut_live();
        for s in page.shapes.iter_mut() {
            if s.group.is_some_and(|g| groups.contains(&g)) {
                s.group = None;
            }
        }
        for c in page.connectors.iter_mut() {
            if c.group.is_some_and(|g| groups.contains(&g)) {
                c.group = None;
            }
        }
        true
    }

    /// Click selection with Visio's group behaviour: the first click selects
    /// the whole group, a second click on a member selects just that member.
    pub fn click_select(&mut self, id: ItemId, additive: bool) {
        let page = self.page();
        let Some(g) = page.group_of(id) else {
            self.select(id, additive);
            return;
        };
        let members = page.group_members(g);
        let whole = members.iter().all(|m| self.selection.contains(m));
        if additive {
            if whole {
                self.selection.retain(|s| !members.contains(s));
            } else {
                for m in members {
                    if !self.selection.contains(&m) {
                        self.selection.push(m);
                    }
                }
            }
        } else if whole && self.selection.len() == members.len() {
            self.selection = vec![id];
        } else if self.selection == [id] {
            // Already sub-selected: keep it.
        } else {
            self.selection = members;
        }
    }

    /// Selected ids plus, for selected containers, the shapes inside them.
    pub fn with_container_members(&self, ids: &[ItemId]) -> Vec<ItemId> {
        let page = self.page();
        let mut out = ids.to_vec();
        for id in ids {
            if let Some(c) = page.shape(*id).filter(|s| s.kind == ShapeKind::Container) {
                let b = c.bounds();
                for s in &page.shapes {
                    if s.id != c.id && !out.contains(&s.id) && b.contains_rect(&s.bounds()) {
                        out.push(s.id);
                    }
                }
                for k in &page.connectors {
                    let path = page.connector_path(k);
                    if !out.contains(&k.id) && !path.is_empty() && path.iter().all(|p| b.contains(*p)) {
                        out.push(k.id);
                    }
                }
            }
        }
        out
    }

    // ----- flip -----------------------------------------------------------

    /// Flip the selection left-right (Ctrl+H) or top-bottom (Ctrl+J). Several
    /// shapes are mirrored about the selection's centre.
    pub fn flip_selection(&mut self, horizontal: bool) -> bool {
        let ids = self.selected_shape_ids();
        let Some(b) = self.selection_bounds() else { return false };
        if ids.is_empty() {
            return false;
        }
        let c = b.center();
        let multi = self.selection.len() > 1;
        let sel = self.selection.clone();
        self.checkpoint();
        let page = self.page_mut_live();
        for s in page.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            if horizontal {
                s.flip_x = !s.flip_x;
                if multi {
                    s.center.x = 2.0 * c.x - s.center.x;
                }
            } else {
                s.flip_y = !s.flip_y;
                if multi {
                    s.center.y = 2.0 * c.y - s.center.y;
                }
            }
            s.rotation = normalize_degrees(-s.rotation);
        }
        for k in page.connectors.iter_mut().filter(|k| sel.contains(&k.id)) {
            for ep in [&mut k.start, &mut k.end] {
                if let Endpoint::Free { at } = ep {
                    if horizontal {
                        at.x = 2.0 * c.x - at.x;
                    } else {
                        at.y = 2.0 * c.y - at.y;
                    }
                }
            }
        }
        true
    }

    // ----- layers ---------------------------------------------------------

    pub fn add_layer(&mut self, name: &str) -> usize {
        self.checkpoint();
        let page = self.page_mut_live();
        page.layers.push(Layer::named(name));
        page.layers.len() - 1
    }

    /// Change a layer's name/visibility/print/lock/colour (mergeable).
    pub fn update_layer(&mut self, index: usize, f: impl FnOnce(&mut Layer)) {
        if index >= self.page().layers.len() {
            return;
        }
        self.checkpoint_merged("layer");
        f(&mut self.page_mut_live().layers[index]);
        // Hidden or locked items can't stay selected.
        let page = self.page();
        let keep: Vec<ItemId> = self
            .selection
            .iter()
            .copied()
            .filter(|id| match page.item(*id) {
                Some(ItemRef::Shape(s)) => page.layer_editable(s.layer),
                Some(ItemRef::Connector(c)) => page.layer_editable(c.layer),
                None => false,
            })
            .collect();
        self.selection = keep;
    }

    /// Delete a layer; its items move to the first layer.
    pub fn remove_layer(&mut self, index: usize) -> bool {
        if self.page().layers.len() <= 1 || index >= self.page().layers.len() {
            return false;
        }
        self.checkpoint();
        let page = self.page_mut_live();
        page.layers.remove(index);
        let fix = |l: &mut u32| {
            if *l as usize == index {
                *l = 0;
            } else if *l as usize > index {
                *l -= 1;
            }
        };
        for s in &mut page.shapes {
            fix(&mut s.layer);
        }
        for c in &mut page.connectors {
            fix(&mut c.layer);
        }
        true
    }

    /// Put the selected items on layer `index`.
    pub fn assign_selection_to_layer(&mut self, index: usize) {
        if index >= self.page().layers.len() || self.selection.is_empty() {
            return;
        }
        self.checkpoint();
        let ids = self.selection.clone();
        let page = self.page_mut_live();
        for s in page.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
            s.layer = index as u32;
        }
        for c in page.connectors.iter_mut().filter(|c| ids.contains(&c.id)) {
            c.layer = index as u32;
        }
    }

    // ----- connection points ---------------------------------------------

    /// Add a connection point to `shape` at page point `at` (connection
    /// point tool, Ctrl+click). Returns its index.
    pub fn add_port(&mut self, shape: ItemId, at: Point) -> Option<usize> {
        let s = self.page().shape(shape)?;
        let l = s.world_to_local(at);
        let fx = if s.flip_x { -1.0 } else { 1.0 };
        let fy = if s.flip_y { -1.0 } else { 1.0 };
        let frac = Point::new(
            (l.x / s.size.x.max(1e-3) * fx).clamp(-0.75, 0.75),
            (l.y / s.size.y.max(1e-3) * fy).clamp(-0.75, 0.75),
        );
        self.checkpoint();
        let s = self.page_mut_live().shape_mut(shape)?;
        if s.ports.is_empty() {
            s.ports = s.ports_unflipped();
        }
        s.ports.push(frac);
        Some(s.ports.len() - 1)
    }

    /// Delete connection point `index`; lines glued to it switch to dynamic
    /// glue on the same shape.
    pub fn remove_port(&mut self, shape: ItemId, index: usize) -> bool {
        let Some(s) = self.page().shape(shape) else { return false };
        if index >= s.connection_point_count() {
            return false;
        }
        self.checkpoint();
        let page = self.page_mut_live();
        if let Some(s) = page.shape_mut(shape) {
            if s.ports.is_empty() {
                s.ports = s.ports_unflipped();
            }
            s.ports.remove(index);
        }
        for c in &mut page.connectors {
            for ep in [&mut c.start, &mut c.end] {
                if let Endpoint::Attached { shape: sid, point } = ep {
                    if *sid == shape {
                        if *point == index {
                            *ep = Endpoint::Dynamic { shape };
                        } else if *point > index {
                            *point -= 1;
                        }
                    }
                }
            }
        }
        true
    }

    // ----- format painter -------------------------------------------------

    /// Apply a copied style to items (Format Painter).
    pub fn paint_style(&mut self, style: &Style, targets: &[ItemId]) {
        if targets.is_empty() {
            return;
        }
        self.checkpoint();
        let page = self.page_mut_live();
        for s in page.shapes.iter_mut().filter(|s| targets.contains(&s.id)) {
            s.style = style.clone();
        }
        for c in page.connectors.iter_mut().filter(|c| targets.contains(&c.id)) {
            let keep = (c.style.fill, c.style.shadow);
            c.style = style.clone();
            (c.style.fill, c.style.shadow) = keep;
        }
    }

    // ----- find and replace ----------------------------------------------

    /// Items whose text contains `needle`: (page index, id).
    pub fn find_text(&self, needle: &str, match_case: bool, all_pages: bool) -> Vec<(usize, ItemId)> {
        if needle.is_empty() {
            return Vec::new();
        }
        let norm = |t: &str| if match_case { t.to_string() } else { t.to_lowercase() };
        let n = norm(needle);
        let pages: Vec<usize> = if all_pages { (0..self.doc.pages.len()).collect() } else { vec![self.page_index()] };
        let mut out = Vec::new();
        for pi in pages {
            let page = &self.doc.pages[pi];
            for sh in &page.shapes {
                if norm(&sh.text).contains(&n) || sh.data.iter().any(|d| norm(&d.value).contains(&n)) {
                    out.push((pi, sh.id));
                }
            }
            for c in &page.connectors {
                if norm(&c.text).contains(&n) {
                    out.push((pi, c.id));
                }
            }
        }
        out
    }

    /// Replace `needle` in all shape and connector text. Returns the count.
    pub fn replace_text(&mut self, needle: &str, with: &str, match_case: bool, all_pages: bool) -> usize {
        let hits = self.find_text(needle, match_case, all_pages);
        if hits.is_empty() {
            return 0;
        }
        self.checkpoint();
        let mut count = 0;
        let rep = |t: &str| -> (String, usize) {
            if match_case {
                (t.replace(needle, with), t.matches(needle).count())
            } else {
                let lower = t.to_lowercase();
                let nl = needle.to_lowercase();
                let mut out = String::new();
                let mut i = 0;
                let mut n = 0;
                while let Some(pos) = lower[i..].find(&nl) {
                    out.push_str(&t[i..i + pos]);
                    out.push_str(with);
                    i += pos + nl.len();
                    n += 1;
                }
                out.push_str(&t[i..]);
                (out, n)
            }
        };
        for (pi, id) in hits {
            let page = &mut self.doc.pages[pi];
            if let Some(s) = page.shape_mut(id) {
                let (t, n) = rep(&s.text);
                s.text = t;
                count += n;
                for d in &mut s.data {
                    let (v, n) = rep(&d.value);
                    d.value = v;
                    count += n;
                }
            } else if let Some(c) = page.connector_mut(id) {
                let (t, n) = rep(&c.text);
                c.text = t;
                count += n;
            }
        }
        self.dirty = true;
        count
    }

    // ----- Position > Auto align & space ---------------------------------

    /// Line the selected shapes up in rows (or columns, whichever the
    /// layout is closer to) and space them evenly.
    pub fn auto_align_space(&mut self) -> bool {
        let ids = self.selected_shape_ids();
        if ids.len() < 2 {
            return false;
        }
        let page = self.page();
        let rects: Vec<(ItemId, Rect)> = ids.iter().filter_map(|id| page.shape(*id).map(|s| (*id, s.bounds()))).collect();
        let span_x = rects.iter().map(|r| r.1.center().x).fold(f32::MIN, f32::max) - rects.iter().map(|r| r.1.center().x).fold(f32::MAX, f32::min);
        let span_y = rects.iter().map(|r| r.1.center().y).fold(f32::MIN, f32::max) - rects.iter().map(|r| r.1.center().y).fold(f32::MAX, f32::min);
        let rows = span_x >= span_y;
        // Cluster into rows (or columns) by centre.
        let key = |r: &Rect| if rows { r.center().y } else { r.center().x };
        let mut sorted = rects.clone();
        sorted.sort_by(|a, b| key(&a.1).total_cmp(&key(&b.1)));
        let tol = rects.iter().map(|r| if rows { r.1.height() } else { r.1.width() }).sum::<f32>() / rects.len() as f32 * 0.6;
        let mut clusters: Vec<Vec<(ItemId, Rect)>> = Vec::new();
        for r in sorted {
            match clusters.last_mut() {
                Some(c) if (key(&r.1) - key(&c[0].1)).abs() <= tol => c.push(r),
                _ => clusters.push(vec![r]),
            }
        }
        self.checkpoint();
        let gap = 40.0;
        let page = self.page_mut_live();
        for cl in clusters {
            let mean = cl.iter().map(|r| key(&r.1)).sum::<f32>() / cl.len() as f32;
            let mut items = cl;
            items.sort_by(|a, b| {
                let k = |r: &Rect| if rows { r.min.x } else { r.min.y };
                k(&a.1).total_cmp(&k(&b.1))
            });
            let mut cursor = if rows { items[0].1.min.x } else { items[0].1.min.y };
            for (id, r) in items {
                let d = if rows {
                    Vec2::new(cursor - r.min.x, mean - r.center().y)
                } else {
                    Vec2::new(mean - r.center().x, cursor - r.min.y)
                };
                if let Some(s) = page.shape_mut(id) {
                    s.center += d;
                }
                cursor += if rows { r.width() } else { r.height() } + gap;
            }
        }
        true
    }

    /// Copy the selection in place (Ctrl+drag); the copies become the selection.
    pub fn duplicate_in_place(&mut self) -> bool {
        let saved = self.clipboard.clone();
        let ok = match self.copy() {
            Some(clip) => self.paste_offset(clip, Vec2::ZERO, false),
            None => false,
        };
        self.clipboard = saved;
        ok
    }

    // ----- AutoConnect ----------------------------------------------------

    /// Add a shape next to `from` in direction `dir` (one of
    /// [`AUTOCONNECT_DIRS`]) and connect them with a dynamic connector.
    /// `template` is the master chosen in the Shapes window; without one the
    /// new shape copies `from` (without its text and data values).
    pub fn autoconnect(&mut self, from: ItemId, dir: Vec2, template: Option<&Shape>) -> Option<ItemId> {
        let src = self.page().shape(from)?.clone();
        let mut new = match template {
            Some(t) => t.clone(),
            None => {
                let mut c = src.clone();
                c.text.clear();
                for d in &mut c.data {
                    d.value.clear();
                }
                c.group = None;
                c
            }
        };
        let sb = src.bounds();
        let half = |sz: Vec2| if dir.x != 0.0 { sz.x * 0.5 } else { sz.y * 0.5 };
        let nsz = Rect::from_center_size(Point::ZERO, new.size).size();
        let dist = half(sb.size()) + AUTOCONNECT_GAP + half(nsz);
        self.checkpoint();
        let id = self.doc.alloc_id();
        new.id = id;
        new.center = sb.center() + dir * dist;
        let cid = self.doc.alloc_id();
        let mut conn = Connector::new(cid, Endpoint::Dynamic { shape: from }, Endpoint::Dynamic { shape: id }, Routing::Orthogonal);
        conn.layer = src.layer;
        let page = self.page_mut_live();
        page.shapes.push(new);
        page.connectors.push(conn);
        self.selection = vec![id];
        Some(id)
    }

    // ----- Shape Data -----------------------------------------------------

    /// Set a Shape Data value (typing merges into one undo step).
    pub fn set_shape_data(&mut self, id: ItemId, label: &str, value: &str) {
        let Some(s) = self.page().shape(id) else { return };
        if s.data_value(label) == Some(value) {
            return;
        }
        self.checkpoint_merged(&format!("data:{label}"));
        if let Some(s) = self.page_mut_live().shape_mut(id) {
            // A shape showing its tag keeps showing it.
            if label == "Tag" && s.data_value("Tag").is_some_and(|old| old == s.text) {
                s.text = value.to_string();
            }
            s.set_data(label, value);
        }
    }

    pub fn add_shape_data_field(&mut self, id: ItemId, label: &str) {
        let label = label.trim();
        let Some(s) = self.page().shape(id) else { return };
        if label.is_empty() || s.data_value(label).is_some() {
            return;
        }
        self.checkpoint();
        if let Some(s) = self.page_mut_live().shape_mut(id) {
            s.set_data(label, "");
        }
    }

    pub fn remove_shape_data_field(&mut self, id: ItemId, label: &str) {
        if self.page().shape(id).and_then(|s| s.data_value(label)).is_none() {
            return;
        }
        self.checkpoint();
        if let Some(s) = self.page_mut_live().shape_mut(id) {
            s.data.retain(|d| d.label != label);
        }
    }

    // ----- Insert ---------------------------------------------------------

    /// Borders & Titles: put a border and a title block on a background
    /// page and show it behind every foreground page that has none.
    /// Returns (background page index, title block id).
    pub fn insert_title_block(&mut self) -> (usize, ItemId) {
        self.checkpoint();
        let current = self.page_index();
        let setup = self.doc.pages[current].setup.clone();
        let bg_index = match self.doc.background_of(current).map(|p| p.uid) {
            Some(uid) => self.doc.pages.iter().position(|p| p.uid == uid).unwrap(),
            None => {
                let mut p = Page::new(self.doc.unique_page_name("Background"));
                p.is_background = true;
                p.setup = setup.clone();
                p.uid = self.doc.alloc_id().0;
                self.doc.pages.push(p);
                self.doc.pages.len() - 1
            }
        };
        let uid = self.doc.pages[bg_index].uid;
        for p in self.doc.pages.iter_mut().filter(|p| !p.is_background && p.background.is_none()) {
            p.background = Some(uid);
        }
        let sheet = self.doc.pages[bg_index].setup.size();
        let margin = 10.0 * UNITS_PER_MM;
        // Border (unless one is there already).
        if !self.doc.pages[bg_index].shapes.iter().any(|s| s.data_value("Role") == Some("Border")) {
            let id = self.doc.alloc_id();
            let mut b = Shape::new(id, ShapeKind::Rectangle, Point::new(sheet.x * 0.5, sheet.y * 0.5));
            b.size = Vec2::new(sheet.x - 2.0 * margin, sheet.y - 2.0 * margin);
            b.style.fill = Color::TRANSPARENT;
            b.style.stroke = Color::BLACK;
            b.style.stroke_width = 1.5;
            b.set_data("Role", "Border");
            self.doc.pages[bg_index].shapes.insert(0, b);
        }
        let existing = self.doc.pages[bg_index].shapes.iter().find(|s| s.kind == ShapeKind::TitleBlock).map(|s| s.id);
        let id = match existing {
            Some(id) => id,
            None => {
                let id = self.doc.alloc_id();
                let size = ShapeKind::TitleBlock.default_size();
                let c = Point::new(sheet.x - margin - size.x * 0.5, sheet.y - margin - size.y * 0.5);
                let mut t = Shape::new(id, ShapeKind::TitleBlock, c);
                t.set_data("Scale", &setup.scale_label());
                self.doc.pages[bg_index].shapes.push(t);
                id
            }
        };
        self.dirty = true;
        (bg_index, id)
    }

    /// A container around the selection (or an empty one at `center`),
    /// placed behind everything.
    pub fn add_container(&mut self, center: Point) -> ItemId {
        let around = self.selection_bounds();
        self.checkpoint();
        let id = self.doc.alloc_id();
        let mut c = Shape::new(id, ShapeKind::Container, center);
        if let Some(b) = around {
            let b = b.expand(20.0);
            c.size = Vec2::new(b.width(), b.height() + 24.0);
            c.center = Point::new(b.center().x, b.center().y - 12.0);
        }
        self.page_mut_live().shapes.insert(0, c);
        self.selection = vec![id];
        id
    }

    /// A callout; with one shape selected it sits beside it, tied to it by
    /// a thin leader line.
    pub fn add_callout(&mut self, center: Point) -> ItemId {
        let target = self.selected_shape_ids().first().copied();
        let anchor = target.and_then(|t| self.page().shape(t)).map(|s| s.bounds());
        self.checkpoint();
        let id = self.doc.alloc_id();
        let pos = anchor.map(|b| Point::new(b.max.x + 110.0, b.min.y - 50.0)).unwrap_or(center);
        let callout = Shape::new(id, ShapeKind::Callout, pos);
        self.page_mut_live().shapes.push(callout);
        if let Some(t) = target {
            let cid = self.doc.alloc_id();
            let mut c = Connector::new(cid, Endpoint::Dynamic { shape: id }, Endpoint::Dynamic { shape: t }, Routing::Straight);
            c.end_arrow = ArrowHead::None;
            c.style.stroke = Color::rgb(140, 120, 50);
            c.style.stroke_width = 1.0;
            c.style.line_style = LineStyle::Dashed;
            self.page_mut_live().connectors.push(c);
        }
        self.selection = vec![id];
        id
    }

    /// A picture shape holding a base64 PNG of `px` pixels.
    pub fn add_picture(&mut self, png_base64: String, px: (u32, u32), center: Point) -> ItemId {
        let (w, h) = (px.0.max(1) as f32, px.1.max(1) as f32);
        let k = (320.0 / w.max(h)).min(1.0);
        self.checkpoint();
        let id = self.doc.alloc_id();
        let mut s = Shape::new(id, ShapeKind::Picture, center);
        s.size = Vec2::new(w * k, h * k);
        s.image = Some(png_base64);
        self.page_mut_live().shapes.push(s);
        self.selection = vec![id];
        id
    }

    // ----- resizing several shapes at once --------------------------------

    /// Scale shapes (and free connector ends) from box `from` to box `to`
    /// without a checkpoint; `orig` is their state when the drag started.
    pub fn scale_items_live(&mut self, orig: &[Shape], orig_conns: &[Connector], from: Rect, to: Rect) {
        let sx = to.width() / from.width().max(1e-3);
        let sy = to.height() / from.height().max(1e-3);
        let map = |p: Point| Point::new(to.min.x + (p.x - from.min.x) * sx, to.min.y + (p.y - from.min.y) * sy);
        let page = self.page_mut_live();
        for o in orig {
            if let Some(s) = page.shape_mut(o.id) {
                s.center = map(o.center);
                let quarter = (o.rotation / 90.0).round() as i32 % 2 != 0;
                let (kx, ky) = if quarter { (sy, sx) } else { (sx, sy) };
                s.size = Vec2::new((o.size.x * kx).max(MIN_SHAPE_SIZE), (o.size.y * ky).max(MIN_SHAPE_SIZE));
            }
        }
        for o in orig_conns {
            if let Some(c) = page.connector_mut(o.id) {
                for (ep, oep) in [(&mut c.start, &o.start), (&mut c.end, &o.end)] {
                    if let Endpoint::Free { at } = oep {
                        *ep = Endpoint::Free { at: map(*at) };
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod visio_tests {
    use super::*;

    fn ed3() -> (Editor, Vec<ItemId>) {
        let mut ed = Editor::default();
        let ids = (0..3).map(|i| ed.add_shape(ShapeKind::Rectangle, Point::new(100.0 + 200.0 * i as f32, 100.0))).collect();
        (ed, ids)
    }

    #[test]
    fn group_select_subselect_ungroup() {
        let (mut ed, ids) = ed3();
        ed.set_selection(vec![ids[0], ids[1]]);
        let g = ed.group_selection().unwrap();
        ed.clear_selection();
        ed.click_select(ids[0], false);
        assert_eq!(ed.selection().len(), 2, "first click selects the group");
        ed.click_select(ids[1], false);
        assert_eq!(ed.selection(), &[ids[1]], "second click selects inside the group");
        assert_eq!(ed.page().group_members(g).len(), 2);
        ed.set_selection(vec![ids[0]]);
        assert!(ed.ungroup_selection());
        assert!(ed.page().group_of(ids[0]).is_none() && ed.page().group_of(ids[1]).is_none());
        ed.undo();
        assert_eq!(ed.page().group_of(ids[1]), Some(g));
    }

    #[test]
    fn flip_mirrors_about_selection_centre() {
        let (mut ed, ids) = ed3();
        ed.set_selection(vec![ids[0], ids[2]]);
        assert!(ed.flip_selection(true));
        let a = ed.page().shape(ids[0]).unwrap();
        assert!(a.flip_x && a.center.x == 500.0);
        assert!(ed.flip_selection(false));
        assert!(ed.page().shape(ids[2]).unwrap().flip_y);
    }

    #[test]
    fn layers_hide_and_lock() {
        let (mut ed, ids) = ed3();
        let l = ed.add_layer("Instruments");
        ed.set_selection(vec![ids[0]]);
        ed.assign_selection_to_layer(l);
        assert_eq!(ed.hit_test(Point::new(100.0, 100.0), 3.0), Some(Hit::Shape(ids[0])));
        ed.update_layer(l, |x| x.locked = true);
        assert_eq!(ed.hit_test(Point::new(100.0, 100.0), 3.0), None);
        assert!(ed.selection().is_empty());
        assert!(ed.remove_layer(l));
        assert_eq!(ed.page().shape(ids[0]).unwrap().layer, 0);
    }

    #[test]
    fn ports_add_remove_rebind_glue() {
        let (mut ed, ids) = ed3();
        let c = ed.add_connector(Endpoint::Attached { shape: ids[0], point: 1 }, Endpoint::Attached { shape: ids[1], point: 3 }, Routing::Straight);
        let i = ed.add_port(ids[0], Point::new(130.0, 100.0)).unwrap();
        assert_eq!(i, 4);
        assert_eq!(ed.page().shape(ids[0]).unwrap().connection_point_count(), 5);
        assert!(ed.remove_port(ids[0], 1));
        assert_eq!(ed.page().connector(c).unwrap().start, Endpoint::Dynamic { shape: ids[0] });
        assert!(ed.remove_port(ids[1], 0));
        assert_eq!(ed.page().connector(c).unwrap().end, Endpoint::Attached { shape: ids[1], point: 2 });
    }

    #[test]
    fn find_replace_and_painter() {
        let (mut ed, ids) = ed3();
        ed.set_text(ids[0], "Pump P-101");
        ed.set_text(ids[1], "pump P-102");
        assert_eq!(ed.find_text("PUMP", false, true).len(), 2);
        assert_eq!(ed.find_text("PUMP", true, true).len(), 0);
        assert_eq!(ed.replace_text("pump", "Compressor", false, false), 2);
        assert_eq!(ed.page().shape(ids[1]).unwrap().text, "Compressor P-102");
        let mut st = Style::default();
        st.bold = true;
        ed.paint_style(&st, &[ids[2]]);
        assert!(ed.page().shape(ids[2]).unwrap().style.bold);
    }

    #[test]
    fn autoconnect_and_duplicate_in_place() {
        let (mut ed, ids) = ed3();
        let n = ed.autoconnect(ids[2], AUTOCONNECT_DIRS[2], None).unwrap();
        let s = ed.page().shape(n).unwrap();
        assert_eq!(s.center, Point::new(500.0, 100.0 + 35.0 + AUTOCONNECT_GAP + 35.0));
        let c = ed.page().connectors.last().unwrap();
        assert_eq!((c.start.clone(), c.end.clone()), (Endpoint::Dynamic { shape: ids[2] }, Endpoint::Dynamic { shape: n }));
        let path = ed.page().connector_path(c);
        assert!(path[0].approx_eq(Point::new(500.0, 135.0), 1e-3), "{path:?}");
        ed.set_selection(vec![ids[0]]);
        assert!(ed.duplicate_in_place());
        let copy = ed.selection()[0];
        assert_ne!(copy, ids[0]);
        assert_eq!(ed.page().shape(copy).unwrap().center, Point::new(100.0, 100.0));
    }

    #[test]
    fn auto_align_space_makes_a_row() {
        let mut ed = Editor::default();
        let a = ed.add_shape(ShapeKind::Rectangle, Point::new(100.0, 100.0));
        let b = ed.add_shape(ShapeKind::Rectangle, Point::new(400.0, 118.0));
        let c = ed.add_shape(ShapeKind::Rectangle, Point::new(250.0, 90.0));
        ed.set_selection(vec![a, b, c]);
        assert!(ed.auto_align_space());
        let ys: Vec<f32> = [a, b, c].iter().map(|i| ed.page().shape(*i).unwrap().center.y).collect();
        assert!(ys.iter().all(|y| (y - ys[0]).abs() < 0.01));
        let r: Vec<Rect> = [a, c, b].iter().map(|i| ed.page().shape(*i).unwrap().bounds()).collect();
        assert!(((r[1].min.x - r[0].max.x) - (r[2].min.x - r[1].max.x)).abs() < 0.01);
    }

    #[test]
    fn title_block_on_background_and_data() {
        let (mut ed, ids) = ed3();
        let (bg, tb) = ed.insert_title_block();
        assert!(ed.doc.pages[bg].is_background);
        assert_eq!(ed.doc.background_of(0).unwrap().uid, ed.doc.pages[bg].uid);
        assert!(ed.doc.pages[bg].shape(tb).is_some());
        let again = ed.insert_title_block();
        assert_eq!(again.1, tb, "only one title block");
        ed.set_shape_data(ids[0], "Tag", "P-101");
        ed.add_shape_data_field(ids[0], "Material");
        ed.set_shape_data(ids[0], "Material", "SS316");
        assert_eq!(ed.page().shape(ids[0]).unwrap().data_value("Material"), Some("SS316"));
        ed.remove_shape_data_field(ids[0], "Material");
        assert!(ed.page().shape(ids[0]).unwrap().data_value("Material").is_none());
    }

    #[test]
    fn containers_carry_members_and_scaling() {
        let (mut ed, ids) = ed3();
        ed.set_selection(vec![ids[0], ids[1]]);
        let cont = ed.add_container(Point::ZERO);
        assert_eq!(ed.page().shapes[0].id, cont, "container goes to the back");
        let moved = ed.with_container_members(&[cont]);
        assert!(moved.contains(&ids[0]) && moved.contains(&ids[1]) && !moved.contains(&ids[2]));
        let orig: Vec<Shape> = ed.page().shapes.iter().filter(|s| s.id == ids[0] || s.id == ids[1]).cloned().collect();
        let from = Rect::from_min_max(Point::new(40.0, 65.0), Point::new(360.0, 135.0));
        let to = Rect::from_min_max(Point::new(40.0, 65.0), Point::new(680.0, 135.0));
        ed.scale_items_live(&orig, &[], from, to);
        assert_eq!(ed.page().shape(ids[1]).unwrap().center.x, 40.0 + (300.0 - 40.0) * 2.0);
        assert_eq!(ed.page().shape(ids[0]).unwrap().size.x, 240.0);
    }
}

/// Bring an angle into the range [0, 360).
pub fn normalize_degrees(d: f32) -> f32 {
    let r = d.rem_euclid(360.0);
    if (r - 360.0).abs() < 1e-4 {
        0.0
    } else {
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_a_stream_on_a_block_picks_the_first_free_fitting_port() {
        use crate::stencil::StencilLibrary;
        let lib = StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let mut ed = Editor::default();
        let id = ed.doc.alloc_id();
        let mixer = lib.get("blk/mixer").unwrap().make_shape(id, Point::new(200.0, 200.0));
        ed.page_mut_live().shapes.push(mixer);
        let port_id = |ed: &Editor, i: usize| ed.page().shape(id).unwrap().port_info(i).id;
        // inlet end of a material stream: slots in order
        let a = ed.free_port_for_drop(id, StreamRole::Material, End::End).unwrap();
        assert_eq!(port_id(&ed, a), "inlet.1");
        ed.add_stream(Endpoint::Free { at: Point::new(0.0, 0.0) }, Endpoint::Attached { shape: id, point: a }, Routing::Orthogonal, StreamRole::Material).unwrap();
        let b = ed.free_port_for_drop(id, StreamRole::Material, End::End).unwrap();
        assert_eq!(port_id(&ed, b), "inlet.2");
        // the outlet is where a material stream starts
        let o = ed.free_port_for_drop(id, StreamRole::Material, End::Start).unwrap();
        assert_eq!(port_id(&ed, o), "outlet");
        // an energy stream finds no energy port on a mixer; a plain line never uses the rule
        assert_eq!(ed.free_port_for_drop(id, StreamRole::Energy, End::End), None);
        assert_eq!(ed.free_port_for_drop(id, StreamRole::Line, End::End), None);
    }

    #[test]
    fn column_slots_get_stage_parameters_when_a_stream_is_glued() {
        use crate::stencil::StencilLibrary;
        let lib = StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let mut ed = Editor::default();
        let id = ed.doc.alloc_id();
        let col = lib.get("blk/column").unwrap().make_shape(id, Point::new(300.0, 300.0));
        let feed2 = col.port_index("feed.2").unwrap();
        let draw1 = col.port_index("side_draw.1").unwrap();
        ed.page_mut_live().shapes.push(col);
        assert!(!ed.sync_slot_params(), "nothing glued yet");
        ed.add_stream(Endpoint::Free { at: Point::ZERO }, Endpoint::Attached { shape: id, point: feed2 }, Routing::Orthogonal, StreamRole::Material).unwrap();
        ed.add_stream(Endpoint::Attached { shape: id, point: draw1 }, Endpoint::Free { at: Point::new(500.0, 0.0) }, Routing::Orthogonal, StreamRole::Material).unwrap();
        assert!(ed.sync_slot_params());
        let op = ed.page().shape(id).unwrap().unit_op.as_ref().unwrap();
        assert!(op.param("feed_stage.2").is_some() && op.param("draw_stage.1").is_some());
        assert!(op.param("feed_stage.1").is_none(), "only glued slots get a parameter");
        assert!(!ed.sync_slot_params(), "idempotent");
    }

    fn editor_with_rects(n: usize) -> (Editor, Vec<ItemId>) {
        let mut ed = Editor::default();
        let ids = (0..n)
            .map(|i| ed.add_shape(ShapeKind::Rectangle, Point::new(100.0 + 200.0 * i as f32, 100.0)))
            .collect();
        (ed, ids)
    }

    #[test]
    fn add_shape_is_undoable() {
        let mut ed = Editor::default();
        let id = ed.add_shape(ShapeKind::Ellipse, Point::new(10.0, 10.0));
        assert_eq!(ed.selection(), &[id]);
        assert_eq!(ed.page().shapes.len(), 1);
        assert!(ed.undo());
        assert!(ed.page().shapes.is_empty());
        assert!(ed.selection().is_empty(), "selection is cleaned after undo");
        assert!(ed.redo());
        assert_eq!(ed.page().shapes.len(), 1);
        assert_eq!(ed.page().shapes[0].id, id);
    }

    #[test]
    fn snapped_add_puts_top_left_on_grid() {
        let mut ed = Editor::default();
        let id = ed.add_shape_snapped(ShapeKind::Rectangle, Point::new(103.0, 97.0), 10.0);
        let s = ed.page().shape(id).unwrap();
        let tl = s.center - s.size * 0.5;
        assert_eq!(tl, Point::new(40.0, 60.0));
    }

    #[test]
    fn delete_then_undo_restores_connections() {
        let (mut ed, ids) = editor_with_rects(2);
        let c = ed.add_connector(
            Endpoint::Attached { shape: ids[0], point: 1 },
            Endpoint::Attached { shape: ids[1], point: 3 },
            Routing::Orthogonal,
        );
        ed.set_selection(vec![ids[1]]);
        ed.delete_selection();
        assert!(matches!(ed.page().connector(c).unwrap().end, Endpoint::Free { .. }));
        ed.undo();
        assert_eq!(ed.page().connector(c).unwrap().end, Endpoint::Attached { shape: ids[1], point: 3 });
    }

    #[test]
    fn drag_is_a_single_undo_step() {
        let (mut ed, ids) = editor_with_rects(1);
        let before = ed.page().shape(ids[0]).unwrap().center;
        ed.checkpoint();
        for _ in 0..10 {
            ed.translate_live(&ids, Vec2::new(5.0, 0.0));
        }
        assert_eq!(ed.page().shape(ids[0]).unwrap().center, before + Vec2::new(50.0, 0.0));
        ed.undo();
        assert_eq!(ed.page().shape(ids[0]).unwrap().center, before);
    }

    #[test]
    fn style_edits_merge_per_tag() {
        let (mut ed, _) = editor_with_rects(2);
        ed.select_all();
        let steps = ed.history.undo_len();
        for w in 1..5 {
            ed.edit_selected_styles("width", |s| s.stroke_width = w as f32);
        }
        assert_eq!(ed.history.undo_len(), steps + 1);
        assert!(ed.page().shapes.iter().all(|s| s.style.stroke_width == 4.0));
        ed.undo();
        assert!(ed.page().shapes.iter().all(|s| s.style.stroke_width == 1.5));
    }

    #[test]
    fn selection_ops() {
        let (mut ed, ids) = editor_with_rects(3);
        ed.select(ids[0], false);
        ed.select(ids[1], true);
        assert_eq!(ed.selection(), &[ids[0], ids[1]]);
        ed.select(ids[0], true);
        assert_eq!(ed.selection(), &[ids[1]]);
        ed.select_in_rect(Rect::from_min_max(Point::new(0.0, 0.0), Point::new(400.0, 300.0)), false);
        assert_eq!(ed.selection(), &[ids[0], ids[1]]);
        ed.select_all();
        assert_eq!(ed.selection().len(), 3);
    }

    #[test]
    fn hit_test_prefers_topmost_and_connectors() {
        let mut ed = Editor::default();
        let a = ed.add_shape(ShapeKind::Rectangle, Point::new(0.0, 0.0));
        let b = ed.add_shape(ShapeKind::Rectangle, Point::new(20.0, 0.0));
        assert_eq!(ed.hit_test(Point::new(10.0, 0.0), 3.0), Some(Hit::Shape(b)));
        assert_eq!(ed.hit_test(Point::new(-50.0, 0.0), 3.0), Some(Hit::Shape(a)));
        let c = ed.add_connector(
            Endpoint::Free { at: Point::new(-100.0, 10.0) },
            Endpoint::Free { at: Point::new(100.0, 10.0) },
            Routing::Straight,
        );
        assert_eq!(ed.hit_test(Point::new(10.0, 12.0), 3.0), Some(Hit::Connector(c)));
        assert_eq!(ed.hit_test(Point::new(500.0, 500.0), 3.0), None);
    }

    #[test]
    fn nearest_connection_point_finds_closest() {
        let (ed, ids) = editor_with_rects(2);
        // Right edge midpoint of the first rect is (160, 100).
        let hit = ed.nearest_connection_point(Point::new(163.0, 102.0), 10.0, None).unwrap();
        assert_eq!((hit.0, hit.1), (ids[0], 1));
        assert!(ed.nearest_connection_point(Point::new(163.0, 102.0), 10.0, Some(ids[0])).is_none());
    }

    #[test]
    fn align_left_and_bottom() {
        let mut ed = Editor::default();
        let a = ed.add_shape(ShapeKind::Rectangle, Point::new(100.0, 100.0));
        let b = ed.add_shape(ShapeKind::Rectangle, Point::new(300.0, 250.0));
        ed.set_selection(vec![a, b]);
        assert!(ed.align(Align::Left));
        let (sa, sb) = (ed.page().shape(a).unwrap().bounds(), ed.page().shape(b).unwrap().bounds());
        assert_eq!(sa.min.x, sb.min.x);
        assert!(ed.align(Align::Bottom));
        let (sa, sb) = (ed.page().shape(a).unwrap().bounds(), ed.page().shape(b).unwrap().bounds());
        assert_eq!(sa.max.y, sb.max.y);
        ed.set_selection(vec![a]);
        assert!(!ed.align(Align::Top), "needs two shapes");
    }

    #[test]
    fn distribute_horizontal_equal_gaps() {
        let mut ed = Editor::default();
        let a = ed.add_shape(ShapeKind::Rectangle, Point::new(0.0, 0.0));
        let b = ed.add_shape(ShapeKind::Rectangle, Point::new(150.0, 40.0));
        let c = ed.add_shape(ShapeKind::Rectangle, Point::new(600.0, 0.0));
        ed.set_selection(vec![c, a, b]);
        assert!(ed.distribute(Axis::Horizontal));
        let r: Vec<Rect> = [a, b, c].iter().map(|id| ed.page().shape(*id).unwrap().bounds()).collect();
        let g1 = r[1].min.x - r[0].max.x;
        let g2 = r[2].min.x - r[1].max.x;
        assert!((g1 - g2).abs() < 0.01, "gaps {g1} vs {g2}");
        assert_eq!(r[0].min.x, -60.0, "outermost shapes stay put");
        assert_eq!(r[2].max.x, 660.0);
    }

    #[test]
    fn copy_paste_remaps_ids_and_offsets() {
        let (mut ed, ids) = editor_with_rects(3);
        let c1 = ed.add_connector(
            Endpoint::Attached { shape: ids[0], point: 1 },
            Endpoint::Attached { shape: ids[1], point: 3 },
            Routing::Straight,
        );
        let c2 = ed.add_connector(
            Endpoint::Attached { shape: ids[1], point: 1 },
            Endpoint::Attached { shape: ids[2], point: 3 },
            Routing::Straight,
        );
        ed.set_selection(vec![ids[0], ids[1], c1, c2]);
        ed.copy().unwrap();
        assert!(ed.paste());
        let page = ed.page();
        assert_eq!(page.shapes.len(), 5);
        assert_eq!(page.connectors.len(), 4);
        let sel = ed.selection().to_vec();
        assert_eq!(sel.len(), 4);
        let new_shapes: Vec<&Shape> = sel.iter().filter_map(|id| page.shape(*id)).collect();
        assert_eq!(new_shapes[0].center, Point::new(120.0, 120.0));
        let new_conns: Vec<&Connector> = sel.iter().filter_map(|id| page.connector(*id)).collect();
        // c1 copy is glued to the copies of shapes 0 and 1.
        assert_eq!(new_conns[0].start.attached_shape(), Some(new_shapes[0].id));
        assert_eq!(new_conns[0].end.attached_shape(), Some(new_shapes[1].id));
        // c2's end was glued to a shape not copied, so it became free.
        assert!(matches!(new_conns[1].end, Endpoint::Free { .. }));
        // A second paste cascades further.
        ed.paste();
        let s = ed.page().shape(ed.selection()[0]).unwrap();
        assert_eq!(s.center, Point::new(140.0, 140.0));
    }

    #[test]
    fn clipboard_text_round_trip() {
        let (mut ed, _) = editor_with_rects(1);
        ed.select_all();
        let clip = ed.copy().unwrap();
        let text = clip.to_text();
        assert_eq!(Clipboard::from_text(&text), Some(clip));
        assert_eq!(Clipboard::from_text("hello"), None);
    }

    #[test]
    fn cut_and_duplicate() {
        let (mut ed, ids) = editor_with_rects(2);
        ed.set_selection(vec![ids[0]]);
        ed.cut();
        assert_eq!(ed.page().shapes.len(), 1);
        ed.paste();
        assert_eq!(ed.page().shapes.len(), 2);
        ed.duplicate();
        assert_eq!(ed.page().shapes.len(), 3);
    }

    #[test]
    fn pages_add_rename_duplicate_remove_and_undo() {
        let (mut ed, _) = editor_with_rects(1);
        assert_eq!(ed.add_page(), 1);
        assert_eq!(ed.page().name, "Page-2");
        assert!(ed.page().is_empty());
        ed.rename_page(1, "Control loop");
        assert_eq!(ed.doc.pages[1].name, "Control loop");
        ed.duplicate_page(0);
        assert_eq!(ed.doc.pages.len(), 3);
        assert_eq!(ed.page_index(), 1);
        assert_eq!(ed.page().shapes.len(), 1);
        assert_ne!(ed.page().shapes[0].id, ed.doc.pages[0].shapes[0].id, "fresh ids");
        ed.move_page(1, 1);
        assert_eq!(ed.page_index(), 2);
        assert!(ed.remove_page(2));
        assert_eq!(ed.doc.pages.len(), 2);
        assert!(ed.remove_page(0));
        assert!(!ed.remove_page(0), "last page stays");
        while ed.undo() {}
        assert_eq!(ed.doc.pages.len(), 1);
        assert!(ed.page().shapes.is_empty());
    }

    #[test]
    fn rotate_and_geometry() {
        let (mut ed, ids) = editor_with_rects(1);
        ed.select_all();
        ed.rotate_selection(90.0);
        ed.rotate_selection(-180.0);
        assert_eq!(ed.page().shape(ids[0]).unwrap().rotation, 270.0);
        ed.set_geometry("geom", ids[0], Point::new(5.0, 5.0), Vec2::new(1.0, 300.0), 45.0);
        let s = ed.page().shape(ids[0]).unwrap();
        assert_eq!(s.size, Vec2::new(MIN_SHAPE_SIZE, 300.0));
        assert_eq!(s.rotation, 45.0);
    }

    #[test]
    fn z_order() {
        let (mut ed, ids) = editor_with_rects(3);
        ed.set_selection(vec![ids[0]]);
        ed.bring_to_front();
        assert_eq!(ed.page().shapes.last().unwrap().id, ids[0]);
        ed.set_selection(vec![ids[2]]);
        ed.send_to_back();
        assert_eq!(ed.page().shapes[0].id, ids[2]);
    }

    #[test]
    fn text_edit_undo() {
        let (mut ed, ids) = editor_with_rects(1);
        let steps = ed.history.undo_len();
        ed.set_text(ids[0], "Pump P-101");
        ed.set_text(ids[0], "Pump P-101"); // no change -> no step
        assert_eq!(ed.history.undo_len(), steps + 1);
        ed.undo();
        assert_eq!(ed.page().shape(ids[0]).unwrap().text, "");
    }

    #[test]
    fn template_shapes_and_presets() {
        let mut ed = Editor::default();
        let mut t = Shape::new(ItemId(999), ShapeKind::Stencil("pid/x".into()), Point::ZERO);
        t.size = Vec2::new(40.0, 20.0);
        t.ports = vec![Point::new(-0.5, 0.0), Point::new(0.5, 0.0)];
        let a = ed.add_shape_template(&t, Point::new(103.0, 52.0), 10.0);
        let s = ed.page().shape(a).unwrap();
        assert_ne!(a, ItemId(999));
        assert_eq!(s.center - s.size * 0.5, Point::new(80.0, 40.0));
        assert_eq!(s.ports.len(), 2);
        let b = ed.add_shape_template(&t, Point::new(300.0, 52.0), 0.0);
        let c = ed.add_connector_with(
            Endpoint::Attached { shape: a, point: 1 },
            Endpoint::Attached { shape: b, point: 0 },
            Routing::Orthogonal,
            Some(ConnectorPreset::Signal),
        );
        assert_eq!(ed.page().connector(c).unwrap().style.line_style, LineStyle::Dashed);
        ed.apply_preset_to_selection(ConnectorPreset::Electrical);
        assert_eq!(ed.page().connector(c).unwrap().style.line_style, LineStyle::Electrical);
        ed.undo();
        assert_eq!(ed.page().connector(c).unwrap().style.line_style, LineStyle::Dashed);
    }

    #[test]
    fn load_resets_state() {
        let (mut ed, _) = editor_with_rects(2);
        ed.select_all();
        ed.load(Document::new());
        assert!(!ed.history.can_undo());
        assert!(ed.selection().is_empty());
        assert!(!ed.dirty);
    }

    #[test]
    fn guides_can_be_added_moved_and_removed() {
        let mut ed = Editor::default();
        let g = ed.add_guide(Guide { vertical: true, pos: 120.0 });
        assert_eq!(ed.page().guides[g].pos, 120.0);
        ed.move_guide(g, 150.0);
        assert_eq!(ed.page().guides[0].pos, 150.0);
        ed.remove_guide(g);
        assert!(ed.page().guides.is_empty());
        assert!(ed.undo(), "removing a guide is undoable");
        assert_eq!(ed.page().guides.len(), 1);
    }

    #[test]
    fn page_setup_changes_are_undoable() {
        let mut ed = Editor::default();
        let a4 = ed.page().setup.width_mm;
        let mut s = ed.page().setup.clone();
        s.set_paper("A3");
        ed.set_page_setup(s, "page setup");
        assert!(ed.page().setup.width_mm > a4);
        assert!(ed.undo(), "a page setup change is undoable");
        assert_eq!(ed.page().setup.width_mm, a4);
    }

    #[test]
    fn only_background_pages_can_be_a_background() {
        let mut ed = Editor::default();
        let bg = ed.add_background_page();
        let bg_uid = ed.doc.pages[bg].uid;
        assert!(ed.doc.pages[bg].is_background);
        ed.set_page(0);
        ed.set_page_background(Some(bg_uid));
        assert_eq!(ed.page().background, Some(bg_uid));
        // A foreground page is refused.
        let fg_uid = ed.doc.pages[0].uid;
        ed.set_page_background(Some(fg_uid));
        assert_eq!(ed.page().background, None);
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use crate::flowsheet::{ResultStatus, StreamResult};
    use crate::process::{PortInfo, UnitOp, UnitOpKind};

    /// Two blocks: A has an outlet (point 0, right) and an inlet (point 1,
    /// left); B the same.
    fn two_blocks() -> (Editor, ItemId, ItemId) {
        let mut ed = Editor::default();
        let mut ids = Vec::new();
        for x in [100.0, 400.0] {
            let id = ed.add_shape(ShapeKind::Rectangle, Point::new(x, 100.0));
            let s = ed.page_mut_live().shape_mut(id).unwrap();
            s.ports = vec![Point::new(0.5, 0.0), Point::new(-0.5, 0.0)];
            s.port_info = vec![PortInfo::material_out("out", "Out"), PortInfo::material_in("in", "In")];
            s.unit_op = Some(UnitOp::new(UnitOpKind::Generic));
            ids.push(id);
        }
        (ed, ids[0], ids[1])
    }

    fn at(shape: ItemId, point: usize) -> Endpoint {
        Endpoint::Attached { shape, point }
    }

    #[test]
    fn add_stream_names_it_and_enforces_the_port_rules() {
        let (mut ed, a, b) = two_blocks();
        let id = ed.add_stream(at(a, 0), at(b, 1), Routing::Orthogonal, StreamRole::Material).unwrap();
        let st = ed.page().connector(id).unwrap().stream.clone().unwrap();
        assert_eq!((st.role, st.name.as_str()), (StreamRole::Material, "1"));
        // Second stream: next free name.
        let id2 = ed.add_stream(at(b, 0), at(a, 1), Routing::Orthogonal, StreamRole::Material).unwrap();
        assert_eq!(ed.page().connector(id2).unwrap().stream.as_ref().unwrap().name, "2");
        // Wrong direction: outlet at the end, or inlet at the start.
        let before = ed.page().connectors.len();
        let e = ed.add_stream(at(a, 0), at(b, 0), Routing::Orthogonal, StreamRole::Material).unwrap_err();
        assert!(e.contains("cannot end at an outlet"), "{e}");
        let e = ed.add_stream(at(a, 1), at(b, 1), Routing::Orthogonal, StreamRole::Material).unwrap_err();
        assert!(e.contains("cannot start at an inlet"), "{e}");
        // Wrong kind: an energy stream into a material port.
        let e = ed.add_stream(at(a, 0), at(b, 1), Routing::Orthogonal, StreamRole::Energy).unwrap_err();
        assert!(e.contains("material port does not accept"), "{e}");
        assert_eq!(ed.page().connectors.len(), before, "a refused stream adds nothing and costs no undo step");
        // Free ends and whole-shape glue are fine; a plain line has no stream and no rules.
        assert!(ed.add_stream(Endpoint::Free { at: Point::ZERO }, Endpoint::Dynamic { shape: b }, Routing::Straight, StreamRole::Material).is_ok());
        let line = ed.add_stream(at(a, 1), at(b, 0), Routing::Straight, StreamRole::Line).unwrap();
        assert!(ed.page().connector(line).unwrap().stream.is_none());
    }

    #[test]
    fn dragging_a_stream_end_onto_a_wrong_port_is_refused() {
        let (mut ed, a, b) = two_blocks();
        let id = ed.add_stream(at(a, 0), at(b, 1), Routing::Orthogonal, StreamRole::Material).unwrap();
        let err = ed.try_set_endpoint_live(id, End::End, at(b, 0)).unwrap_err();
        assert!(err.contains("outlet"));
        assert_eq!(ed.page().connector(id).unwrap().end, at(b, 1), "the end stays where it was");
        // A good target works.
        ed.add_shape(ShapeKind::Rectangle, Point::new(700.0, 100.0));
        assert!(ed.try_set_endpoint_live(id, End::End, Endpoint::Free { at: Point::new(1.0, 1.0) }).is_ok());
        // A plain line may go anywhere.
        let line = ed.add_connector(at(a, 0), at(b, 1), Routing::Straight);
        assert!(ed.try_set_endpoint_live(line, End::End, at(b, 0)).is_ok());
    }

    #[test]
    fn set_stream_checks_names_ports_and_is_undoable() {
        let (mut ed, a, b) = two_blocks();
        let s1 = ed.add_stream(at(a, 0), at(b, 1), Routing::Orthogonal, StreamRole::Material).unwrap();
        let s2 = ed.add_stream(at(b, 0), at(a, 1), Routing::Orthogonal, StreamRole::Material).unwrap();
        // Rename; a duplicate or empty name is refused.
        assert!(ed.set_stream(s1, Some(Stream::new(StreamRole::Material, "feed"))).is_ok());
        assert!(ed.set_stream(s2, Some(Stream::new(StreamRole::Material, "feed"))).unwrap_err().contains("already used"));
        assert!(ed.set_stream(s2, Some(Stream::new(StreamRole::Material, " "))).unwrap_err().contains("needs a name"));
        // Keeping its own name is fine.
        assert!(ed.set_stream(s1, Some(Stream::new(StreamRole::Material, "feed"))).is_ok());
        // A role that does not fit the ports it is glued to is refused.
        assert!(ed.set_stream(s1, Some(Stream::new(StreamRole::Signal, "feed"))).unwrap_err().contains("does not accept"));
        // Undo restores the old name; None turns it into a plain line.
        assert!(ed.undo());
        assert_eq!(ed.page().connector(s1).unwrap().stream.as_ref().unwrap().name, "1");
        assert!(ed.set_stream(s1, None).is_ok());
        assert_eq!(ed.page().connector(s1).unwrap().stream_role(), StreamRole::Line);
        assert!(ed.set_stream(ItemId(999), None).is_err());
        // The freed name is available again.
        assert_eq!(ed.doc.next_stream_name(), "1");
    }

    #[test]
    fn applying_and_clearing_results_are_undo_steps() {
        let (mut ed, a, b) = two_blocks();
        let s1 = ed.add_stream(at(a, 0), at(b, 1), Routing::Orthogonal, StreamRole::Material).unwrap();
        let mut r = ResultsFile::new(ResultStatus::Converged);
        r.streams.insert(crate::flowsheet::id_text(s1), StreamResult { t: Some(300.0), ..Default::default() });
        let report = ed.apply_results(&r);
        assert_eq!(report.streams, 1);
        assert_eq!(ed.doc.stream_result(s1).unwrap().t, Some(300.0));
        assert!(!ed.doc.results_stale);
        // Editing after solve marks results stale
        ed.set_text(a, "Feed-A");
        assert!(ed.doc.results_stale);
        // Undo the edit first, then clear_results (which is not an undo step)
        assert!(ed.undo());
        assert!(ed.clear_results());
        assert!(ed.doc.results.is_none());
        assert!(!ed.doc.results_stale);
        assert!(!ed.clear_results(), "nothing left to clear");
        // Undo now reverts apply_results, not clear_results
        assert!(ed.undo());
        assert!(ed.doc.results.is_none());
    }

    #[test]
    fn r11_default_tags_rename_propagation_and_drop_split() {
        use crate::process::{UnitOp, UnitOpKind};
        let (mut ed, a, b) = two_blocks();
        assert_eq!(ed.doc.next_block_tag(UnitOpKind::Pump), "P-101");
        assert_eq!(ed.doc.next_block_tag(UnitOpKind::Compressor), "K-101");
        assert_eq!(ed.doc.next_block_tag(UnitOpKind::Heater), "E-101");
        assert_eq!(ed.doc.next_block_tag(UnitOpKind::Flash), "V-101");
        assert_eq!(ed.doc.next_block_tag(UnitOpKind::Column), "T-101");
        assert_eq!(ed.doc.next_stream_name_for(StreamRole::Energy), "Q-1");

        let s1 = ed.add_stream(at(a, 0), at(b, 1), Routing::Orthogonal, StreamRole::Material).unwrap();
        assert_eq!(ed.page().connector(s1).unwrap().stream.as_ref().unwrap().name, "1");

        // Drop a pump onto stream s1 -> splits into 1 -> P-101 -> 2
        let mut pump = Shape::new(ItemId(0), ShapeKind::Rectangle, Point::new(0.0, 0.0));
        pump.unit_op = Some(UnitOp::new(UnitOpKind::Pump));
        pump.port_info = vec![PortInfo::material_in("in", "In"), PortInfo::material_out("out", "Out")];
        let pid = ed.split_stream_with_block(s1, &pump, Point::new(100.0, 0.0), 0.0).unwrap();
        assert_eq!(ed.page().shape(pid).unwrap().tag(), "P-101");
        assert_eq!(ed.page().connectors.len(), 2);
        assert_eq!(ed.page().connector(s1).unwrap().end, Endpoint::Attached { shape: pid, point: 0 });
        assert_eq!(ed.page().connectors[1].start, Endpoint::Attached { shape: pid, point: 1 });
        assert_eq!(ed.page().connectors[1].end, at(b, 1));

        // Single undo restores the unsplit stream
        assert!(ed.undo());
        assert_eq!(ed.page().connectors.len(), 1);
        assert_eq!(ed.page().connector(s1).unwrap().end, at(b, 1));

        // Unique rename validation + propagation
        assert!(ed.rename_object(s1, "Bad!Name").is_err());
        let note_id = ed.add_shape(ShapeKind::TextBox, Point::new(0.0, 50.0));
        ed.set_text(note_id, "T=!1!T");
        let n = ed.rename_object(s1, "Feed1").unwrap();
        assert_eq!(n, 1);
        assert_eq!(ed.page().connector(s1).unwrap().stream.as_ref().unwrap().name, "Feed1");
        assert_eq!(ed.page().shape(note_id).unwrap().text, "T=!Feed1!T");
        assert!(ed.undo());
        assert_eq!(ed.page().connector(s1).unwrap().stream.as_ref().unwrap().name, "1");
    }

    #[test]
    fn r24_new_blocks_separator_adiabatic_pump_gets_q_stream_and_set_units() {
        use crate::stencil::StencilLibrary;
        use crate::process::StreamRole;
        let lib = StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library;
        let mut ed = Editor::default();
        ed.doc.unit_set = crate::contract::UnitSetName::FieldDefault;
        // V-101: adiabatic, DOF 0 as dropped, Tag mirrors the canvas tag
        let tpl = lib.get("blk/separator_2phase_vertical").unwrap().make_shape(ItemId(0), Point::ZERO);
        let v = ed.add_shape_template(&tpl, Point::new(300.0, 300.0), 0.0);
        let s = ed.page().shape(v).unwrap();
        let op = s.unit_op.as_ref().unwrap();
        assert_eq!(s.tag(), "V-101");
        assert_eq!(s.data_value("Tag"), Some("V-101"));
        assert!(op.is_specified("duty") && op.is_specified("pressure_drop"), "{:?}", op.params);
        for alts in op.kind.required_specs() {
            assert_eq!(alts.iter().filter(|a| op.is_specified(a)).count(), 1, "one spec per requirement: {alts:?}");
        }
        // typing T replaces the duty
        let mut op2 = op.clone();
        assert_eq!(op2.set_spec("temperature", "40", "\u{b0}C"), vec!["duty".to_string()]);
        assert!(!op2.is_specified("duty") && op2.is_specified("temperature"));
        // P-101: parameter units follow the set, Q-P101 comes with it
        let tpl = lib.get("blk/pump").unwrap().make_shape(ItemId(0), Point::ZERO);
        let p = ed.add_shape_template(&tpl, Point::new(100.0, 300.0), 0.0);
        let op = ed.page().shape(p).unwrap().unit_op.clone().unwrap();
        assert_eq!(op.param("outlet_pressure").unwrap().unit, "kg/cm\u{b2}(g)");
        assert_eq!(op.param("power").unwrap().unit, "kW");
        let q: Vec<_> = ed.page().connectors.iter().filter(|c| c.stream.as_ref().is_some_and(|st| st.role == StreamRole::Energy)).collect();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].stream.as_ref().unwrap().name, "Q-P101");
        assert!(q[0].end.attached_shape() == Some(p) || q[0].start.attached_shape() == Some(p));
        // a second pump gets Q-P102 (its own tag); the separator got none
        let p2 = ed.add_shape_template(&tpl, Point::new(100.0, 500.0), 0.0);
        assert_eq!(ed.page().shape(p2).unwrap().tag(), "P-102");
        assert!(ed.page().connectors.iter().any(|c| c.stream.as_ref().is_some_and(|st| st.name == "Q-P102")));
        assert!(!ed.page().connectors.iter().any(|c| c.start.attached_shape() == Some(v) || c.end.attached_shape() == Some(v)));
        // moving the pump takes the free end of Q-P101 along
        let q_id = ed.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|st| st.name == "Q-P101")).unwrap().id;
        let free_at = |ed: &Editor| ed.page().connector(q_id).and_then(|c| [&c.start, &c.end].into_iter().find_map(|e| if let Endpoint::Free { at } = e { Some(*at) } else { None })).unwrap();
        let before = free_at(&ed);
        ed.set_selection(vec![p]);
        ed.nudge_selection(Vec2::new(30.0, 0.0));
        assert!((free_at(&ed).x - before.x - 30.0).abs() < 1e-3);
        // changing the set converts inputs: 24.4597 kg/cm²(g) -> 25 bar(a)
        ed.edit_process_shape(p, "t", |sh| sh.unit_op.as_mut().unwrap().set("outlet_pressure", "24.4597", "kg/cm\u{b2}(g)"));
        ed.set_unit_set(crate::contract::UnitSetName::Metric);
        let op = ed.page().shape(p).unwrap().unit_op.clone().unwrap();
        let q = op.param("outlet_pressure").unwrap();
        assert_eq!(q.unit, "bar(a)");
        assert!((q.number().unwrap() - 25.0).abs() < 1e-4, "{q:?}");
    }
}
