//! The ribbon: a plain-text tab strip (FILE opens the backstage), then a white
//! body with grouped large/small icon buttons, menu buttons with chevrons,
//! dialog launchers, galleries with live preview, contextual tool tabs and
//! KeyTips. All icons are FlowDraft's own line glyphs (see `icons.rs`).

use super::app::DiagramApp;
use super::backstage::Backstage;
use super::commands::{Command, Pane, Tool};
use super::risol_icons::RisolIcon;
use super::icons::{self, Icon, INK};
use super::looks::{tint, StylePreview, PALETTE, QUICK_STYLES, THEMES, VARIANTS};
use super::panels::remember;
use super::theme::{font_names, to_c32, ACCENT, CAPTION, HAIRLINE, RIBBON_BG, STRIP};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, Response, RichText, Sense, Stroke, Ui};
use flowdraft::editor::{Align, Axis};
use flowdraft::flowsheet::TagField;
use flowdraft::process::StreamRole;
use flowdraft::model::{Color, ConnectorPreset, HAlign, ItemRef, LineJumps, LineStyle, Orientation, Routing, ShapeKind, Style, VAlign, PAPER_SIZES};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RibbonTab {
    Home,
    Insert,
    Design,
    Process,
    Review,
    View,
    PictureTools,
    ContainerTools,
}

impl RibbonTab {
    pub const ALL: [RibbonTab; 6] = [RibbonTab::Home, RibbonTab::Insert, RibbonTab::Design, RibbonTab::Process, RibbonTab::Review, RibbonTab::View];

    pub fn label(&self) -> &'static str {
        match self {
            RibbonTab::Home => "Home",
            RibbonTab::Insert => "Insert",
            RibbonTab::Design => "Design",
            RibbonTab::Process => "Process",
            RibbonTab::Review => "Review",
            RibbonTab::View => "View",
            RibbonTab::PictureTools => "Picture Tools",
            RibbonTab::ContainerTools => "Container Tools",
        }
    }

    /// KeyTip shown on the tab while Alt is held.
    pub fn keytip(&self) -> &'static str {
        match self {
            RibbonTab::Home => "H",
            RibbonTab::Insert => "N",
            RibbonTab::Design => "G",
            RibbonTab::Process => "P",
            RibbonTab::Review => "R",
            RibbonTab::View => "W",
            RibbonTab::PictureTools => "JP",
            RibbonTab::ContainerTools => "JC",
        }
    }
}

/// Tab strip and ribbon body heights (doc §2).
pub const TAB_H: f32 = 24.0;
pub const BODY_H: f32 = 94.0;

fn label_font() -> FontId {
    FontId::proportional(11.5)
}

fn text_w(ui: &Ui, t: &str) -> f32 {
    ui.fonts(|f| f.layout_no_wrap(t.to_string(), label_font(), INK).size().x)
}

fn paint_bg(ui: &Ui, rect: Rect, resp: &Response, on: bool, enabled: bool) {
    if !enabled {
        return;
    }
    let fill = if on {
        Color32::from_rgb(200, 220, 242)
    } else if resp.hovered() {
        Color32::from_rgb(225, 236, 249)
    } else {
        return;
    };
    ui.painter().rect_filled(rect, 2.0, fill);
    if on {
        ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, Color32::from_rgb(150, 182, 222)), egui::StrokeKind::Inside);
    }
}

fn ink(enabled: bool) -> Color32 {
    if enabled {
        INK
    } else {
        Color32::from_gray(175)
    }
}

/// Large button: 32 px icon over one or two label lines (64 px + padding).
#[allow(clippy::too_many_arguments)]
fn large(ui: &mut Ui, key: &str, icon: Icon, label: &str, enabled: bool, on: bool, chevron: bool, tip: &str) -> Response {
    let lines: Vec<&str> = label.split('\n').collect();
    let w = lines.iter().map(|l| text_w(ui, l)).fold(0.0, f32::max).max(32.0) + 10.0;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 68.0), sense);
    remember(ui.ctx(), &format!("rb:{key}"), rect);
    paint_bg(ui, rect, &resp, on, enabled);
    let p = ui.painter();
    icons::draw(p, icon, Rect::from_center_size(pos2(rect.center().x, rect.top() + 19.0), vec2(32.0, 32.0)), ink(enabled));
    for (i, l) in lines.iter().enumerate() {
        p.text(pos2(rect.center().x, rect.top() + 44.0 + i as f32 * 12.5), Align2::CENTER_CENTER, *l, label_font(), ink(enabled));
    }
    if chevron {
        if lines.len() >= 2 {
            // R31: two-line labels keep the chevron beside the last line, inside the button
            let last = lines.len() - 1;
            let x = rect.center().x + text_w(ui, lines[last]) * 0.5 + 6.0;
            icons::chevron(p, pos2(x, rect.top() + 44.0 + last as f32 * 12.5 + 1.0), 6.0, ink(enabled));
        } else {
            let y = rect.top() + 44.0 + lines.len() as f32 * 12.5 - 2.0;
            icons::chevron(p, pos2(rect.center().x, y), 7.0, ink(enabled));
        }
    }
    resp.on_hover_text(tip)
}

/// Small button: 16 px icon then the label (22 px tall). `label` may be empty.
#[allow(clippy::too_many_arguments)]
fn small(ui: &mut Ui, key: &str, icon: Icon, label: &str, enabled: bool, on: bool, chevron: bool, tip: &str) -> Response {
    let tw = if label.is_empty() { 0.0 } else { text_w(ui, label) + 5.0 };
    let w = 24.0 + tw + if chevron { 10.0 } else { 0.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), sense);
    remember(ui.ctx(), &format!("rb:{key}"), rect);
    paint_bg(ui, rect, &resp, on, enabled);
    let p = ui.painter();
    icons::draw(p, icon, Rect::from_min_size(rect.min + vec2(4.0, 3.0), vec2(16.0, 16.0)), ink(enabled));
    if !label.is_empty() {
        p.text(pos2(rect.left() + 24.0, rect.center().y), Align2::LEFT_CENTER, label, label_font(), ink(enabled));
    }
    if chevron {
        icons::chevron(p, pos2(rect.right() - 6.0, rect.center().y + 1.0), 6.0, ink(enabled));
    }
    resp.on_hover_text(tip)
}

/// A letter toggle (B / I / U).
fn letter(ui: &mut Ui, key: &str, text: RichText, enabled: bool, on: bool, tip: &str) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), sense);
    remember(ui.ctx(), &format!("rb:{key}"), rect);
    paint_bg(ui, rect, &resp, on, enabled);
    let g = egui::WidgetText::from(text.color(ink(enabled))).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button);
    ui.painter().galley(rect.center() - g.size() * 0.5, g, ink(enabled));
    resp.on_hover_text(tip)
}

/// A menu button: shows `add` in a popup below `resp` after a click.
fn with_menu(ui: &mut Ui, resp: &Response, key: &str, add: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(("ribbon-menu", key));
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    egui::popup_below_widget(ui, id, resp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(180.0);
        add(ui);
    });
}

/// A menu entry remembered for the self-test as `key`.
fn entry(ui: &mut Ui, key: &str, enabled: bool, text: &str, shortcut: &str) -> bool {
    let r = ui.add_enabled(enabled, egui::Button::new(text).shortcut_text(shortcut));
    remember(ui.ctx(), key, r.rect);
    r.clicked()
}

/// One labelled group: the controls, the caption centred at the bottom in
/// grey, an optional dialog launcher, and a hairline separator after it.
/// Returns true when the launcher was clicked.
fn group(ui: &mut Ui, caption: &str, launcher: bool, add: impl FnOnce(&mut Ui)) -> bool {
    let (index, collapse_from, tight) = FIT.with(|f| {
        let (i, from, tight) = f.get();
        f.set((i + 1, from, tight));
        (i, from, tight)
    });
    if index >= collapse_from {
        collapsed_group(ui, caption, add);
        return false;
    }
    let mut launched = false;
    let r = ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 1.0);
        ui.horizontal_top(|ui| {
            ui.set_min_height(68.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            add(ui);
        });
        let w = ui.min_rect().width().max(text_w(ui, caption) + if launcher { 24.0 } else { 8.0 });
        let (row, _) = ui.allocate_exact_size(vec2(w, 15.0), Sense::hover());
        let base = row.bottom() - 4.0;
        ui.painter().text(pos2(row.center().x, base), Align2::CENTER_BOTTOM, caption, FontId::proportional(11.0), CAPTION);
        if launcher {
            let lr = Rect::from_min_size(pos2(row.right() - 12.0, base - 11.0), vec2(12.0, 12.0));
            let resp = ui
                .interact(lr, ui.make_persistent_id(("launch", caption)), Sense::click())
                .on_hover_text(format!("More {caption} options"));
            remember(ui.ctx(), &format!("launch-{caption}"), lr);
            let c = if resp.hovered() { ACCENT } else { CAPTION };
            let s = Stroke::new(1.0, c);
            let p = ui.painter();
            // Corner bracket with a diagonal arrow (our own launcher glyph).
            p.line_segment([lr.left_top() + vec2(2.0, 2.0), lr.left_top() + vec2(2.0, 10.0)], s);
            p.line_segment([lr.left_top() + vec2(2.0, 2.0), lr.left_top() + vec2(10.0, 2.0)], s);
            p.line_segment([lr.left_top() + vec2(5.0, 5.0), lr.right_bottom() - vec2(2.0, 2.0)], s);
            p.line_segment([lr.right_bottom() - vec2(2.0, 6.0), lr.right_bottom() - vec2(2.0, 2.0)], s);
            p.line_segment([lr.right_bottom() - vec2(6.0, 2.0), lr.right_bottom() - vec2(2.0, 2.0)], s);
            launched = resp.clicked();
        }
    });
    let rr = r.response.rect;
    let gap = if tight { 5.0 } else { 10.0 };
    let x = rr.right() + gap * 0.5;
    ui.painter().line_segment([pos2(x, rr.top() + 6.0), pos2(x, rr.bottom() - 6.0)], Stroke::new(1.0, HAIRLINE));
    ui.add_space(gap);
    launched
}

