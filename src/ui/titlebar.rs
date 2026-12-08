//! The 30 px title strip above the ribbon: FlowDraft's glyph, the Quick
//! Access Toolbar (Save, Undo, Redo, Touch/Mouse mode, customise chevron),
//! the centred document title and the Tell Me box that finds and runs
//! commands by name.

use super::app::DiagramApp;
use super::backstage::Backstage;
use super::commands::{Command, Pane, Tool};
use super::icons::{self, Icon, INK};
use super::panels::remember;
use super::theme::{ACCENT, CAPTION, HAIRLINE, STRIP};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Rect, Sense, Stroke, Ui};
use flowdraft::editor::{Align, Axis};
use flowdraft::model::{Routing, ShapeKind};

pub const TITLE_H: f32 = 30.0;

/// Commands the Tell Me box can find (name, command).
pub fn tell_me_commands() -> Vec<(&'static str, Command)> {
    vec![
        ("Align Left", Command::Align(Align::Left)),
        ("Align Center", Command::Align(Align::Center)),
        ("Align Right", Command::Align(Align::Right)),
        ("Align Top", Command::Align(Align::Top)),
        ("Align Middle", Command::Align(Align::Middle)),
        ("Align Bottom", Command::Align(Align::Bottom)),
        ("Auto Align & Space", Command::AutoAlignSpace),
        ("Space Shapes Horizontally", Command::Distribute(Axis::Horizontal)),
        ("Space Shapes Vertically", Command::Distribute(Axis::Vertical)),
        ("Bring to Front", Command::BringToFront),
        ("Send to Back", Command::SendToBack),
        ("Group", Command::Group),
        ("Ungroup", Command::Ungroup),
        ("Flip Horizontal", Command::FlipHorizontal),
        ("Flip Vertical", Command::FlipVertical),
        ("Rotate Right 90°", Command::Rotate(90.0)),
        ("Rotate Left 90°", Command::Rotate(-90.0)),
        ("Copy", Command::Copy),
        ("Cut", Command::Cut),
        ("Paste", Command::Paste),
        ("Duplicate", Command::Duplicate),
        ("Delete", Command::Delete),
        ("Select All", Command::SelectAll),
        ("Undo", Command::Undo),
        ("Redo", Command::Redo),
        ("Format Painter", Command::FormatPainter),
        ("Pointer Tool", Command::SetTool(Tool::Select)),
        ("Connector", Command::SetTool(Tool::Connector(Routing::Dynamic))),
        ("Text Tool", Command::SetTool(Tool::Text)),
        ("Connection Point Tool", Command::SetTool(Tool::ConnectionPoint)),
        ("Insert Text Box", Command::AddShape(ShapeKind::TextBox)),
        ("Insert Container", Command::AddShape(ShapeKind::Container)),
        ("Insert Callout", Command::AddShape(ShapeKind::Callout)),
        ("Insert Picture", Command::InsertPicture),
        ("Borders & Titles", Command::BordersAndTitles),
        ("New Page", Command::AddPage),
        ("Background Page", Command::AddBackgroundPage),
        ("Page Setup", Command::PageSetup),
        ("Ruler & Grid", Command::RulerGrid),
        ("Rulers", Command::ToggleRulers),
        ("Grid", Command::ToggleGrid),
        ("Guides", Command::ToggleGuides),
        ("Page Breaks", Command::TogglePageBreaks),
        ("Presentation Mode", Command::TogglePresentation),
        ("Shapes Window", Command::ToggleShapesWindow),
        ("Format Shape", Command::TogglePane(Pane::Format)),
        ("Size & Position", Command::TogglePane(Pane::SizePosition)),
        ("Shape Data", Command::TogglePane(Pane::ShapeData)),
        ("Layers", Command::TogglePane(Pane::Layers)),
        ("Pan & Zoom", Command::TogglePanZoom),
        ("Find", Command::OpenFind),
        ("Replace", Command::OpenFind),
        ("Shape Reports", Command::ShapeReport),
        ("Zoom In", Command::ZoomIn),
        ("Zoom Out", Command::ZoomOut),
        ("Zoom 100%", Command::ZoomReset),
        ("Fit Page", Command::ZoomFit),
        ("New Drawing", Command::New),
        ("Open", Command::Open),
        ("Save", Command::Save),
        ("Save As", Command::SaveAs),
        ("Print", Command::OpenBackstage(Backstage::Print)),
        ("Export SVG", Command::ExportSvg),
        ("Export PNG", Command::ExportPng),
        ("Export PDF", Command::ExportPdf),
    ]
}

