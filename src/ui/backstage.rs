//! The FILE backstage: a full-window view with a coloured command column on
//! the left (back arrow, Info, New, Open, Save, Save As, Print, Export,
//! Options, Close) and the chosen page on the right. Esc or the back arrow
//! returns to the drawing.

use super::app::DiagramApp;
use super::commands::Command;
use super::icons::{self, Icon};
use super::panels::remember;
use super::theme::{ACCENT, CAPTION, HAIRLINE};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backstage {
    Info,
    New,
    Open,
    Print,
    Export,
    Options,
}

impl Backstage {
    fn title(&self) -> &'static str {
        match self {
            Backstage::Info => "Info",
            Backstage::New => "New",
            Backstage::Open => "Open",
            Backstage::Print => "Print",
            Backstage::Export => "Export",
            Backstage::Options => "Options",
        }
    }
}

enum Item {
    Page(Backstage),
    Action(&'static str, Command),
    Gap,
}

const COLUMN_W: f32 = 168.0;

impl DiagramApp {
    pub(super) fn backstage(&mut self, ui: &mut Ui, page: Backstage, cmds: &mut Vec<Command>) {
        let full = ui.max_rect();
        let col = Rect::from_min_size(full.min, vec2(COLUMN_W, full.height()));
        ui.painter().rect_filled(full, 0.0, Color32::WHITE);
        ui.painter().rect_filled(col, 0.0, ACCENT);
        let ctx = ui.ctx().clone();

        // Back arrow.
        let back = Rect::from_min_size(col.min + vec2(18.0, 16.0), vec2(34.0, 34.0));
        let bresp = ui.interact(back, ui.make_persistent_id("backstage-back"), Sense::click()).on_hover_text("Back to the drawing (Esc)");
        remember(&ctx, "backstage-back", back);
        let bc = if bresp.hovered() { Color32::from_rgb(62, 109, 181) } else { ACCENT };
        ui.painter().circle(back.center(), 16.0, bc, Stroke::new(1.5, Color32::WHITE));
        icons::draw(ui.painter(), Icon::Back, back.shrink(8.0), Color32::WHITE);
        if bresp.clicked() {
            cmds.push(Command::CloseBackstage);
        }

        // R24-D: RiSol lists "New" once (the page at the top); FlowDraft keeps "Close" at the bottom.
        let mut items = vec![
            Item::Page(Backstage::Info),
            Item::Page(Backstage::New),
            Item::Page(Backstage::Open),
            Item::Action("Save", Command::Save),
            Item::Action("Save As", Command::SaveAs),
            Item::Page(Backstage::Print),
            Item::Page(Backstage::Export),
            Item::Gap,
            Item::Page(Backstage::Options),
        ];
        if !self.risol {
            items.push(Item::Action("Close", Command::New));
        }
        let mut y = col.top() + 70.0;
        for item in items {
            let (label, this_page) = match &item {
                Item::Page(p) => (p.title(), Some(*p)),
                Item::Action(l, _) => (*l, None),
                Item::Gap => {
                    y += 18.0;
                    ui.painter().line_segment([pos2(col.left() + 16.0, y - 9.0), pos2(col.right() - 16.0, y - 9.0)], Stroke::new(1.0, Color32::from_rgb(90, 128, 186)));
                    continue;
                }
            };
            let r = Rect::from_min_size(pos2(col.left(), y), vec2(COLUMN_W, 36.0));
            let resp = ui.interact(r, ui.make_persistent_id(("backstage", this_page.is_some(), label)), Sense::click());
            remember(&ctx, &format!("backstage-{label}"), r);
            let selected = this_page == Some(page);
            if selected {
                ui.painter().rect_filled(r, 0.0, Color32::from_rgb(25, 66, 128));
            } else if resp.hovered() {
                ui.painter().rect_filled(r, 0.0, Color32::from_rgb(62, 109, 181));
            }
            ui.painter().text(pos2(r.left() + 28.0, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(15.0), Color32::WHITE);
            if resp.clicked() {
                match item {
                    Item::Page(p) => self.backstage = Some(p),
                    Item::Action(_, c) => {
                        cmds.push(Command::CloseBackstage);
                        cmds.push(c);
                    }
                    Item::Gap => {}
                }
            }
            y += 36.0;
        }

        // The page itself.
        let content = Rect::from_min_max(pos2(col.right() + 40.0, full.top() + 24.0), full.max - vec2(24.0, 16.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut child;
        ui.label(RichText::new(page.title()).size(30.0).color(Color32::from_rgb(68, 68, 68)));
        ui.add_space(14.0);
        match page {
            Backstage::Info => self.backstage_info(ui),
            Backstage::New => {
                if self.risol {
                    ui.horizontal_wrapped(|ui| {
                        for (label, icon, cmd, key, primary) in [
                            ("New Simulation", Icon::New, Command::NewSimulation, "backstage-new-sim", true),
                            ("Open file…", Icon::Open, Command::Open, "backstage-new-open", false),
                        ] {
                            let (r, resp) = ui.allocate_exact_size(vec2(164.0, 128.0), Sense::click());
                            remember(ui.ctx(), key, r);
                            let p = ui.painter();
                            let bg = if resp.hovered() {
                                Color32::from_rgb(225, 236, 249)
                            } else if primary {
                                Color32::from_rgb(240, 246, 255)
                            } else {
                                Color32::from_rgb(248, 248, 248)
                            };
                            let stroke_col = if resp.hovered() || primary { ACCENT } else { HAIRLINE };
                            p.rect_filled(r, 4.0, bg);
                            p.rect_stroke(r, 4.0, Stroke::new(if primary { 1.5_f32 } else { 1.0_f32 }, stroke_col), egui::StrokeKind::Inside);
                            icons::draw(p, icon, Rect::from_center_size(r.center() - vec2(0.0, 14.0), vec2(48.0, 48.0)), if primary { ACCENT } else { Color32::from_gray(90) });
                            p.text(pos2(r.center().x, r.bottom() - 20.0), Align2::CENTER_CENTER, label, FontId::proportional(13.5), Color32::from_gray(40));
                            if resp.clicked() {
                                cmds.push(Command::CloseBackstage);
                                cmds.push(cmd);
                            }
                            ui.add_space(12.0);
                        }
                    });
                    ui.add_space(12.0);
                    ui.label(RichText::new("Recent").size(15.0).strong());
                    ui.add_space(4.0);
                    if self.recent_files.is_empty() {
                        ui.label(RichText::new("No recent simulations yet.").small().color(CAPTION));
                    } else {
                        for (idx, path) in self.recent_files.iter().enumerate() {
                            let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string());
                            let sub = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                            if big_button(ui, Icon::Open, &name, &sub) {
                                cmds.push(Command::CloseBackstage);
                                cmds.push(Command::OpenRecent(idx));
                            }
                        }
                    }
                    ui.add_space(12.0);
                    ui.label(RichText::new("Examples").size(15.0).strong());
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for (label, ex, key) in [
                            ("Feed-Pump-Heater-Flash", flowdraft::example::RisolExample::FeedPumpHeaterFlash, "backstage-new-risol-flash"),
                            ("Depropanizer", flowdraft::example::RisolExample::Depropanizer, "backstage-new-risol-depropanizer"),
                            ("Gas Compression", flowdraft::example::RisolExample::GasCompression, "backstage-new-risol-compression"),
                            ("Two Columns", flowdraft::example::RisolExample::TwoColumns, "backstage-new-risol-two-columns"),
                            ("Gas Processing", flowdraft::example::RisolExample::GasProcessing, "backstage-new-risol-gas-site"),
                            ("Oil Column", flowdraft::example::RisolExample::OilColumn, "backstage-new-risol-oil-column"),
                        ] {
                            let (r, resp) = ui.allocate_exact_size(vec2(160.0, 118.0), Sense::click());
                            remember(ui.ctx(), key, r);
                            let p = ui.painter();
                            p.rect_filled(r, 3.0, if resp.hovered() { Color32::from_rgb(225, 236, 249) } else { Color32::from_rgb(248, 248, 248) });
                            p.rect_stroke(r, 3.0, Stroke::new(1.0_f32, if resp.hovered() { ACCENT } else { HAIRLINE }), egui::StrokeKind::Inside);
                            icons::draw(p, Icon::Open, Rect::from_center_size(r.center() - vec2(0.0, 12.0), vec2(40.0, 40.0)), Color32::from_gray(90));
                            p.text(pos2(r.center().x, r.bottom() - 18.0), Align2::CENTER_CENTER, label, FontId::proportional(12.5), Color32::from_gray(50));
                            if resp.clicked() {
                                cmds.push(Command::CloseBackstage);
                                cmds.push(Command::OpenRisolExample(ex));
                            }
                            ui.add_space(10.0);
                        }
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        for (label, icon, cmd, key) in [
                            ("New Simulation", Icon::New, Command::NewSimulation, "backstage-new-sim"),
                            ("Open file…", Icon::Open, Command::Open, "backstage-new-open"),
                            ("Blank drawing", Icon::New, Command::New, "backstage-new-blank"),
                            ("Example diagram", Icon::Open, Command::OpenExample, "backstage-new-example"),
                            ("RiSol: flash", Icon::Open, Command::OpenRisolExample(flowdraft::example::RisolExample::FeedPumpHeaterFlash), "backstage-new-risol-flash"),
                            ("RiSol: depropanizer", Icon::Open, Command::OpenRisolExample(flowdraft::example::RisolExample::Depropanizer), "backstage-new-risol-depropanizer"),
                            ("RiSol: gas compression", Icon::Open, Command::OpenRisolExample(flowdraft::example::RisolExample::GasCompression), "backstage-new-risol-compression"),
                            ("RiSol: two columns", Icon::Open, Command::OpenRisolExample(flowdraft::example::RisolExample::TwoColumns), "backstage-new-risol-two-columns"),
                            ("RiSol: gas site", Icon::Open, Command::OpenRisolExample(flowdraft::example::RisolExample::GasProcessing), "backstage-new-risol-gas-site"),
                            ("RiSol: oil column", Icon::Open, Command::OpenRisolExample(flowdraft::example::RisolExample::OilColumn), "backstage-new-risol-oil-column"),
                        ] {
                            let (r, resp) = ui.allocate_exact_size(vec2(150.0, 150.0), Sense::click());
                            remember(ui.ctx(), key, r);
                            let p = ui.painter();
                            p.rect_filled(r, 2.0, if resp.hovered() { Color32::from_rgb(225, 236, 249) } else { Color32::from_rgb(248, 248, 248) });
                            p.rect_stroke(r, 2.0, Stroke::new(1.0_f32, if resp.hovered() { ACCENT } else { HAIRLINE }), egui::StrokeKind::Inside);
                            icons::draw(p, icon, Rect::from_center_size(r.center() - vec2(0.0, 14.0), vec2(56.0, 56.0)), Color32::from_gray(90));
                            p.text(pos2(r.center().x, r.bottom() - 20.0), Align2::CENTER_CENTER, label, FontId::proportional(13.0), Color32::from_gray(50));
                            if resp.clicked() {
                                cmds.push(Command::CloseBackstage);
                                cmds.push(cmd);
                            }
                            ui.add_space(12.0);
                        }
                    });
                }
            }
            Backstage::Open => {
                let open_tip = if self.risol { "Open a RiSol simulation (.json)" } else { "Open a FlowDraft diagram (.json)" };
                if big_button(ui, Icon::Open, "Browse…", open_tip) {
                    cmds.push(Command::CloseBackstage);
                    cmds.push(Command::Open);
                }
                if !self.risol && big_button(ui, Icon::New, "Example diagram", "The built-in example with a P&ID page") {
                    cmds.push(Command::CloseBackstage);
                    cmds.push(Command::OpenExample);
                }
                if !self.recent_files.is_empty() {
                    ui.add_space(12.0);
                    ui.label(RichText::new("Recent").color(CAPTION));
                    for (idx, path) in self.recent_files.iter().enumerate() {
                        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| path.display().to_string());
                        let sub = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
                        if big_button(ui, Icon::Open, &name, &sub) {
                            cmds.push(Command::CloseBackstage);
                            cmds.push(Command::OpenRecent(idx));
                        }
                    }
                }
                if let Some(p) = &self.path {
                    ui.add_space(12.0);
                    ui.label(RichText::new("Current file").color(CAPTION));
                    ui.label(p.display().to_string());
                }
            }
            Backstage::Print => {
                let msg = if self.risol {
                    "RiSol makes a PDF and opens it in your PDF viewer, where you choose the printer."
                } else {
                    "FlowDraft makes a PDF and opens it in your PDF viewer, where you choose the printer."
                };
                ui.label(RichText::new(msg).color(CAPTION));
                ui.add_space(8.0);
                if self.print_page(ui) {
                    cmds.push(Command::CloseBackstage);
                }
            }
            Backstage::Export => {
                for (label, tip, cmd) in [
                    ("Page as SVG…", "Vector picture of the whole sheet", Command::ExportSvg),
                    ("Page as PNG…", "Picture of the whole sheet at 2x resolution", Command::ExportPng),
                    ("All pages as PDF…", "One PDF page per drawing page", Command::ExportPdf),
                ] {
                    if big_button(ui, Icon::Export, label, tip) {
                        cmds.push(Command::CloseBackstage);
                        cmds.push(cmd);
                    }
                }
            }
            Backstage::Options => {
                ui.label(RichText::new("General").strong());
                let mut touch = self.touch;
                if ui.checkbox(&mut touch, "Touch mode (more space between commands)").changed() {
                    self.set_touch(&ctx, touch);
                }
                ui.checkbox(&mut self.canvas.snap, "Snap to grid");
                ui.checkbox(&mut self.canvas.smart_guides, "Dynamic grid hints while dragging");
                ui.checkbox(&mut self.canvas.autoconnect, "AutoConnect arrows");
                ui.add_space(8.0);
                ui.label(RichText::new("Stencils").strong());
                ui.label(RichText::new(self.stencils.status()).color(CAPTION));
                ui.horizontal(|ui| {
                    if ui.button("Reload stencil folder").clicked() {
                        cmds.push(Command::ReloadStencils);
                    }
                    if ui.button("Choose stencil folder…").clicked() {
                        cmds.push(Command::ChooseStencilFolder);
                    }
                });
                ui.add_space(8.0);
                if ui.button(if self.risol { "Exit RiSol" } else { "Exit FlowDraft" }).clicked() {
                    cmds.push(Command::Exit);
                }
            }
        }
    }