thread_local! {
    /// R31 ribbon fit, for the tab being drawn: (next group index, first collapsed group, tight gaps).
    static FIT: std::cell::Cell<(usize, usize, bool)> = const { std::cell::Cell::new((0, usize::MAX, false)) };
}

/// R31: a group folded into one button (its caption and a chevron) when the window is too narrow for the whole
/// tab; a click shows the group's controls in a popup below it.
fn collapsed_group(ui: &mut Ui, caption: &str, add: impl FnOnce(&mut Ui)) {
    let r = ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 1.0);
        let resp = large(ui, &format!("group-{caption}"), Icon::Options, caption, true, false, true, &format!("{caption}: the window is too narrow to show this group, click for its commands"));
        let id = ui.make_persistent_id(("ribbon-group-popup", caption));
        if resp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        egui::popup_below_widget(ui, id, &resp, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.spacing_mut().item_spacing = vec2(2.0, 1.0);
            ui.horizontal_top(|ui| {
                ui.set_min_height(68.0);
                add(ui);
            });
        });
        ui.allocate_exact_size(vec2(resp.rect.width(), 15.0), Sense::hover());
    });
    let rr = r.response.rect;
    let x = rr.right() + 2.5;
    ui.painter().line_segment([pos2(x, rr.top() + 6.0), pos2(x, rr.bottom() - 6.0)], Stroke::new(1.0, HAIRLINE));
    ui.add_space(5.0);
}

/// A colour palette (10 colours in five tint rows). Hover previews, click commits.
fn palette(ui: &mut Ui, key: &str, none: Option<&str>, preview: &mut Option<StylePreview>, make: impl Fn(Color) -> StylePreview) -> Option<Color> {
    let mut chosen = None;
    if let Some(label) = none {
        let r = ui.button(label);
        if r.hovered() {
            *preview = Some(make(Color::TRANSPARENT));
        }
        if r.clicked() {
            chosen = Some(Color::TRANSPARENT);
        }
    }
    for row in 0..5 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (i, base) in PALETTE.iter().enumerate() {
                let c = match row {
                    0 => *base,
                    1 => tint(*base, 0.8),
                    2 => tint(*base, 0.5),
                    3 => tint(*base, -0.25),
                    _ => tint(*base, -0.5),
                };
                let (r, resp) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::click());
                remember(ui.ctx(), &format!("{key}-{row}-{i}"), r);
                ui.painter().rect_filled(r, 0.0, to_c32(c));
                ui.painter().rect_stroke(r, 0.0, Stroke::new(1.0, if resp.hovered() { ACCENT } else { HAIRLINE }), egui::StrokeKind::Inside);
                if resp.hovered() {
                    *preview = Some(make(c));
                }
                if resp.clicked() {
                    chosen = Some(c);
                }
            }
        });
    }
    chosen
}

/// A KeyTip badge centred on the bottom edge of `r`.
pub(super) fn keytip(ctx: &egui::Context, r: Rect, letters: &str) {
    let b = Rect::from_center_size(pos2(r.center().x, r.bottom() - 1.0), vec2(8.0 + letters.len() as f32 * 7.0, 15.0));
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("keytips")));
    p.rect_filled(b, 2.0, Color32::from_rgb(68, 68, 68));
    p.text(b.center(), Align2::CENTER_CENTER, letters, FontId::proportional(10.5), Color32::WHITE);
}

impl DiagramApp {
    /// Contextual tool tabs for the current selection.
    pub(super) fn contextual_tabs(&self) -> Vec<RibbonTab> {
        let page = self.editor.page();
        let kinds: Vec<&ShapeKind> = self.editor.selection().iter().filter_map(|id| page.shape(*id)).map(|s| &s.kind).collect();
        let mut out = Vec::new();
        if kinds.iter().any(|k| **k == ShapeKind::Picture) {
            out.push(RibbonTab::PictureTools);
        }
        if kinds.iter().any(|k| **k == ShapeKind::Container) {
            out.push(RibbonTab::ContainerTools);
        }
        out
    }

    /// Ribbon body visible (pinned open, or peeking while collapsed).
    pub(super) fn ribbon_open(&self) -> bool {
        !self.ribbon_collapsed || self.ribbon_peek
    }