/// Tell Me matches: every word typed must start a word of the name
/// (or appear in it), best (prefix) matches first.
pub fn tell_me_matches(query: &str) -> Vec<(&'static str, Command)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<(usize, &'static str, Command)> = tell_me_commands()
        .into_iter()
        .filter_map(|(name, c)| {
            let n = name.to_lowercase();
            let all = q.split_whitespace().all(|w| n.contains(w));
            all.then(|| (if n.starts_with(&q) { 0 } else { 1 }, name, c))
        })
        .collect();
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|(_, n, c)| (n, c)).take(8).collect()
}

/// A 22x22 Quick Access button.
fn qat(ui: &mut Ui, key: &str, icon: Icon, enabled: bool, on: bool, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), if enabled { Sense::click() } else { Sense::hover() });
    remember(ui.ctx(), &format!("qat:{key}"), r);
    if enabled && (resp.hovered() || on) {
        ui.painter().rect_filled(r, 2.0, if on { Color32::from_rgb(200, 220, 242) } else { Color32::from_rgb(225, 236, 249) });
    }
    icons::draw(ui.painter(), icon, r.shrink(3.0), if enabled { INK } else { Color32::from_gray(175) });
    resp.on_hover_text(tip).clicked()
}

impl DiagramApp {
    pub(super) fn title_strip(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, STRIP);
        let ctx = ui.ctx().clone();
        let can_undo = self.editor.history.can_undo();
        let can_redo = self.editor.history.can_redo();

        // Left: glyph + Quick Access Toolbar.
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(6.0);
            let (g, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            match &self.risol_logo {
                Some(tex) => {
                    ui.painter().image(tex.id(), g, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => icons::draw(ui.painter(), Icon::App, g, ACCENT),
            }
            ui.add_space(8.0);
            if self.qat_items[0] && qat(ui, "save", Icon::Save, true, false, "Save (Ctrl+S)") {
                cmds.push(Command::Save);
            }
            if self.qat_items[1] && qat(ui, "undo", Icon::Undo, can_undo, false, "Undo (Ctrl+Z)") {
                cmds.push(Command::Undo);
            }
            if self.qat_items[2] && qat(ui, "redo", Icon::Redo, can_redo, false, "Redo (Ctrl+Y)") {
                cmds.push(Command::Redo);
            }
            if self.qat_items[3] && qat(ui, "touch", Icon::Touch, true, self.touch, "Touch/Mouse mode: more space between commands") {
                let t = !self.touch;
                self.set_touch(&ctx, t);
            }
            // Customise chevron.
            let (r, resp) = ui.allocate_exact_size(vec2(14.0, 22.0), Sense::click());
            remember(&ctx, "qat:customize", r);
            if resp.hovered() {
                ui.painter().rect_filled(r, 2.0, Color32::from_rgb(225, 236, 249));
            }
            ui.painter().line_segment([r.center() + vec2(-3.0, -4.0), r.center() + vec2(3.0, -4.0)], Stroke::new(1.0, INK));
            icons::chevron(ui.painter(), r.center() + vec2(0.0, 1.0), 6.0, INK);
            let resp = resp.on_hover_text("Customise Quick Access Toolbar");
            let id = ui.make_persistent_id("qat-menu");
            if resp.clicked() {
                ui.memory_mut(|m| m.toggle_popup(id));
            }
            egui::popup_below_widget(ui, id, &resp, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
                ui.set_min_width(200.0);
                ui.label(egui::RichText::new("Customise Quick Access Toolbar").small().color(CAPTION));
                for (i, name) in ["Save", "Undo", "Redo", "Touch/Mouse Mode"].iter().enumerate() {
                    ui.checkbox(&mut self.qat_items[i], *name);
                }
            });
        });