    fn backstage_info(&mut self, ui: &mut Ui) {
        let doc = &self.editor.doc;
        let shapes: usize = doc.pages.iter().map(|p| p.shapes.len()).sum();
        let lines: usize = doc.pages.iter().map(|p| p.connectors.len()).sum();
        egui::Grid::new("backstage-info").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
            for (k, v) in [
                ("Name", self.doc_title()),
                ("Location", self.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Not saved yet".into())),
                ("Pages", doc.pages.len().to_string()),
                ("Shapes", shapes.to_string()),
                ("Lines", lines.to_string()),
                ("Changes", if self.editor.dirty { "Not saved".into() } else { "All saved".into() }),
                ("Page size", doc.pages[self.editor.page_index()].setup.paper_label()),
            ] {
                ui.label(RichText::new(k).color(CAPTION));
                ui.label(v);
                ui.end_row();
            }
        });
        ui.add_space(20.0);
        ui.label(RichText::new(if self.risol { "About RiSol" } else { "About RiSol & FlowDraft" }).size(16.0).strong());
        ui.add_space(6.0);
        egui::Grid::new("backstage-about-risol").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
            for (k, v) in [
                ("Application", if self.risol { "RiSol Process Simulator" } else { "FlowDraft (with RiSol process mode)" }),
                ("Contract", "risol-model v2 / risol-results v2 (SI internal)"),
                ("Property package", doc.environment.property_package.as_str()),
                ("Display unit set", doc.unit_set.as_str()),
                ("Thermo & data", "Open sources & SimData catalog (Peng-Robinson, SRK, NRTL)"),
            ] {
                ui.label(RichText::new(k).color(CAPTION));
                ui.label(v);
                ui.end_row();
            }
        });
    }
}

fn big_button(ui: &mut Ui, icon: Icon, label: &str, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(360.0, 52.0), Sense::click());
    remember(ui.ctx(), &format!("backstage-btn-{label}"), r);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 2.0, Color32::from_rgb(225, 236, 249));
    }
    icons::draw(p, icon, Rect::from_min_size(r.min + vec2(10.0, 10.0), vec2(32.0, 32.0)), Color32::from_gray(80));
    p.text(pos2(r.left() + 56.0, r.top() + 17.0), Align2::LEFT_CENTER, label, FontId::proportional(14.0), Color32::from_gray(40));
    p.text(pos2(r.left() + 56.0, r.top() + 36.0), Align2::LEFT_CENTER, tip, FontId::proportional(11.0), CAPTION);
    ui.add_space(4.0);
    resp.clicked()
}