    pub(super) fn ribbon(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        let ctx = ui.ctx().clone();
        let contextual = self.contextual_tabs();
        if matches!(self.ribbon_tab, RibbonTab::PictureTools | RibbonTab::ContainerTools) && !contextual.contains(&self.ribbon_tab) {
            self.ribbon_tab = RibbonTab::Home;
        }
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        // --- tab strip ---------------------------------------------------
        let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), TAB_H), Sense::hover());
        ui.painter().rect_filled(strip, 0.0, STRIP);
        ui.painter().line_segment([strip.left_bottom(), strip.right_bottom()], Stroke::new(1.0, HAIRLINE));
        let mut x = strip.left() + 2.0;
        // FILE: opens the backstage.
        let fw = text_w(ui, "FILE") + 26.0;
        let fr = Rect::from_min_size(pos2(x, strip.top()), vec2(fw, TAB_H));
        let fresp = ui.interact(fr, ui.make_persistent_id("tab-file"), Sense::click()).on_hover_text("Open, save, print, export (backstage)");
        remember(&ctx, "tab:File", fr);
        ui.painter().rect_filled(fr, 0.0, if fresp.hovered() { Color32::from_rgb(62, 109, 181) } else { ACCENT });
        ui.painter().text(fr.center(), Align2::CENTER_CENTER, "FILE", label_font(), Color32::WHITE);
        if fresp.clicked() {
            cmds.push(Command::OpenBackstage(Backstage::Info));
        }
        if self.keytips {
            keytip(&ctx, fr, "F");
        }
        x += fw + 2.0;
        let mut tabs: Vec<RibbonTab> = if self.risol {
            vec![RibbonTab::Process, RibbonTab::Home, RibbonTab::Insert, RibbonTab::Design, RibbonTab::Review, RibbonTab::View]
        } else {
            RibbonTab::ALL.to_vec()
        };
        tabs.extend(contextual.iter().copied());
        for tab in tabs {
            let is_risol_tab = self.risol && tab == RibbonTab::Process;
            let display_label = if is_risol_tab { "RiSol" } else { tab.label() };
            let tw = text_w(ui, display_label) + 22.0;
            let r = Rect::from_min_size(pos2(x, strip.top()), vec2(tw, TAB_H));
            let resp = ui.interact(r, ui.make_persistent_id(("tab", tab.label())), Sense::click());
            remember(&ctx, &format!("tab:{}", tab.label()), r);
            let active = self.ribbon_tab == tab && self.ribbon_open();
            let ctx_tab = matches!(tab, RibbonTab::PictureTools | RibbonTab::ContainerTools);
            let p = ui.painter();
            if is_risol_tab {
                // R31: solid green only while it is the active tab; otherwise a plain tab with green text
                if active {
                    p.rect_filled(r, 0.0, Color32::from_rgb(24, 96, 56));
                    p.line_segment([r.left_top(), r.right_top()], Stroke::new(2.0, Color32::from_rgb(108, 212, 146)));
                } else if resp.hovered() {
                    p.rect_filled(r.shrink2(vec2(0.0, 2.0)), 0.0, Color32::from_rgb(222, 240, 228));
                }
            } else {
                if active {
                    // White, merging into the ribbon body, with a 1 px accent line on top.
                    p.rect_filled(Rect::from_min_max(r.min, pos2(r.max.x, r.max.y + 1.0)), 0.0, RIBBON_BG);
                    p.line_segment([r.left_top(), r.left_bottom()], Stroke::new(1.0, HAIRLINE));
                    p.line_segment([r.right_top(), r.right_bottom()], Stroke::new(1.0, HAIRLINE));
                    p.line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, ACCENT));
                } else if resp.hovered() {
                    p.rect_filled(r.shrink2(vec2(0.0, 2.0)), 0.0, Color32::from_rgb(232, 232, 232));
                }
                if ctx_tab {
                    p.rect_filled(Rect::from_min_size(r.min, vec2(r.width(), 3.0)), 0.0, Color32::from_rgb(112, 173, 71));
                }
            }
            let color = if is_risol_tab && active {
                Color32::WHITE
            } else if is_risol_tab {
                Color32::from_rgb(24, 110, 60)
            } else if active || ctx_tab {
                ACCENT
            } else {
                Color32::from_rgb(68, 68, 68)
            };
            p.text(r.center(), Align2::CENTER_CENTER, display_label, label_font(), color);
            if self.keytips {
                keytip(&ctx, r, tab.keytip());
            }
            if resp.clicked() {
                self.ribbon_tab = tab;
                if self.ribbon_collapsed {
                    self.ribbon_peek = true;
                }
            }
            // Double-clicking a tab collapses / expands the ribbon (like Office).
            if resp.double_clicked() {
                self.ribbon_collapsed = !self.ribbon_collapsed;
                self.ribbon_peek = false;
            }
            x += tw + if is_risol_tab { 2.0 } else { 0.0 };
        }
        // Collapse (^) / pin (v) chevron at the right end of the strip.
        let cr = Rect::from_center_size(pos2(strip.right() - 14.0, strip.center().y), vec2(22.0, 20.0));
        let cresp = ui
            .interact(cr, ui.make_persistent_id("ribbon-collapse"), Sense::click())
            .on_hover_text(if self.ribbon_collapsed { "Pin the ribbon (Ctrl+F1)" } else { "Collapse the ribbon (Ctrl+F1)" });
        remember(&ctx, "rb:collapse", cr);
        if cresp.hovered() {
            ui.painter().rect_filled(cr, 2.0, Color32::from_rgb(225, 236, 249));
        }
        let c = cr.center();
        let s = Stroke::new(1.3, INK);
        if self.ribbon_collapsed {
            icons::chevron(ui.painter(), c, 8.0, INK);
        } else {
            ui.painter().line_segment([c + vec2(-4.0, 2.0), c + vec2(0.0, -2.0)], s);
            ui.painter().line_segment([c + vec2(0.0, -2.0), c + vec2(4.0, 2.0)], s);
        }
        if cresp.clicked() {
            self.ribbon_collapsed = !self.ribbon_collapsed;
            self.ribbon_peek = false;
        }
        if !self.ribbon_open() {
            return;
        }
        // --- body --------------------------------------------------------
        let (body, _) = ui.allocate_exact_size(vec2(ui.available_width(), BODY_H), Sense::hover());
        remember(&ctx, "ribbon-body", body);
        ui.painter().rect_filled(body, 0.0, RIBBON_BG);
        ui.painter().line_segment([body.left_bottom(), body.right_bottom()], Stroke::new(1.0, HAIRLINE));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body.shrink2(vec2(6.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Min)));
        child.spacing_mut().item_spacing = vec2(2.0, 1.0);
        // R31: fit the tab to the window - level 0 as designed, 1 with tight gaps, n >= 2 with the last n-1 groups folded
        child.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let avail = body.width() - 12.0;
        let tab_label = self.ribbon_tab.label();
        let fit_key = move |level: usize| egui::Id::new(("ribbon-fit-width", tab_label, level));
        let level_key = egui::Id::new(("ribbon-fit-level", self.ribbon_tab.label()));
        let count_key = egui::Id::new(("ribbon-fit-groups", self.ribbon_tab.label()));
        let level: usize = ctx.data(|d| d.get_temp(level_key)).unwrap_or(0);
        let groups: usize = ctx.data(|d| d.get_temp(count_key)).unwrap_or(0);
        let folded = level.saturating_sub(1);
        FIT.with(|f| f.set((0, if folded == 0 { usize::MAX } else { groups.saturating_sub(folded) }, level >= 1)));
        let out = egui::ScrollArea::horizontal()
            .id_salt(("ribbon-scroll", self.ribbon_tab.label()))
            .drag_to_scroll(false)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(&mut child, |ui| {
            ui.horizontal_top(|ui| match self.ribbon_tab {
                RibbonTab::Home => self.ribbon_home(ui, cmds),
                RibbonTab::Insert => self.ribbon_insert(ui, cmds),
                RibbonTab::Design => self.ribbon_design(ui, cmds),
                RibbonTab::Process => self.ribbon_process(ui, cmds),
                RibbonTab::Review => self.ribbon_review(ui, cmds),
                RibbonTab::View => self.ribbon_view(ui, cmds),
                RibbonTab::PictureTools => self.ribbon_picture(ui, cmds),
                RibbonTab::ContainerTools => self.ribbon_container(ui, cmds),
            });
        });
        let drawn = FIT.with(|f| f.get().0);
        FIT.with(|f| f.set((0, usize::MAX, false)));
        let width = out.content_size.x;
        ctx.data_mut(|d| {
            d.insert_temp(count_key, drawn);
            d.insert_temp(fit_key(level), width);
        });
        if std::env::var("FLOWDRAFT_FITLOG").is_ok() { eprintln!("fit {tab_label} level {level} width {width} avail {avail}"); }
        let wider: Option<f32> = if level > 0 { ctx.data(|d| d.get_temp(fit_key(level - 1))) } else { None };
        if width > avail + 0.5 && level < drawn + 1 {
            ctx.data_mut(|d| d.insert_temp(level_key, level + 1));
            ctx.request_repaint();
        } else if level > 0 && wider.is_none_or(|w| w + 2.0 <= avail) {
            ctx.data_mut(|d| d.insert_temp(level_key, level - 1));
            ctx.request_repaint();
        }
        if self.ribbon_peek {
            // Pin while peeking at a collapsed ribbon.
            let pr = Rect::from_center_size(pos2(body.right() - 14.0, body.bottom() - 12.0), vec2(20.0, 20.0));
            let presp = ui.interact(pr, ui.make_persistent_id("ribbon-pin"), Sense::click()).on_hover_text("Pin the ribbon");
            remember(&ctx, "rb:pin", pr);
            icons::draw(ui.painter(), Icon::Pin, pr.shrink(2.0), INK);
            if presp.clicked() {
                self.ribbon_collapsed = false;
                self.ribbon_peek = false;
            }
        }
    }

    fn selection_style(&self) -> Option<Style> {
        let page = self.editor.page();
        self.editor.selection().first().and_then(|id| match page.item(*id)? {
            ItemRef::Shape(s) => Some(s.style.clone()),
            ItemRef::Connector(c) => Some(c.style.clone()),
        })
    }

    fn ribbon_home(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        let has_sel = !self.editor.selection().is_empty();
        let n_shapes = self.editor.selected_shape_ids().len();
        let can_paste = self.editor.clipboard().is_some();
        let st = self.selection_style().unwrap_or_default();

        group(ui, "Clipboard", false, |ui| {
            if large(ui, "paste", Icon::Paste, "Paste", can_paste, false, false, "Paste (Ctrl+V)").clicked() {
                cmds.push(Command::Paste);
            }
            ui.vertical(|ui| {
                if small(ui, "cut", Icon::Cut, "Cut", has_sel, false, false, "Cut (Ctrl+X)").clicked() {
                    cmds.push(Command::Cut);
                }
                if small(ui, "copy", Icon::Copy, "Copy", has_sel, false, false, "Copy (Ctrl+C)").clicked() {
                    cmds.push(Command::Copy);
                }
                let fp = self.canvas.format_painter.is_some();
                if small(ui, "format-painter", Icon::FormatPainter, "Format Painter", has_sel, fp, false, "Copy the selection's format; click another shape to apply it").clicked() {
                    cmds.push(Command::FormatPainter);
                }
            });
        });

        let font_launch = group(ui, "Font", true, |ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    let current = if st.font_family.is_empty() { "(Default)".to_string() } else { st.font_family.clone() };
                    let mut chosen = None;
                    ui.add_enabled_ui(has_sel, |ui| {
                        egui::ComboBox::from_id_salt("ribbon-font").selected_text(&current).width(110.0).show_ui(ui, |ui| {
                            for f in font_names() {
                                if ui.selectable_label(current == f, &f).clicked() {
                                    chosen = Some(f);
                                }
                            }
                        });
                        let mut size = st.font_size;
                        if ui.add(egui::DragValue::new(&mut size).range(6.0..=96.0).speed(0.2).suffix(" pt")).on_hover_text("Font size").changed() {
                            self.editor.edit_selected_styles("font", move |s| s.font_size = size);
                        }
                    });
                    if let Some(f) = chosen {
                        let f = if f == "(Default)" { String::new() } else { f };
                        self.editor.edit_selected_styles("font-family", move |s| s.font_family = f.clone());
                    }
                });
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    if letter(ui, "bold", RichText::new("B").strong(), has_sel, has_sel && st.bold, "Bold").clicked() {
                        let v = !st.bold;
                        self.editor.edit_selected_styles("bold", move |s| s.bold = v);
                    }
                    if letter(ui, "italic", RichText::new("I").italics(), has_sel, has_sel && st.italic, "Italic").clicked() {
                        let v = !st.italic;
                        self.editor.edit_selected_styles("italic", move |s| s.italic = v);
                    }
                    if letter(ui, "underline", RichText::new("U").underline(), has_sel, has_sel && st.underline, "Underline").clicked() {
                        let v = !st.underline;
                        self.editor.edit_selected_styles("underline", move |s| s.underline = v);
                    }
                    let r = small(ui, "font-color", Icon::Text, "", has_sel, false, true, "Font colour");
                    ui.painter().rect_filled(Rect::from_min_size(r.rect.min + vec2(4.0, 17.0), vec2(16.0, 3.0)), 0.0, to_c32(st.text_color));
                    let mut preview = None;
                    let mut pick = None;
                    with_menu(ui, &r, "font-color", |ui| {
                        pick = palette(ui, "font-color", None, &mut preview, StylePreview::TextColor);
                    });
                    if preview.is_some() {
                        self.canvas.preview = preview;
                    }
                    if let Some(c) = pick {
                        self.editor.edit_selected_styles("text-color", move |s| s.text_color = c);
                    }
                });
            });
        });
        if font_launch {
            cmds.push(Command::ShowPane(Pane::Format));
        }

        let para_launch = group(ui, "Paragraph", true, |ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    for (a, icon, key, tip) in [
                        (VAlign::Top, Icon::TextTop, "text-top", "Top align"),
                        (VAlign::Middle, Icon::TextMiddle, "text-middle", "Middle align"),
                        (VAlign::Bottom, Icon::TextBottom, "text-bottom", "Bottom align"),
                    ] {
                        if small(ui, key, icon, "", has_sel, has_sel && st.v_align == a, false, tip).clicked() {
                            self.editor.edit_selected_styles("v-align", move |s| s.v_align = a);
                        }
                    }
                });
                ui.add_space(3.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    for (a, icon, key, tip) in [
                        (HAlign::Left, Icon::AlignTextLeft, "align-text-left", "Align text left"),
                        (HAlign::Center, Icon::AlignTextCenter, "align-text-center", "Centre text"),
                        (HAlign::Right, Icon::AlignTextRight, "align-text-right", "Align text right"),
                    ] {
                        if small(ui, key, icon, "", has_sel, has_sel && st.h_align == a, false, tip).clicked() {
                            self.editor.edit_selected_styles("h-align", move |s| s.h_align = a);
                        }
                    }
                    if small(ui, "rotate-text", Icon::TextRotate, "", has_sel, false, false, "Rotate the text block 90°").clicked() {
                        let a = (st.text_angle + 90.0) % 360.0;
                        self.editor.edit_selected_styles("text-angle", move |s| s.text_angle = a);
                    }
                });
            });
        });
        if para_launch {
            cmds.push(Command::ShowPane(Pane::Format));
        }

        group(ui, "Tools", false, |ui| {
            if large(ui, "pointer", Icon::Pointer, "Pointer\nTool", true, self.canvas.tool == Tool::Select, false, "Pointer tool (Ctrl+1)").clicked() {
                cmds.push(Command::SetTool(Tool::Select));
            }
            ui.vertical(|ui| {
                let on = matches!(self.canvas.tool, Tool::Connector(_));
                if small(ui, "connector", Icon::Connector, "Connector", true, on, false, "Connector tool (Ctrl+3)").clicked() {
                    cmds.push(Command::SetTool(Tool::Connector(Routing::Dynamic)));
                }
                if small(ui, "text-tool", Icon::Text, "Text", true, self.canvas.tool == Tool::Text, false, "Text tool: click to type (Ctrl+2)").clicked() {
                    cmds.push(Command::SetTool(Tool::Text));
                }
                let on = self.canvas.tool == Tool::ConnectionPoint;
                if small(ui, "connection-point", Icon::ConnectionPoint, "Connection Point", true, on, false, "Ctrl+click adds a point, select one + Delete removes it (Ctrl+Shift+1)").clicked() {
                    cmds.push(Command::SetTool(Tool::ConnectionPoint));
                }
            });
        });

        let styles_launch = group(ui, "Shape Styles", true, |ui| {
            // Quick style gallery: hovering previews on the page, clicking applies.
            ui.vertical(|ui| {
                for row in 0..2 {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for i in row * 3..row * 3 + 3 {
                            let (name, fill, line, text, _) = QUICK_STYLES[i];
                            let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), if has_sel { Sense::click() } else { Sense::hover() });
                            remember(ui.ctx(), &format!("quick-style-{i}"), r);
                            let p = ui.painter();
                            let inner = r.shrink(3.0);
                            p.rect_filled(inner, 2.0, to_c32(fill));
                            p.rect_stroke(inner, 2.0, Stroke::new(1.5, to_c32(line)), egui::StrokeKind::Inside);
                            p.text(inner.center(), Align2::CENTER_CENTER, "Abc", FontId::proportional(8.5), to_c32(text));
                            if resp.hovered() {
                                p.rect_stroke(r, 2.0, Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
                                if has_sel {
                                    self.canvas.preview = Some(StylePreview::Quick(i));
                                }
                            }
                            if resp.on_hover_text(name).clicked() {
                                cmds.push(Command::ApplyQuickStyle(i));
                            }
                        }
                    });
                }
            });
            ui.vertical(|ui| {
                let r = small(ui, "fill", Icon::Fill, "Fill", has_sel, false, true, "Fill colour");
                let mut preview = None;
                let mut pick = None;
                with_menu(ui, &r, "fill", |ui| {
                    pick = palette(ui, "fill", Some("No fill"), &mut preview, StylePreview::Fill);
                });
                if preview.is_some() {
                    self.canvas.preview = preview;
                }
                if let Some(c) = pick {
                    self.editor.edit_selected_styles("fill", move |s| s.fill = c);
                }

                let r = small(ui, "line", Icon::Line, "Line", has_sel, false, true, "Line colour, weight and dashes");
                let mut preview = None;
                let mut pick = None;
                let mut weight = None;
                let mut pattern = None;
                with_menu(ui, &r, "line", |ui| {
                    pick = palette(ui, "line", None, &mut preview, StylePreview::Line);
                    ui.separator();
                    ui.label(RichText::new("Weight").small().color(CAPTION));
                    ui.horizontal_wrapped(|ui| {
                        for w in [0.5f32, 1.0, 1.5, 2.25, 3.0, 4.5] {
                            let r = ui.button(format!("{w} px"));
                            if r.hovered() {
                                preview = Some(StylePreview::Weight(w));
                            }
                            if r.clicked() {
                                weight = Some(w);
                            }
                        }
                    });
                    ui.label(RichText::new("Dashes").small().color(CAPTION));
                    ui.horizontal_wrapped(|ui| {
                        for ls in LineStyle::ALL {
                            let r = ui.button(ls.label());
                            if r.hovered() {
                                preview = Some(StylePreview::Pattern(ls));
                            }
                            if r.clicked() {
                                pattern = Some(ls);
                            }
                        }
                    });
                });
                if preview.is_some() {
                    self.canvas.preview = preview;
                }
                if let Some(c) = pick {
                    self.editor.edit_selected_styles("stroke", move |s| s.stroke = c);
                }
                if let Some(w) = weight {
                    self.editor.edit_selected_styles("width", move |s| s.stroke_width = w);
                }
                if let Some(p) = pattern {
                    self.editor.edit_selected_styles("line-style", move |s| s.line_style = p);
                }

                let r = small(ui, "effects", Icon::Effects, "Effects", has_sel, false, true, "Shadow");
                remember(ui.ctx(), "rb:shadow", r.rect);
                let mut preview = None;
                let mut shadow = None;
                with_menu(ui, &r, "effects", |ui| {
                    for (on, label) in [(true, "Shadow"), (false, "No shadow")] {
                        let r = ui.add(egui::Button::new(label).selected(st.shadow == on));
                        remember(ui.ctx(), &format!("effects-{on}"), r.rect);
                        if r.hovered() {
                            preview = Some(StylePreview::Shadow(on));
                        }
                        if r.clicked() {
                            shadow = Some(on);
                        }
                    }
                });
                if preview.is_some() {
                    self.canvas.preview = preview;
                }
                if let Some(v) = shadow {
                    self.editor.edit_selected_styles("shadow", move |s| s.shadow = v);
                }
            });
        });
        if styles_launch {
            cmds.push(Command::ShowPane(Pane::Format));
        }

        let arrange_launch = group(ui, "Arrange", true, |ui| {
            ui.vertical(|ui| {
                let r = small(ui, "align", Icon::Align, "Align", n_shapes >= 2, false, true, "Align shapes");
                with_menu(ui, &r, "align", |ui| {
                    for (a, t) in [
                        (Align::Left, "Left"),
                        (Align::Center, "Center"),
                        (Align::Right, "Right"),
                        (Align::Top, "Top"),
                        (Align::Middle, "Middle"),
                        (Align::Bottom, "Bottom"),
                    ] {
                        if entry(ui, &format!("align-{t}"), true, a.label(), "") {
                            cmds.push(Command::Align(a));
                        }
                    }
                });
                let r = small(ui, "position", Icon::Position, "Position", n_shapes >= 1, false, true, "Space, rotate and flip");
                with_menu(ui, &r, "position", |ui| {
                    if entry(ui, "distribute-H", n_shapes >= 3, "Space shapes horizontally", "") {
                        cmds.push(Command::Distribute(Axis::Horizontal));
                    }
                    if entry(ui, "distribute-V", n_shapes >= 3, "Space shapes vertically", "") {
                        cmds.push(Command::Distribute(Axis::Vertical));
                    }
                    ui.separator();
                    if entry(ui, "rotate-right", true, "Rotate right 90°", "") {
                        cmds.push(Command::Rotate(90.0));
                    }
                    if entry(ui, "rotate-left", true, "Rotate left 90°", "") {
                        cmds.push(Command::Rotate(-90.0));
                    }
                    if entry(ui, "flip-h", true, "Flip horizontal", "Ctrl+H") {
                        cmds.push(Command::FlipHorizontal);
                    }
                    if entry(ui, "flip-v", true, "Flip vertical", "Ctrl+J") {
                        cmds.push(Command::FlipVertical);
                    }
                });
                if small(ui, "auto-align", Icon::AutoAlign, "Auto Align & Space", n_shapes >= 2, false, false, "Line shapes up and space them evenly").clicked() {
                    cmds.push(Command::AutoAlignSpace);
                }
            });
            ui.vertical(|ui| {
                let r = small(ui, "forward", Icon::Forward, "Bring Forward", n_shapes >= 1, false, true, "Bring to front");
                with_menu(ui, &r, "forward", |ui| {
                    if entry(ui, "to-front", true, "Bring to Front", "") {
                        cmds.push(Command::BringToFront);
                    }
                });
                let r = small(ui, "backward", Icon::Backward, "Send Backward", n_shapes >= 1, false, true, "Send to back");
                with_menu(ui, &r, "backward", |ui| {
                    if entry(ui, "to-back", true, "Send to Back", "") {
                        cmds.push(Command::SendToBack);
                    }
                });
                let r = small(ui, "group", Icon::Group, "Group", has_sel, false, true, "Group (Ctrl+G) / Ungroup (Ctrl+Shift+U)");
                with_menu(ui, &r, "group", |ui| {
                    if entry(ui, "group-now", true, "Group", "Ctrl+G") {
                        cmds.push(Command::Group);
                    }
                    if entry(ui, "ungroup", true, "Ungroup", "Ctrl+Shift+U") {
                        cmds.push(Command::Ungroup);
                    }
                });
            });
        });
        if arrange_launch {
            cmds.push(Command::ShowPane(Pane::SizePosition));
        }

        group(ui, "Editing", false, |ui| {
            ui.vertical(|ui| {
                let r = small(ui, "find", Icon::Find, "Find", true, false, true, "Find (Ctrl+F) and Replace");
                with_menu(ui, &r, "find", |ui| {
                    if entry(ui, "find-menu", true, "Find…", "Ctrl+F") {
                        cmds.push(Command::OpenFind);
                    }
                    if entry(ui, "replace-menu", true, "Replace…", "") {
                        cmds.push(Command::OpenFind);
                    }
                });
                let r = small(ui, "select", Icon::Select, "Select", true, false, true, "Select");
                with_menu(ui, &r, "select", |ui| {
                    if entry(ui, "select-all", true, "Select All", "Ctrl+A") {
                        cmds.push(Command::SelectAll);
                    }
                });
                let r = small(ui, "layers", Icon::Layers, "Layers", true, self.pane_open(Pane::Layers), true, "Layers");
                with_menu(ui, &r, "layers", |ui| {
                    if entry(ui, "layer-properties", true, "Layer Properties…", "") {
                        cmds.push(Command::ShowPane(Pane::Layers));
                    }
                });
            });
        });
        group(ui, "Tools & Reports", false, |ui| {
            ui.vertical(|ui| {
                if small(ui, "scenarios", Icon::Report, "Scenarios…", true, false, false, "Run parameter sweeps and case tables (R20)").clicked() {
                    cmds.push(Command::OpenScenarios);
                }
                if small(ui, "optimiser", Icon::Grid, "Optimiser…", true, false, false, "Constrained SLSQP flowsheet optimiser (R20)").clicked() {
                    cmds.push(Command::OpenOptimiser);
                }
            });
            ui.vertical(|ui| {
                if small(ui, "reports", Icon::Report, "Reports…", true, false, false, "Generate HTML, CSV, XLSX, or PDF engineering reports (R21)").clicked() {
                    cmds.push(Command::OpenReports);
                }
                if small(ui, "project-options", Icon::PageSetup, "Options…", true, false, false, "Reference conditions, calorie convention, significant figures & report header (R21)").clicked() {
                    cmds.push(Command::OpenProjectOptions);
                }
            });
        });
    }

    fn ribbon_insert(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        group(ui, "Pages", false, |ui| {
            let r = large(ui, "new-page", Icon::NewPage, "New\nPage", true, false, true, "Add a page");
            with_menu(ui, &r, "new-page", |ui| {
                if entry(ui, "new-foreground", true, "Blank Page", "") {
                    cmds.push(Command::AddPage);
                }
                if entry(ui, "new-background", true, "Background Page", "") {
                    cmds.push(Command::AddBackgroundPage);
                }
            });
        });
        group(ui, "Illustrations", false, |ui| {
            if large(ui, "picture", Icon::Picture, "Pictures", true, false, false, "Insert a PNG picture").clicked() {
                cmds.push(Command::InsertPicture);
            }
        });
        group(ui, "Diagram Parts", false, |ui| {
            if large(ui, "container", Icon::Container, "Container", true, false, false, "Insert a container that carries the shapes in it").clicked() {
                cmds.push(Command::AddShape(ShapeKind::Container));
            }
            if large(ui, "callout", Icon::Callout, "Callout", true, false, false, "Insert a callout note").clicked() {
                cmds.push(Command::AddShape(ShapeKind::Callout));
            }
            if large(ui, "title-block", Icon::TitleBlock, "Title\nBlock", true, false, false, "Engineering title block (edit its fields in Shape Data)").clicked() {
                cmds.push(Command::AddShape(ShapeKind::TitleBlock));
            }
        });
        group(ui, "Text", false, |ui| {
            if large(ui, "text-box", Icon::TextBox, "Text\nBox", true, false, false, "Insert a text box").clicked() {
                cmds.push(Command::AddShape(ShapeKind::TextBox));
            }
        });
    }

    fn ribbon_design(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        let setup = self.editor.page().setup.clone();
        let has_items = !self.editor.page().shapes.is_empty() || !self.editor.page().connectors.is_empty();
        group(ui, "Themes", false, |ui| {
            ui.vertical(|ui| {
                for row in 0..2 {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for i in row * 4..row * 4 + 4 {
                            let (name, fill, line, text, _) = THEMES[i];
                            let (r, resp) = ui.allocate_exact_size(vec2(42.0, 31.0), Sense::click());
                            remember(ui.ctx(), &format!("theme-{i}"), r);
                            let p = ui.painter();
                            p.rect_filled(r.shrink(1.0), 1.0, Color32::WHITE);
                            let sw = Rect::from_min_size(r.min + vec2(5.0, 5.0), vec2(14.0, 11.0));
                            p.rect_filled(sw, 1.0, to_c32(fill));
                            p.rect_stroke(sw, 1.0, Stroke::new(1.0, to_c32(line)), egui::StrokeKind::Inside);
                            let tc = if text == Color::WHITE { line } else { text };
                            p.text(r.min + vec2(29.0, 10.5), Align2::CENTER_CENTER, "Aa", FontId::proportional(10.0), to_c32(tc));
                            p.rect_filled(Rect::from_min_size(r.min + vec2(5.0, 21.0), vec2(32.0, 4.0)), 0.0, to_c32(line));
                            let sel = self.theme_index == i;
                            p.rect_stroke(r, 1.0, Stroke::new(1.0, if resp.hovered() || sel { ACCENT } else { HAIRLINE }), egui::StrokeKind::Inside);
                            if resp.hovered() && has_items {
                                self.canvas.preview = Some(StylePreview::Theme(i, self.theme_variant));
                            }
                            if resp.on_hover_text(name).clicked() {
                                self.theme_index = i;
                                cmds.push(Command::ApplyTheme(i, self.theme_variant));
                            }
                        }
                    });
                }
            });
        });
        group(ui, "Variants", false, |ui| {
            ui.vertical(|ui| {
                for row in 0..2 {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for v in row * 2..row * 2 + 2 {
                            let (name, width, keep_fill) = VARIANTS[v];
                            let (r, resp) = ui.allocate_exact_size(vec2(42.0, 31.0), Sense::click());
                            remember(ui.ctx(), &format!("variant-{v}"), r);
                            let (_, fill, line, _, _) = THEMES[self.theme_index];
                            let p = ui.painter();
                            p.rect_filled(r.shrink(1.0), 1.0, Color32::WHITE);
                            let inner = Rect::from_min_size(r.min + vec2(9.0, 7.0), vec2(24.0, 16.0));
                            p.rect_filled(inner, 1.0, if keep_fill { to_c32(fill) } else { Color32::WHITE });
                            p.rect_stroke(inner, 1.0, Stroke::new(width, to_c32(line)), egui::StrokeKind::Inside);
                            let sel = self.theme_variant == v;
                            p.rect_stroke(r, 1.0, Stroke::new(1.0, if resp.hovered() || sel { ACCENT } else { HAIRLINE }), egui::StrokeKind::Inside);
                            if resp.hovered() && has_items {
                                self.canvas.preview = Some(StylePreview::Theme(self.theme_index, v));
                            }
                            if resp.on_hover_text(name).clicked() {
                                self.theme_variant = v;
                                cmds.push(Command::ApplyTheme(self.theme_index, v));
                            }
                        }
                    });
                }
            });
        });
        let setup_launch = group(ui, "Page Setup", true, |ui| {
            let r = large(ui, "orientation", Icon::Orientation, "Orientation", true, false, true, "Portrait or landscape");
            with_menu(ui, &r, "orientation", |ui| {
                for (o, label) in [(Orientation::Portrait, "Portrait"), (Orientation::Landscape, "Landscape")] {
                    if ui.selectable_label(setup.orientation == o, label).clicked() {
                        let mut s = setup.clone();
                        s.set_orientation(o);
                        self.editor.set_page_setup(s, "page setup");
                        self.canvas.fit_pending = true;
                    }
                }
            });
            let r = large(ui, "size", Icon::PaperSize, "Size", true, false, true, "Paper size");
            with_menu(ui, &r, "size", |ui| {
                for (name, _, _) in PAPER_SIZES {
                    if ui.selectable_label(setup.paper == name, name).clicked() {
                        let mut s = setup.clone();
                        s.set_paper(name);
                        self.editor.set_page_setup(s, "page setup");
                        self.canvas.fit_pending = true;
                    }
                }
            });
            if large(ui, "auto-size", Icon::AutoSize, "Auto\nSize", true, setup.auto_size, false, "Grow the page when shapes pass its edge").clicked() {
                let mut s = setup.clone();
                s.auto_size = !setup.auto_size;
                self.editor.set_page_setup(s, "page setup");
                self.canvas.fit_pending = true;
            }
        });
        if setup_launch {
            cmds.push(Command::PageSetup);
        }
        group(ui, "Backgrounds", false, |ui| {
            let current = self.editor.page().background;
            let r = large(ui, "backgrounds", Icon::BackgroundPage, "Backgrounds", true, current.is_some(), true, "Background page shown under this page");
            let bgs: Vec<(u64, String)> = self.editor.doc.pages.iter().filter(|p| p.is_background).map(|p| (p.uid, p.name.clone())).collect();
            with_menu(ui, &r, "backgrounds", |ui| {
                if ui.selectable_label(current.is_none(), "No background").clicked() {
                    cmds.push(Command::SetBackground(None));
                }
                for (uid, name) in &bgs {
                    if ui.selectable_label(current == Some(*uid), name).clicked() {
                        cmds.push(Command::SetBackground(Some(*uid)));
                    }
                }
                ui.separator();
                if ui.button("New background page").clicked() {
                    cmds.push(Command::AddBackgroundPage);
                }
            });
            if large(ui, "borders-titles", Icon::TitleBlock, "Borders &\nTitles", true, false, false, "Put a border and an engineering title block on a background page").clicked() {
                cmds.push(Command::BordersAndTitles);
            }
        });
        group(ui, "Layout", false, |ui| {
            let r = large(ui, "line-jumps", Icon::LineJumps, "Line\nJumps", true, setup.line_jumps != LineJumps::None, true, "How crossing lines are drawn");
            with_menu(ui, &r, "line-jumps", |ui| {
                for j in LineJumps::ALL {
                    if ui.selectable_label(setup.line_jumps == j, j.label()).clicked() {
                        cmds.push(Command::SetLineJumps(j));
                    }
                }
            });
        });
    }

    fn ribbon_process(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        let has_results = self.editor.doc.results.is_some();
        let drawing = matches!(self.canvas.tool, Tool::Connector(_));
        group(ui, "Streams", false, |ui| {
            ui.vertical(|ui| {
                for (role, key, icon, label) in [
                    (StreamRole::Material, "stream-material", Icon::StreamMaterial, "Material"),
                    (StreamRole::Energy, "stream-energy", Icon::StreamEnergy, "Energy"),
                    (StreamRole::Signal, "stream-signal", Icon::StreamSignal, "Signal"),
                ] {
                    let on = drawing && self.canvas.stream_role == Some(role);
                    if small(ui, key, icon, label, true, on, false, "Draw streams: drag from an outlet port to an inlet port (Esc ends)").clicked() {
                        cmds.push(Command::SetStreamRole(if on { None } else { Some(role) }));
                    }
                }
            });
        });
        group(ui, "RiSol", false, |ui| {
            if large(ui, "components", Icon::Risol(RisolIcon::Components), "Components", true, false, false, "The chemical components compositions refer to").clicked() {
                cmds.push(Command::ComponentsDialog);
            }
            if large(ui, "environment", Icon::Risol(RisolIcon::Environment), "Environment", true, false, false, "The property package and options RiSol uses").clicked() {
                cmds.push(Command::EnvironmentDialog);
            }
            if large(ui, "solver-settings", Icon::Risol(RisolIcon::SolverOptions), "Solver\nOptions", true, false, false, "Which RiSol to run (the launcher), the test connection, and the iteration options").clicked() {
                cmds.push(Command::SolverSettings);
            }
            let running = self.solver.run.is_running();
            if large(ui, "run-solver", Icon::Risol(RisolIcon::Run), if running { "Running…" } else { "Run\nAll" }, !running, running, false, "Run the full simulation project (D11)").clicked() {
                cmds.push(Command::RunSolver);
            }
            if large(ui, "abort-solver", Icon::Risol(RisolIcon::Abort), "Abort", running, false, false, "Ask RiSol to stop; no results are applied").clicked() {
                cmds.push(Command::AbortSolver);
            }
            let has_sel = !self.editor.selection().is_empty();
            ui.vertical(|ui| {
                if small(ui, "run-selection", Icon::Risol(RisolIcon::Run), "Run selection", !running && has_sel, false, false, "Solve the selected block and its upstream feeds").clicked() {
                    cmds.push(Command::RunSolverSelection);
                }
                if small(ui, "run-flowsheet", Icon::Risol(RisolIcon::Run), "Run page", !running, false, false, "Solve only the active flowsheet page").clicked() {
                    cmds.push(Command::RunSolverFlowsheet);
                }
                if small(ui, "clear-results", Icon::Risol(RisolIcon::ClearResults), "Clear results", has_results, false, false, "Remove the stored results from the diagram").clicked() {
                    cmds.push(Command::ClearResults);
                }
            });
            let st = &self.solver.run.state;
            let check_errs = self.issues.iter().filter(|i| i.severity == flowdraft::check::Severity::Error).count();
            let check_warns = self.issues.len().saturating_sub(check_errs);
            let (doc_errs, doc_warns) = if st.log.is_empty() {
                self.editor.doc.results.as_ref().map_or((0, 0), |r| {
                    let e = r.messages.iter().filter(|m| m.level == flowdraft::flowsheet::MessageLevel::Error).count();
                    let w = r.messages.iter().filter(|m| m.level == flowdraft::flowsheet::MessageLevel::Warning).count();
                    (e, w)
                })
            } else {
                (0, 0)
            };
            // R24-C: the same count as the Message Log header ([W-]/[E-] codes in the log lines)
            let (log_w, log_e) = flowdraft::solver_run::count_log_lines(&st.log);
            let total_e = log_e + check_errs + doc_errs;
            let total_w = log_w + check_warns + doc_warns;
            let log_label = if total_e > 0 { format!("Log\n({total_e}e/{total_w}w)") } else { format!("Messages\n({total_w})") };
            if large(ui, "run-warnings", Icon::Risol(RisolIcon::MessageLog), &log_label, true, self.pane_open(Pane::MessageLog), false, "Toggle the bottom Message Log panel").clicked() {
                cmds.push(Command::TogglePane(Pane::MessageLog));
            }
            ui.vertical(|ui| {
                if small(ui, "project-viewer", Icon::Risol(RisolIcon::StreamTable), "Project Viewer", true, self.pane_open(Pane::ProjectViewer), false, "Object tree, topology navigation, and Property | Value | Unit grid").clicked() {
                    cmds.push(Command::ShowPane(Pane::ProjectViewer));
                }
                // R31: one column - the viewer, the unit set and the examples (Data Prep moved to Tools)
                let label = format!("Units: {}", self.editor.doc.unit_set.as_str());
                let r = small(ui, "unit-set", Icon::Risol(RisolIcon::Units), &label, true, false, true, "The unit set RiSol shows its results in (the files stay SI)");
                with_menu(ui, &r, "unit-set", |ui| {
                    for u in flowdraft::contract::UnitSetName::ALL {
                        if entry(ui, &format!("unit-set-{}", u.as_str()), true, u.as_str(), if self.editor.doc.unit_set == u { "✓" } else { "" }) {
                            cmds.push(Command::SetUnitSet(u));
                        }
                    }
                });
                let r = small(ui, "risol-examples", Icon::Risol(RisolIcon::Examples), "Examples", !running, false, true, "Example flowsheets: replace the diagram with a typed PFD that RiSol can solve at once");
                with_menu(ui, &r, "risol-examples", |ui| {
                    for ex in flowdraft::example::RisolExample::ALL {
                        if entry(ui, &format!("risol-example-{}", ex.id()), true, ex.label(), "") {
                            cmds.push(Command::OpenRisolExample(ex));
                        }
                    }
                });
            });
        });
        group(ui, "Flowsheet", false, |ui| {
            if large(ui, "check-flowsheet", Icon::Risol(RisolIcon::CheckFlowsheet), "Check\nFlowsheet", true, self.pane_open(Pane::Flowsheet), false, "Look for unconnected ports, missing specs and other problems").clicked() {
                cmds.push(Command::CheckFlowsheet);
            }
            if large(ui, "export-model", Icon::Risol(RisolIcon::ExportModel), "Export\nModel", true, false, false, "Write the flowsheet model (SI units) for a simulator").clicked() {
                cmds.push(Command::ExportModel);
            }
            if large(ui, "import-results", Icon::Risol(RisolIcon::ImportResults), "Import\nResults", true, false, false, "Read a results file (risol-results) into the diagram").clicked() {
                cmds.push(Command::ImportResults);
            }
        });
        group(ui, "Results", false, |ui| {
            if large(ui, "stream-table", Icon::Risol(RisolIcon::StreamTable), "Stream\nTable", true, false, false, "Insert a table of every stream's results").clicked() {
                cmds.push(Command::InsertStreamTable);
            }
            ui.vertical(|ui| {
                // R24-F request 6: in RiSol the data tables are saved per page and start off
                let r = if self.risol {
                    let mut on = self.editor.page().show_data_tables;
                    let r = ui.checkbox(&mut on, "Stream tags").on_hover_text("Show T / P / F data tables beside the streams and blocks of this page");
                    if r.changed() {
                        self.editor.set_page_data_tables(on);
                    }
                    r
                } else {
                    ui.checkbox(&mut self.canvas.show_result_tags, "Stream tags")
                };
                remember(ui.ctx(), "rb:result-tags", r.rect);
                let r = ui.checkbox(&mut self.canvas.show_badges, "Status badges");
                remember(ui.ctx(), "rb:result-badges", r.rect);
                let r = small(ui, "tag-fields", Icon::Risol(RisolIcon::StreamTable), "Tag values", true, false, true, "Which values the stream tags show");
                with_menu(ui, &r, "tag-fields", |ui| {
                    let custom_units = self.editor.doc.custom_units.clone();
                    let uctx = flowdraft::unitset::UnitCtx::new(self.editor.doc.unit_set, &custom_units);
                    for f in TagField::ALL {
                        let mut on = self.canvas.tag_fields.contains(&f);
                        let item = ui.checkbox(&mut on, f.label_with_unit(&uctx));
                        remember(ui.ctx(), &format!("tag-field-{}", f.label()), item.rect);
                        if item.changed() {
                            if on {
                                self.canvas.tag_fields.push(f);
                                // choosing a tag value is asking to see the tables
                                if self.risol && !self.editor.page().show_data_tables {
                                    self.editor.set_page_data_tables(true);
                                }
                            } else {
                                self.canvas.tag_fields.retain(|x| *x != f);
                            }
                            self.canvas.tag_fields.sort_by_key(|x| TagField::ALL.iter().position(|y| y == x));
                        }
                    }
                    ui.separator();
                    // R25: a compact one-line tag for big flowsheets
                    let r = ui.checkbox(&mut self.canvas.compact_tags, "Compact (one line)");
                    remember(ui.ctx(), "tag-compact", r.rect);
                    if ui.button("T / P / F only").on_hover_text("Temperature, pressure and mass flow on one line").clicked() {
                        self.canvas.tag_fields = vec![TagField::Temperature, TagField::Pressure, TagField::MassFlow];
                        self.canvas.compact_tags = true;
                        if self.risol && !self.editor.page().show_data_tables {
                            self.editor.set_page_data_tables(true);
                        }
                    }
                });
            });
            ui.vertical(|ui| {
                let mut on = self.editor.doc.state_colours;
                let r = ui.checkbox(&mut on, "State colours");
                remember(ui.ctx(), "rb:state-colours", r.rect);
                if r.changed() {
                    self.editor.doc.state_colours = on;
                    self.editor.dirty = true;
                }
            });
        });
        group(ui, "Tools", false, |ui| {
            ui.vertical(|ui| {
                if small(ui, "scenarios", Icon::Report, "Scenarios…", true, false, false, "Run parameter sweeps and case tables (R20)").clicked() {
                    cmds.push(Command::OpenScenarios);
                }
                if small(ui, "optimiser", Icon::Grid, "Optimiser…", true, false, false, "Constrained SLSQP flowsheet optimiser (R20)").clicked() {
                    cmds.push(Command::OpenOptimiser);
                }
            });
            ui.vertical(|ui| {
                if small(ui, "reports", Icon::Report, "Reports…", true, false, false, "Generate HTML, CSV, XLSX, or PDF engineering reports (R21)").clicked() {
                    cmds.push(Command::OpenReports);
                }
                if small(ui, "project-options", Icon::PageSetup, "Options…", true, false, false, "Reference conditions, calorie convention, significant figures & report header (R21)").clicked() {
                    cmds.push(Command::OpenProjectOptions);
                }
                // R31: data curation is an advanced tool, not part of running a simulation
                if small(ui, "data-prep", Icon::Risol(RisolIcon::Data), "Data Prep", true, self.pane_open(Pane::Data), false, "Advanced: optional SimData data sets (amine, sour water, kij ...), their status and CSV import").clicked() {
                    cmds.push(Command::ShowPane(Pane::Data));
                }
            });
        });
        if !self.risol {
            group(ui, "Lines", false, |ui| {
                ui.vertical(|ui| {
                    for preset in [ConnectorPreset::Process, ConnectorPreset::Signal] {
                        let (icon, tip) = match preset {
                            ConnectorPreset::Process => (Icon::LineProcess, "Process Line (draw new lines as this type)"),
                            _ => (Icon::LineInstrument, "Instrument Signal"),
                        };
                        let on = self.canvas.preset == Some(preset);
                        if small(ui, &format!("preset-{preset:?}"), icon, "", true, on, false, tip).clicked() {
                            cmds.push(Command::SetPreset(if on { None } else { Some(preset) }));
                        }
                    }
                });
                ui.vertical(|ui| {
                    for preset in [ConnectorPreset::Pneumatic, ConnectorPreset::Electrical] {
                        let (icon, tip) = match preset {
                            ConnectorPreset::Pneumatic => (Icon::LinePneumatic, "Pneumatic Signal"),
                            _ => (Icon::LineElectrical, "Electrical Signal"),
                        };
                        let on = self.canvas.preset == Some(preset);
                        if small(ui, &format!("preset-{preset:?}"), icon, "", true, on, false, tip).clicked() {
                            cmds.push(Command::SetPreset(if on { None } else { Some(preset) }));
                        }
                    }
                });
                ui.vertical(|ui| {
                    for (r, icon) in [(Routing::Straight, Icon::Straight), (Routing::Orthogonal, Icon::Elbow), (Routing::Dynamic, Icon::Dynamic)] {
                        let on = self.canvas.tool == Tool::Connector(r);
                        if small(ui, &format!("routing-{r:?}"), icon, "", true, on, false, r.label()).clicked() {
                            cmds.push(Command::SetTool(Tool::Connector(r)));
                        }
                    }
                });
            });
        }
    }

    fn ribbon_review(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        group(ui, "Reports", false, |ui| {
            if large(ui, "shape-report", Icon::Report, "Shape\nReports", true, false, false, "Save every shape's Shape Data (all pages) as a CSV table").clicked() {
                cmds.push(Command::ShapeReport);
            }
        });
        group(ui, "Proofing", false, |ui| {
            if large(ui, "review-find", Icon::Find, "Find &\nReplace", true, false, false, "Find and replace text (Ctrl+F)").clicked() {
                cmds.push(Command::OpenFind);
            }
        });
        group(ui, "Shape Data", false, |ui| {
            if large(ui, "review-data", Icon::ShapeData, "Shape Data\nWindow", true, self.pane_open(Pane::ShapeData), false, "Shape Data window").clicked() {
                cmds.push(Command::TogglePane(Pane::ShapeData));
            }
        });
    }

    fn ribbon_view(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        group(ui, "Views", false, |ui| {
            if large(ui, "presentation", Icon::Presentation, "Presentation\nMode", true, self.presentation, false, "Show only the page (Esc returns)").clicked() {
                cmds.push(Command::TogglePresentation);
            }
        });
        let show_launch = group(ui, "Show", true, |ui| {
            ui.vertical(|ui| {
                let mut v = self.show_rulers;
                let r = ui.checkbox(&mut v, "Ruler");
                remember(ui.ctx(), "rb:rulers", r.rect);
                if r.changed() {
                    cmds.push(Command::ToggleRulers);
                }
                let mut g = self.canvas.show_grid;
                let r = ui.checkbox(&mut g, "Grid");
                remember(ui.ctx(), "rb:grid", r.rect);
                if r.changed() {
                    cmds.push(Command::ToggleGrid);
                }
                let mut gu = self.canvas.show_guides;
                let r = ui.checkbox(&mut gu, "Guides");
                remember(ui.ctx(), "rb:guides", r.rect);
                if r.changed() {
                    cmds.push(Command::ToggleGuides);
                }
            });
            ui.vertical(|ui| {
                let mut pb = self.canvas.show_page_breaks;
                let r = ui.checkbox(&mut pb, "Page Breaks");
                remember(ui.ctx(), "rb:page-breaks", r.rect);
                if r.changed() {
                    cmds.push(Command::TogglePageBreaks);
                }
                let r = ui.checkbox(&mut self.canvas.show_connection_points, "Connection Points");
                remember(ui.ctx(), "rb:connection-points", r.rect);
            });
        });
        if show_launch {
            cmds.push(Command::RulerGrid);
        }
        group(ui, "Block Style", false, |ui| {
            ui.vertical(|ui| {
                for style in [flowdraft::blocklook::BlockStyle::Shaded, flowdraft::blocklook::BlockStyle::Flat] {
                    let on = self.editor.doc.block_style == style;
                    if small(ui, &format!("block-style-{}", style.label().to_lowercase()), Icon::Fill, style.label(), true, on, false, "How process block bodies are filled: a subtle shading of the state colour, or one flat colour").clicked() {
                        self.editor.doc.block_style = style;
                        self.editor.dirty = true;
                    }
                }
            });
            ui.vertical(|ui| {
                for scheme in flowdraft::blocklook::ColorScheme::ALL {
                    let on = self.color_scheme == scheme;
                    if small(ui, &format!("color-scheme-{}", scheme.label().to_lowercase()), Icon::Theme, scheme.label(), true, on, false, "Accessibility state colour scheme (R22)").clicked() {
                        cmds.push(Command::SetColorScheme(scheme));
                    }
                }
            });
        });
        group(ui, "Navigation", false, |ui| {
            if small(ui, "moniker-bar", Icon::Find, "Moniker Bar", true, self.show_moniker_bar, false, "Show or hide the risol:// moniker address bar (R22)").clicked() {
                cmds.push(Command::ToggleMonikerBar);
            }
        });
        group(ui, "Visual Aids", false, |ui| {
            ui.vertical(|ui| {
                let r = ui.checkbox(&mut self.canvas.autoconnect, "AutoConnect");
                remember(ui.ctx(), "rb:autoconnect", r.rect);
                let r = ui.checkbox(&mut self.canvas.smart_guides, "Dynamic Grid");
                remember(ui.ctx(), "rb:smart-guides", r.rect);
                let r = ui.checkbox(&mut self.canvas.snap, "Snap");
                remember(ui.ctx(), "rb:snap", r.rect);
            });
        });
        group(ui, "Windows", false, |ui| {
            let r = large(ui, "task-panes", Icon::TaskPanes, "Task\nPanes", true, self.show_task_pane, true, "Task panes");
            with_menu(ui, &r, "task-panes", |ui| {
                let mut shapes = self.show_shapes;
                if ui.checkbox(&mut shapes, "Shapes").clicked() {
                    cmds.push(Command::ToggleShapesWindow);
                }
                for p in Pane::ALL {
                    let mut on = self.pane_open(p);
                    let r = ui.checkbox(&mut on, p.title());
                    remember(ui.ctx(), &format!("pane-menu-{}", p.title()), r.rect);
                    if r.clicked() {
                        cmds.push(Command::TogglePane(p));
                    }
                }
                let mut pz = self.show_pan_zoom;
                if ui.checkbox(&mut pz, "Pan & Zoom").clicked() {
                    cmds.push(Command::TogglePanZoom);
                }
            });
            ui.vertical(|ui| {
                if small(ui, "shapes-window", Icon::ShapesWindow, "Shapes", true, self.show_shapes, false, "Shapes window").clicked() {
                    cmds.push(Command::ToggleShapesWindow);
                }
                if small(ui, "pan-zoom", Icon::PanZoom, "Pan & Zoom", true, self.show_pan_zoom, false, "Pan & Zoom window").clicked() {
                    cmds.push(Command::TogglePanZoom);
                }
                if small(ui, "shape-data", Icon::ShapeData, "Shape Data", true, self.pane_open(Pane::ShapeData), false, "Shape Data window").clicked() {
                    cmds.push(Command::TogglePane(Pane::ShapeData));
                }
            });
        });
        group(ui, "Zoom", false, |ui| {
            let r = large(ui, "zoom", Icon::ZoomIn, "Zoom", true, false, true, "Zoom to a preset");
            with_menu(ui, &r, "zoom", |ui| {
                for z in [50.0f32, 75.0, 100.0, 150.0, 200.0, 400.0] {
                    if entry(ui, &format!("zoom-{z}"), true, &format!("{z}%"), "") {
                        cmds.push(Command::ZoomTo(z / 100.0));
                    }
                }
            });
            ui.vertical(|ui| {
                if small(ui, "zoom-100", Icon::Zoom100, "100%", true, false, false, "Actual size").clicked() {
                    cmds.push(Command::ZoomReset);
                }
                if small(ui, "fit-page", Icon::FitPage, "Fit to Window", true, false, false, "Fit the page in the window (Ctrl+Shift+W)").clicked() {
                    cmds.push(Command::ZoomFit);
                }
                if small(ui, "fit-all", Icon::FitPage, "Fit All", true, false, false, "Show the whole drawing, including anything off the page (Ctrl+Shift+0)").clicked() {
                    cmds.push(Command::ZoomFitAll);
                }
                if small(ui, "zoom-out", Icon::ZoomOut, "Zoom Out", true, false, false, "Zoom out (Ctrl+-)").clicked() {
                    cmds.push(Command::ZoomOut);
                }
            });
        });
    }

    fn ribbon_picture(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        group(ui, "Adjust", false, |ui| {
            if large(ui, "change-picture", Icon::ChangePicture, "Change\nPicture", true, false, false, "Replace the selected picture with another PNG").clicked() {
                cmds.push(Command::ChangePicture);
            }
        });
        group(ui, "Arrange", false, |ui| {
            if large(ui, "picture-front", Icon::Forward, "Bring to\nFront", true, false, false, "Bring to front").clicked() {
                cmds.push(Command::BringToFront);
            }
            if large(ui, "picture-rotate", Icon::Position, "Rotate\n90°", true, false, false, "Rotate right 90°").clicked() {
                cmds.push(Command::Rotate(90.0));
            }
        });
        group(ui, "Size", false, |ui| {
            if large(ui, "picture-size", Icon::Position, "Size &\nPosition", true, self.pane_open(Pane::SizePosition), false, "Size & Position window").clicked() {
                cmds.push(Command::ShowPane(Pane::SizePosition));
            }
        });
    }

    fn ribbon_container(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        group(ui, "Size", false, |ui| {
            if large(ui, "fit-contents", Icon::FitContents, "Fit to\nContents", true, false, false, "Resize the container around the shapes in it").clicked() {
                cmds.push(Command::FitContainer);
            }
        });
        group(ui, "Membership", false, |ui| {
            if large(ui, "select-contents", Icon::Select, "Select\nContents", true, false, false, "Select the container and the shapes in it").clicked() {
                cmds.push(Command::SelectContainerContents);
            }
        });
    }
}