        // Centre: document title.
        let title = format!("{}{} — {}", self.doc_title(), if self.editor.dirty { "*" } else { "" }, self.app_name());
        let tr = ui.painter().text(full.center(), Align2::CENTER_CENTER, &title, FontId::proportional(12.0), Color32::from_rgb(68, 68, 68));
        remember(&ctx, "title-text", tr);

        // Right: Tell Me box (~180 x 20).
        let tm = Rect::from_min_size(pos2(full.right() - 196.0, full.center().y - 10.0), vec2(180.0, 20.0));
        remember(&ctx, "tell-me", tm);
        let mut te_resp: Option<egui::Response> = None;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(tm));
        let focused_before = child.memory(|m| m.has_focus(egui::Id::new("tell-me-edit")));
        egui::Frame::new()
            .fill(if focused_before { Color32::WHITE } else { Color32::from_rgb(250, 250, 250) })
            .stroke(Stroke::new(1.0, if focused_before { ACCENT } else { HAIRLINE }))
            .inner_margin(egui::Margin { left: 22, right: 4, top: 2, bottom: 1 })
            .show(&mut child, |ui| {
                icons::draw(ui.painter(), Icon::Search, Rect::from_min_size(tm.min + vec2(4.0, 3.0), vec2(14.0, 14.0)), CAPTION);
                te_resp = Some(ui.add(
                    egui::TextEdit::singleline(&mut self.tell_me)
                        .id(egui::Id::new("tell-me-edit"))
                        .hint_text("Tell me what you want to do")
                        .frame(false)
                        .desired_width(150.0)
                        .font(FontId::proportional(11.5)),
                ));
            });
        // Enter makes the text box lose focus in the same frame, so look at that too.
        let entered = te_resp.as_ref().is_some_and(|r| r.lost_focus()) && ctx.input(|i| i.key_pressed(Key::Enter));
        let focused = entered || ctx.memory(|m| m.has_focus(egui::Id::new("tell-me-edit")));
        let matches = tell_me_matches(&self.tell_me);
        if !matches.is_empty() && (focused || self.tell_me_hover) {
            let mut run: Option<Command> = None;
            let area = egui::Area::new(egui::Id::new("tell-me-results")).order(egui::Order::Foreground).fixed_pos(tm.left_bottom() + vec2(0.0, 2.0)).show(&ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(tm.width() + 60.0);
                    ui.label(egui::RichText::new("Actions").small().color(CAPTION));
                    for (i, (name, c)) in matches.iter().enumerate() {
                        let r = ui.add(egui::Button::new(*name).frame(false).min_size(vec2(tm.width() + 50.0, 20.0)));
                        remember(ui.ctx(), &format!("tell-me-{i}"), r.rect);
                        if r.clicked() {
                            run = Some(c.clone());
                        }
                    }
                });
            });
            self.tell_me_hover = area.response.hovered() || area.response.contains_pointer();
            if entered {
                run = Some(matches[0].1.clone());
            }
            if let Some(c) = run {
                cmds.push(c);
                self.tell_me.clear();
                self.tell_me_hover = false;
                ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("tell-me-edit")));
            }
        } else {
            self.tell_me_hover = false;
        }
        if focused && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.tell_me.clear();
            ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("tell-me-edit")));
        }
        ui.painter().line_segment([full.left_bottom(), full.right_bottom()], Stroke::new(1.0, Color32::from_rgb(232, 232, 232)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tell_me_finds_align_left_first() {
        let m = tell_me_matches("align left");
        assert_eq!(m[0].0, "Align Left");
        assert!(tell_me_matches("").is_empty());
        assert!(tell_me_matches("zzz").is_empty());
    }
}
