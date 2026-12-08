//! Side panels: the shape library (left), properties (right) and page tabs.

use super::canvas::Canvas;
use super::commands::{Command, Tool};
use super::stencils::Stencils;
use super::theme::*;
use eframe::egui::{self, vec2, Color32, CursorIcon, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use flowdraft::editor::{Align, Axis};
use flowdraft::geometry::{Point, Vec2};
use flowdraft::model::*;
use flowdraft::Editor;

// ----------------------------------------------------------------------
// Shape library
// ----------------------------------------------------------------------

fn shape_icon(painter: &egui::Painter, kind: &ShapeKind, area: Rect, color: Color32) {
    let base = kind.default_size();
    let k = (area.width() / base.x).min(area.height() / base.y);
    let mut s = Shape::new(ItemId(0), kind.clone(), Point::new(0.0, 0.0));
    s.size = base * k;
    let c = area.center();
    let pts: Vec<Pos2> = s.outline().into_iter().map(|p| c + vec2(p.x, p.y)).collect();
    if *kind == ShapeKind::TextBox {
        let mut frame = pts.clone();
        frame.push(frame[0]);
        painter.extend(egui::Shape::dashed_line(&frame, stroke(1.0, Color32::from_gray(150)), 3.0, 2.0));
        painter.text(c, egui::Align2::CENTER_CENTER, "Abc", FontId::proportional(15.0), Color32::from_gray(40));
    } else {
        painter.add(egui::Shape::convex_polygon(pts.clone(), Color32::from_rgb(222, 235, 250), Stroke::NONE));
        painter.add(egui::Shape::closed_line(pts, stroke(1.5, color)));
    }
}

pub(super) fn tile(ui: &mut Ui, size: egui::Vec2, selected: bool, label: &str, paint: impl FnOnce(&egui::Painter, Rect)) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let bg = if selected {
        Color32::from_rgb(204, 228, 247)
    } else if resp.hovered() {
        Color32::from_rgb(229, 241, 251)
    } else {
        Color32::WHITE
    };
    painter.rect_filled(rect, 4.0, bg);
    let border = if selected { ACCENT } else { Color32::from_gray(215) };
    painter.rect_stroke(rect, 4.0, stroke(1.0, border), StrokeKind::Inside);
    let icon = Rect::from_min_max(rect.min + vec2(8.0, 5.0), Pos2::new(rect.max.x - 8.0, rect.max.y - 24.0));
    paint(&painter, icon);
    let g = painter.layout(label.to_string(), FontId::proportional(9.5), Color32::from_gray(50), (rect.width() - 6.0).max(20.0));
    let tx = rect.center().x - g.size().x * 0.5;
    let ty = (rect.max.y - 23.0 + (21.0 - g.size().y) * 0.5).max(icon.bottom() + 1.0);
    painter.galley(Pos2::new(tx, ty), g, Color32::from_gray(50));
    resp
}

/// A master as a tile (icon view) or as a 26 px row with a 24 px icon and
/// the full name (list view).
pub(super) fn item_widget(ui: &mut Ui, list: bool, size: egui::Vec2, selected: bool, label: &str, paint: impl FnOnce(&egui::Painter, Rect)) -> egui::Response {
    if !list {
        return tile(ui, size, selected, &short_label(label, 9), paint);
    }
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let bg = if selected {
        Color32::from_rgb(204, 228, 247)
    } else if resp.hovered() {
        Color32::from_rgb(229, 241, 251)
    } else {
        Color32::TRANSPARENT
    };
    painter.rect_filled(rect, 0.0, bg);
    paint(&painter, Rect::from_min_size(rect.min + vec2(6.0, 1.0), vec2(24.0, 24.0)));
    painter.text(Pos2::new(rect.min.x + 38.0, rect.center().y), egui::Align2::LEFT_CENTER, label, FontId::proportional(12.0), Color32::from_gray(30));
    if selected {
        painter.rect_stroke(rect, 0.0, stroke(1.0, ACCENT), StrokeKind::Inside);
    }
    resp
}

/// A 3-column grid of tiles, or a plain list of rows.
pub(super) fn grid_or_list(ui: &mut Ui, list: bool, id: &str, add: impl FnOnce(&mut Ui)) {
    if list {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui)
        });
    } else {
        egui::Grid::new(id).spacing(vec2(4.0, 4.0)).show(ui, add);
    }
}

/// Remember where a widget is (used by the developer self-test to click it).
pub fn remember(ctx: &egui::Context, name: &str, rect: Rect) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(format!("ui:{name}")), rect));
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().strong().color(Color32::from_gray(90)));
}

pub(super) fn short_label(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        name.to_string()
    } else {
        format!("{}…", name.chars().take(max - 1).collect::<String>().trim_end())
    }
}

fn preset_icon(p: &egui::Painter, r: Rect, preset: ConnectorPreset) {
    let y = r.center().y;
    let (a, b) = (Pos2::new(r.min.x + 4.0, y), Pos2::new(r.max.x - 4.0, y));
    let c = Color32::from_gray(30);
    let mut probe = Connector::new(
        ItemId(0),
        Endpoint::Free { at: Point::ZERO },
        Endpoint::Free { at: Point::new(1.0, 0.0) },
        Routing::Straight,
    );
    preset.apply(&mut probe);
    let w = probe.style.stroke_width.max(1.0);
    match probe.style.line_style.dash_pattern(1.0) {
        Some((d, g)) => p.extend(egui::Shape::dashed_line(&[a, b], stroke(w, c), d, g)),
        None => {
            p.line_segment([a, b], stroke(w, c));
        }
    }
    let n = probe.style.line_style.hatch_count();
    for k in 0..n {
        let x = r.center().x + (k as f32 - (n as f32 - 1.0) * 0.5) * 5.0;
        p.line_segment([Pos2::new(x - 2.0, y + 4.0), Pos2::new(x + 2.0, y - 4.0)], stroke(1.0, c));
    }
    if probe.end_arrow == ArrowHead::Filled {
        p.add(egui::Shape::convex_polygon(
            vec![b, b + vec2(-7.0, -3.5), b + vec2(-7.0, 3.5)],
            c,
            Stroke::NONE,
        ));
    }
}

/// Quick Shapes: basic shapes, connector tools and line types, sized to
/// the Shapes window's width (`tile_w` per tile, three per row).
pub fn quick_shapes(ui: &mut Ui, canvas: &mut Canvas, cmds: &mut Vec<Command>, tile_w: f32, list: bool) {
    let ctx = ui.ctx().clone();
    let tile_size = vec2(tile_w, 58.0);
    grid_or_list(ui, list, "quick-basic", |ui| {
        for (i, kind) in ShapeKind::BASIC.iter().enumerate() {
            let label = match kind {
                ShapeKind::RoundedRectangle if !list => "Rounded".to_string(),
                k => k.label(),
            };
            let resp = item_widget(ui, list, tile_size, false, &label, |p, r| shape_icon(p, kind, r, Color32::from_rgb(46, 84, 130)))
                .on_hover_text(format!("{}: drag onto the page, or click to add", kind.label()))
                .on_hover_cursor(CursorIcon::Grab);
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(format!("library-tile-{kind:?}")), resp.rect));
            if resp.drag_started() {
                canvas.lib_drag = Some(Shape::new(ItemId(0), kind.clone(), Point::ZERO));
            }
            if resp.clicked() {
                cmds.push(Command::AddShape(kind.clone()));
            }
            if i % 3 == 2 {
                ui.end_row();
            }
        }
        for routing in Routing::ALL {
            let selected = canvas.tool == Tool::Connector(routing);
            let label = match routing {
                Routing::Straight => "Straight",
                Routing::Orthogonal => "Elbow",
                Routing::Dynamic => "Dynamic",
            };
            let resp = item_widget(ui, list, tile_size, selected, label, |p, r| {
                let s = stroke(1.8, Color32::from_gray(40));
                let (a, b) = (r.left_bottom() + vec2(2.0, -2.0), r.right_top() + vec2(-2.0, 2.0));
                let pts: Vec<Pos2> = match routing {
                    Routing::Straight => vec![a, b],
                    Routing::Orthogonal => {
                        let mx = r.center().x;
                        vec![a, Pos2::new(mx, a.y), Pos2::new(mx, b.y), b]
                    }
                    Routing::Dynamic => {
                        let my = r.center().y;
                        vec![a, Pos2::new(a.x + 6.0, a.y), Pos2::new(a.x + 6.0, my), Pos2::new(b.x - 6.0, my), Pos2::new(b.x - 6.0, b.y), b]
                    }
                };
                let dir = (b - pts[pts.len() - 2]).normalized();
                let n = vec2(-dir.y, dir.x);
                let base = b - dir * 7.0;
                p.add(egui::Shape::line(pts, s));
                p.add(egui::Shape::convex_polygon(vec![b, base + n * 3.5, base - n * 3.5], Color32::from_gray(40), Stroke::NONE));
            })
            .on_hover_text(match routing {
                Routing::Dynamic => "Dynamic connector: routes around shapes; drop it on a shape to glue to the whole shape.",
                _ => "Connector tool: drag from shape to shape. Lines stay glued when shapes move. Esc returns to Select.",
            });
            remember(&ctx, &format!("connector-{label}"), resp.rect);
            if resp.clicked() {
                let tool = if selected { Tool::Select } else { Tool::Connector(routing) };
                cmds.push(Command::SetTool(tool));
            }
        }
        ui.end_row();
    });
    ui.add_space(4.0);
    for preset in ConnectorPreset::ALL {
        let selected = canvas.preset == Some(preset);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
        let bg = if selected {
            Color32::from_rgb(204, 228, 247)
        } else if resp.hovered() {
            Color32::from_rgb(229, 241, 251)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 3.0, bg);
        let icon = Rect::from_min_size(rect.min + vec2(4.0, 0.0), vec2(54.0, rect.height()));
        preset_icon(ui.painter(), icon, preset);
        ui.painter().with_clip_rect(rect).text(
            Pos2::new(icon.max.x + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            preset.label(),
            FontId::proportional(12.0),
            Color32::from_gray(40),
        );
        let resp = resp.on_hover_text("Draw new connectors as this line type (selected lines change too)");
        if resp.clicked() {
            cmds.push(Command::SetPreset(if selected { None } else { Some(preset) }));
        }
    }
    // Streams of a flowsheet: material and energy.
    for (role, label) in [(flowdraft::process::StreamRole::Material, "Material stream"), (flowdraft::process::StreamRole::Energy, "Energy stream")] {
        let selected = canvas.stream_role == Some(role) && matches!(canvas.tool, Tool::Connector(_));
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
        let bg = if selected {
            Color32::from_rgb(204, 228, 247)
        } else if resp.hovered() {
            Color32::from_rgb(229, 241, 251)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 3.0, bg);
        let colour = to_c32(if role == flowdraft::process::StreamRole::Material { flowdraft::process::MATERIAL_COLOR } else { flowdraft::process::ENERGY_COLOR });
        let y = rect.center().y;
        let (a, b) = (Pos2::new(rect.min.x + 8.0, y), Pos2::new(rect.min.x + 54.0, y));
        ui.painter().line_segment([a, b], stroke(2.0, colour));
        ui.painter().add(egui::Shape::convex_polygon(vec![b + vec2(4.0, 0.0), b + vec2(-5.0, -4.0), b + vec2(-5.0, 4.0)], colour, Stroke::NONE));
        ui.painter().with_clip_rect(rect).text(Pos2::new(rect.min.x + 62.0, y), egui::Align2::LEFT_CENTER, label, FontId::proportional(12.0), Color32::from_gray(40));
        remember(&ctx, &format!("stream-tile-{}", role.as_str()), rect);
        if resp.on_hover_text("Draw streams: drag from an outlet port to an inlet port").clicked() {
            cmds.push(Command::SetStreamRole(if selected { None } else { Some(role) }));
        }
    }
}

#[allow(dead_code)]
pub fn library(ui: &mut Ui, canvas: &mut Canvas, stencils: &mut Stencils, cmds: &mut Vec<Command>) {
    let ctx = ui.ctx().clone();
    ui.add_space(6.0);
    heading(ui, "SHAPES");
    ui.add_space(2.0);
    let tile_size = vec2(((ui.available_width() - 12.0) / 3.0).floor().min(62.0), 58.0);
    egui::Grid::new("shape-library").spacing(vec2(6.0, 6.0)).show(ui, |ui| {
        for (i, kind) in ShapeKind::BASIC.iter().enumerate() {
            let label = match kind {
                ShapeKind::RoundedRectangle => "Rounded".to_string(),
                k => k.label(),
            };
            let resp = tile(ui, tile_size, false, &label, |p, r| shape_icon(p, kind, r, Color32::from_rgb(46, 84, 130)))
                .on_hover_text(format!("{}: drag onto the page, or click to add", kind.label()))
                .on_hover_cursor(CursorIcon::Grab);
            // Remember where each tile is (used by the developer smoke test).
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(format!("library-tile-{kind:?}")), resp.rect));
            if resp.drag_started() {
                canvas.lib_drag = Some(Shape::new(ItemId(0), kind.clone(), Point::ZERO));
            }
            if resp.clicked() {
                cmds.push(Command::AddShape(kind.clone()));
            }
            if i % 3 == 2 {
                ui.end_row();
            }
        }
    });

    ui.add_space(10.0);
    heading(ui, "CONNECTORS");
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        for routing in Routing::ALL {
            let selected = canvas.tool == Tool::Connector(routing);
            let label = routing.label();
            let resp = tile(ui, vec2(64.0, 50.0), selected, label, |p, r| {
                let s = stroke(1.8, Color32::from_gray(40));
                let (a, b) = (r.left_bottom() + vec2(4.0, -2.0), r.right_top() + vec2(-4.0, 2.0));
                let pts: Vec<Pos2> = match routing {
                    Routing::Straight => vec![a, b],
                    Routing::Orthogonal => {
                        let mx = r.center().x;
                        vec![a, Pos2::new(mx, a.y), Pos2::new(mx, b.y), b]
                    }
                    // Dynamic: a smooth S-curve, drawn to look like it goes around something.
                    Routing::Dynamic => (0..=16)
                        .map(|i| {
                            let t = i as f32 / 16.0;
                            let x = a.x + (b.x - a.x) * t;
                            let y = a.y + (b.y - a.y) * t + (t * std::f32::consts::TAU).sin() * (r.height() * 0.35);
                            Pos2::new(x, y)
                        })
                        .collect(),
                };
                let dir = (b - pts[pts.len() - 2]).normalized();
                let n = vec2(-dir.y, dir.x);
                let base = b - dir * 8.0;
                p.add(egui::Shape::line(pts, s));
                p.add(egui::Shape::convex_polygon(vec![b, base + n * 4.0, base - n * 4.0], Color32::from_gray(40), Stroke::NONE));
            })
            .on_hover_text("Connector tool: drag from shape to shape. Lines stay glued when shapes move. Esc returns to Select.");
            if resp.clicked() {
                let tool = if selected { Tool::Select } else { Tool::Connector(routing) };
                cmds.push(Command::SetTool(tool));
            }
        }
    });

    ui.add_space(6.0);
    heading(ui, "LINE TYPES");
    for preset in ConnectorPreset::ALL {
        let selected = canvas.preset == Some(preset);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
        let bg = if selected {
            Color32::from_rgb(204, 228, 247)
        } else if resp.hovered() {
            Color32::from_rgb(229, 241, 251)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 3.0, bg);
        let icon = Rect::from_min_size(rect.min + vec2(4.0, 0.0), vec2(60.0, rect.height()));
        preset_icon(ui.painter(), icon, preset);
        ui.painter().text(
            Pos2::new(icon.max.x + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            preset.label(),
            FontId::proportional(12.0),
            Color32::from_gray(40),
        );
        let resp = resp.on_hover_text("Draw new connectors as this line type (selected lines change too)");
        if resp.clicked() {
            cmds.push(Command::SetPreset(if selected { None } else { Some(preset) }));
        }
    }

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        heading(ui, "STENCILS");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Reload").on_hover_text("Reload the stencil folder").clicked() {
                cmds.push(Command::ReloadStencils);
            }
        });
    });
    ui.add(egui::TextEdit::singleline(&mut stencils.search).hint_text("Search symbols…").desired_width(f32::INFINITY));
    if stencils.lib.is_empty() {
        ui.label(RichText::new("No stencils loaded.").small().color(Color32::from_gray(110)));
        if ui.button("Choose stencil folder…").clicked() {
            cmds.push(Command::ChooseStencilFolder);
        }
    }
    let filter = stencils.search.clone();
    let categories: Vec<String> = stencils.lib.categories().into_iter().map(str::to_string).collect();
    for cat in categories {
        let defs: Vec<flowdraft::stencil::StencilDef> = stencils.lib.search(&cat, &filter).cloned().collect();
        if defs.is_empty() {
            continue;
        }
        let mut header = egui::CollapsingHeader::new(RichText::new(&cat).strong()).id_salt(("stencil-cat", &cat)).default_open(true);
        if !filter.trim().is_empty() {
            header = header.open(Some(true));
        }
        header.show(ui, |ui| {
            // Two tiles per row in whatever width the (indented) body has.
            let tw = ((ui.available_width() - 4.0) / 2.0).floor().clamp(72.0, 112.0);
            let tile_size = vec2(tw, 66.0);
            egui::Grid::new(("stencil-grid", &cat)).spacing(vec2(4.0, 4.0)).show(ui, |ui| {
                for (i, def) in defs.iter().enumerate() {
                    let thumb = stencils.thumbnail(&ctx, def);
                    let aspect = def.default_size.x / def.default_size.y;
                    let resp = tile(ui, tile_size, false, &short_label(&def.name, 34), |p, r| {
                        if let Some(tex) = thumb {
                            let (w, h) = if aspect >= r.width() / r.height() {
                                (r.width(), r.width() / aspect)
                            } else {
                                (r.height() * aspect, r.height())
                            };
                            let img = Rect::from_center_size(r.center(), vec2(w, h));
                            p.image(tex, img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                        }
                    })
                    .on_hover_text(format!("{}\n{}\nDrag onto the page, or click to add", def.name, def.id))
                    .on_hover_cursor(CursorIcon::Grab);
                    remember(&ctx, &format!("stencil-{}", def.id), resp.rect);
                    if resp.drag_started() {
                        canvas.lib_drag = Some(def.make_shape(ItemId(0), Point::ZERO));
                    }
                    if resp.clicked() {
                        cmds.push(Command::AddTemplate(def.make_shape(ItemId(0), Point::ZERO)));
                    }
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        });
    }
    if !stencils.warnings.is_empty() && !stencils.lib.is_empty() {
        ui.label(RichText::new(format!("⚠ {} file(s) skipped", stencils.warnings.len())).small().color(Color32::from_rgb(170, 90, 0)))
            .on_hover_text(stencils.warnings.join("\n"));
    }

    ui.add_space(14.0);
    ui.separator();
    heading(ui, "Tips");
    for tip in [
        "Drag from a blue × on a shape to draw a line",
        "Double-click a shape or line to type text",
        "Wheel: zoom · Middle-drag or Space+drag: pan",
        "Ctrl+click or drag a box to select several",
        "Hold Alt while dragging to ignore the grid",
    ] {
        ui.label(RichText::new(format!("• {tip}")).small().color(Color32::from_gray(100)));
    }
}

// ----------------------------------------------------------------------
// Properties
// ----------------------------------------------------------------------

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).small().strong().color(Color32::from_gray(90)));
    ui.add_space(1.0);
}

fn color_row(ui: &mut Ui, ed: &mut Editor, label: &str, tag: &'static str, value: Color, allow_none: bool, set: fn(&mut Style, Color)) {
    ui.label(label);
    ui.horizontal(|ui| {
        let mut c = to_c32(value);
        if ui.color_edit_button_srgba(&mut c).changed() {
            let v = from_c32(c);
            ed.edit_selected_styles(tag, move |s| set(s, v));
        }
        if allow_none {
            let mut none = value.is_transparent();
            if ui.checkbox(&mut none, "None").changed() {
                let v = if none { Color::TRANSPARENT } else { Color::WHITE };
                ed.edit_selected_styles(tag, move |s| set(s, v));
            }
        }
    });
    ui.end_row();
}

pub fn properties(ui: &mut Ui, ed: &mut Editor, cmds: &mut Vec<Command>) {
    ui.add_space(6.0);
    let sel = ed.selection().to_vec();
    let shapes = ed.selected_shape_ids();
    let conns = ed.selected_connector_ids();

    if sel.is_empty() {
        ui.label(RichText::new("PAGE").small().strong().color(Color32::from_gray(90)));
        let page = ed.page();
        ui.label(RichText::new(&page.name).heading());
        ui.label(format!("{} shapes, {} connectors", page.shapes.len(), page.connectors.len()));
        ui.add_space(10.0);
        ui.label(
            RichText::new("Select a shape or line to change its fill, line, text and size.")
                .color(Color32::from_gray(110)),
        );
        return;
    }

    let title = match (shapes.len(), conns.len()) {
        (1, 0) => ed.page().shape(shapes[0]).map(|s| s.kind.label()).unwrap_or_default(),
        (0, 1) => "Connector".to_string(),
        (s, 0) => format!("{s} shapes"),
        (0, c) => format!("{c} connectors"),
        (s, c) => format!("{s} shapes, {c} connectors"),
    };
    ui.label(RichText::new(title).heading());

    let style = match ed.page().item(sel[0]) {
        Some(ItemRef::Shape(s)) => s.style.clone(),
        Some(ItemRef::Connector(c)) => c.style.clone(),
        None => return,
    };

    section(ui, "STYLE");
    egui::Grid::new("style-grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
        let all_stencils = !shapes.is_empty()
            && shapes.iter().all(|id| matches!(ed.page().shape(*id).map(|s| &s.kind), Some(ShapeKind::Stencil(_))));
        if !shapes.is_empty() && !all_stencils {
            color_row(ui, ed, "Fill", "fill", style.fill, true, |s, c| s.fill = c);
        }
        color_row(ui, ed, "Line color", "stroke", style.stroke, !shapes.is_empty() && conns.is_empty(), |s, c| s.stroke = c);

        ui.label("Line width");
        let mut w = style.stroke_width;
        if ui.add(egui::DragValue::new(&mut w).speed(0.1).range(0.0..=20.0).max_decimals(1).suffix(" px")).changed() {
            ed.edit_selected_styles("width", move |s| s.stroke_width = w);
        }
        ui.end_row();

        ui.label("Line style");
        let mut chosen = None;
        egui::ComboBox::from_id_salt("line-style").selected_text(style.line_style.label()).show_ui(ui, |ui| {
            for ls in LineStyle::ALL {
                if ui.selectable_label(style.line_style == ls, ls.label()).clicked() {
                    chosen = Some(ls);
                }
            }
        });
        if let Some(ls) = chosen {
            ed.edit_selected_styles("line-style", move |s| s.line_style = ls);
        }
        ui.end_row();

        ui.label("Font size");
        let mut f = style.font_size;
        if ui.add(egui::DragValue::new(&mut f).speed(0.2).range(6.0..=96.0).max_decimals(1).suffix(" pt")).changed() {
            ed.edit_selected_styles("font", move |s| s.font_size = f);
        }
        ui.end_row();

        color_row(ui, ed, "Text color", "text-color", style.text_color, false, |s, c| s.text_color = c);
    });

    if !conns.is_empty() {
        let c = ed.page().connector(conns[0]).cloned().unwrap();
        section(ui, "CONNECTOR");
        egui::Grid::new("conn-grid").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
            ui.label("Line type");
            let current = ConnectorPreset::detect(&c);
            let mut chosen = None;
            egui::ComboBox::from_id_salt("line-type")
                .selected_text(current.map(|p| p.label()).unwrap_or("Custom"))
                .show_ui(ui, |ui| {
                    for p in ConnectorPreset::ALL {
                        if ui.selectable_label(current == Some(p), p.label()).clicked() {
                            chosen = Some(p);
                        }
                    }
                });
            if let Some(p) = chosen {
                cmds.push(Command::ApplyPreset(p));
            }
            ui.end_row();
            ui.label("Routing");
            ui.horizontal(|ui| {
                for r in [Routing::Straight, Routing::Orthogonal] {
                    if ui.selectable_label(c.routing == r, r.label()).clicked() && c.routing != r {
                        ed.edit_selected_connectors("routing", move |c| c.routing = r);
                    }
                }
            });
            ui.end_row();
            for (label, current, is_start) in [("Start arrow", c.start_arrow, true), ("End arrow", c.end_arrow, false)] {
                ui.label(label);
                let mut chosen = None;
                egui::ComboBox::from_id_salt(label).selected_text(current.label()).show_ui(ui, |ui| {
                    for a in ArrowHead::ALL {
                        if ui.selectable_label(current == a, a.label()).clicked() {
                            chosen = Some(a);
                        }
                    }
                });
                if let Some(a) = chosen {
                    ed.edit_selected_connectors(label, move |c| {
                        if is_start {
                            c.start_arrow = a
                        } else {
                            c.end_arrow = a
                        }
                    });
                }
                ui.end_row();
            }
        });
        if conns.len() == 1 {
            if ui.button("Reverse direction").clicked() {
                ed.edit_selected_connectors("reverse", |c| {
                    std::mem::swap(&mut c.start, &mut c.end);
                    std::mem::swap(&mut c.start_arrow, &mut c.end_arrow);
                });
            }
        }
    }

    if !shapes.is_empty() {
        let first = ed.page().shape(shapes[0]).map(|s| s.text_pos).unwrap_or_default();
        section(ui, "TEXT POSITION");
        ui.horizontal(|ui| {
            for (tp, label, tip) in [
                (TextPos::Center, "Inside", "Text centred in the shape"),
                (TextPos::Below, "Below", "Tag under the symbol"),
                (TextPos::Instrument, "Tag / loop", "Instrument bubble: letters on top, loop number below"),
            ] {
                if ui.selectable_label(first == tp, label).on_hover_text(tip).clicked() && first != tp {
                    ed.edit_selected_shapes("text-pos", move |s| s.text_pos = tp);
                }
            }
        });
    }

    if sel.len() == 1 && shapes.len() == 1 {
        let s = ed.page().shape(shapes[0]).cloned().unwrap();
        section(ui, "SIZE & POSITION");
        egui::Grid::new("geom-grid").num_columns(4).spacing(vec2(6.0, 6.0)).show(ui, |ui| {
            let (mut x, mut y, mut w, mut h, mut a) = (s.center.x, s.center.y, s.size.x, s.size.y, s.rotation);
            let mut changed = false;
            ui.label("X");
            changed |= ui.add(egui::DragValue::new(&mut x).speed(1.0).max_decimals(1)).changed();
            ui.label("Y");
            changed |= ui.add(egui::DragValue::new(&mut y).speed(1.0).max_decimals(1)).changed();
            ui.end_row();
            ui.label("W");
            changed |= ui.add(egui::DragValue::new(&mut w).speed(1.0).range(MIN_SHAPE_SIZE..=10000.0).max_decimals(1)).changed();
            ui.label("H");
            changed |= ui.add(egui::DragValue::new(&mut h).speed(1.0).range(MIN_SHAPE_SIZE..=10000.0).max_decimals(1)).changed();
            ui.end_row();
            ui.label("Angle");
            changed |= ui.add(egui::DragValue::new(&mut a).speed(1.0).range(-360.0..=360.0).max_decimals(1).suffix("°")).changed();
            ui.end_row();
            if changed {
                ed.set_geometry("geometry", s.id, Point::new(x, y), Vec2::new(w, h), a);
            }
        });
        ui.label(RichText::new("X and Y are the shape's centre.").small().color(Color32::from_gray(120)));
    }

    if sel.len() == 1 {
        let id = sel[0];
        let mut text = match ed.page().item(id) {
            Some(ItemRef::Shape(s)) => s.text.clone(),
            Some(ItemRef::Connector(c)) => c.text.clone(),
            None => String::new(),
        };
        section(ui, "TEXT");
        if ui.add(egui::TextEdit::multiline(&mut text).desired_rows(2).desired_width(f32::INFINITY)).changed() {
            ed.set_text_merged(id, &text);
        }
    }

    section(ui, "ARRANGE");
    let n = shapes.len();
    ui.horizontal_wrapped(|ui| {
        for (a, icon) in [
            (Align::Left, "Left"),
            (Align::Center, "Center"),
            (Align::Right, "Right"),
            (Align::Top, "Top"),
            (Align::Middle, "Middle"),
            (Align::Bottom, "Bottom"),
        ] {
            let r = ui.add_enabled(n >= 2, egui::Button::new(icon).min_size(vec2(68.0, 0.0)));
            remember(ui.ctx(), &format!("align-{icon}"), r.rect);
            if r.on_hover_text(a.label()).clicked() {
                cmds.push(Command::Align(a));
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        let r = ui.add_enabled(n >= 3, egui::Button::new("Distribute H"));
        remember(ui.ctx(), "distribute-H", r.rect);
        if r
            .on_hover_text("Equal horizontal spacing (3+ shapes)")
            .clicked()
        {
            cmds.push(Command::Distribute(Axis::Horizontal));
        }
        let r = ui.add_enabled(n >= 3, egui::Button::new("Distribute V"));
        remember(ui.ctx(), "distribute-V", r.rect);
        if r
            .on_hover_text("Equal vertical spacing (3+ shapes)")
            .clicked()
        {
            cmds.push(Command::Distribute(Axis::Vertical));
        }
    });
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(n >= 1, egui::Button::new("To front")).clicked() {
            cmds.push(Command::BringToFront);
        }
        if ui.add_enabled(n >= 1, egui::Button::new("To back")).clicked() {
            cmds.push(Command::SendToBack);
        }
        if ui.add_enabled(n >= 1, egui::Button::new("Rotate 90°")).on_hover_text("Rotate 90° clockwise").clicked() {
            cmds.push(Command::Rotate(90.0));
        }
    });
    ui.add_space(6.0);
    if ui.button("Delete selection").clicked() {
        cmds.push(Command::Delete);
    }
}

// ----------------------------------------------------------------------
// Page tabs
// ----------------------------------------------------------------------

pub fn page_tabs(ui: &mut Ui, ed: &mut Editor, renaming: &mut Option<(usize, String)>, cmds: &mut Vec<Command>) {
    egui::ScrollArea::horizontal().show(ui, |ui| {
        ui.horizontal(|ui| {
            let current = ed.page_index();
            let count = ed.doc.pages.len();
            // "All pages" opens any page, including background pages.
            let all = ui.menu_button("All pages", |ui| {
                ui.set_min_width(180.0);
                for i in 0..count {
                    let name = ed.doc.pages[i].name.clone();
                    let bg = ed.doc.pages[i].is_background;
                    let text = if bg { format!("{name}  (background)") } else { name.clone() };
                    let r = ui.selectable_label(i == current, text);
                    remember(ui.ctx(), &format!("all-pages-{i}"), r.rect);
                    if r.clicked() {
                        ed.set_page(i);
                        ui.close_menu();
                    }
                }
            });
            remember(ui.ctx(), "all-pages", all.response.rect);
            ui.separator();
            for i in 0..count {
                if let Some((ri, buf)) = renaming.as_mut() {
                    if *ri == i {
                        let r = ui.add(egui::TextEdit::singleline(buf).desired_width(110.0));
                        // Keep asking for focus until the box has it (the opening
                        // double-click can take it away); afterwards, losing focus
                        // (click elsewhere, Enter, Esc) finishes the rename.
                        let flag = egui::Id::new("page-rename-focused");
                        let had = ui.data(|d| d.get_temp::<bool>(flag).unwrap_or(false));
                        let focused = ui.memory(|m| m.has_focus(r.id));
                        if focused {
                            ui.data_mut(|d| d.insert_temp(flag, true));
                        } else if !had {
                            r.request_focus();
                        }
                        let done = (had && !focused) || ui.input(|inp| inp.key_pressed(egui::Key::Enter));
                        if done {
                            ui.data_mut(|d| d.remove::<bool>(flag));
                            let name = buf.clone();
                            *renaming = None;
                            ed.rename_page(i, &name);
                        }
                        continue;
                    }
                }
                let name = ed.doc.pages[i].name.clone();
                let selected = i == current;
                let mut text = RichText::new(&name);
                if ed.doc.pages[i].is_background {
                    text = text.italics();
                }
                let text = if selected { text.strong() } else { text };
                let r = ui.add(egui::Button::new(text).selected(selected).min_size(vec2(70.0, 22.0)));
                remember(ui.ctx(), &format!("page-tab-{i}"), r.rect);
                if r.clicked() {
                    ed.set_page(i);
                }
                if r.double_clicked() {
                    *renaming = Some((i, name.clone()));
                }
                r.on_hover_text("Click to open · double-click to rename · right-click for more").context_menu(|ui| {
                    let b = ui.button("Rename");
                    remember(ui.ctx(), "page-menu-Rename", b.rect);
                    if b.clicked() {
                        *renaming = Some((i, name.clone()));
                        ui.close_menu();
                    }
                    let b = ui.button("Duplicate");
                    remember(ui.ctx(), "page-menu-Duplicate", b.rect);
                    if b.clicked() {
                        cmds.push(Command::DuplicatePage(i));
                        ui.close_menu();
                    }
                    let b = ui.add_enabled(i > 0, egui::Button::new("Move left"));
                    remember(ui.ctx(), "page-menu-Move left", b.rect);
                    if b.clicked() {
                        cmds.push(Command::MovePage(i, -1));
                        ui.close_menu();
                    }
                    let b = ui.add_enabled(i + 1 < count, egui::Button::new("Move right"));
                    remember(ui.ctx(), "page-menu-Move right", b.rect);
                    if b.clicked() {
                        cmds.push(Command::MovePage(i, 1));
                        ui.close_menu();
                    }
                    ui.separator();
                    let b = ui.add_enabled(count > 1, egui::Button::new("Delete page"));
                    remember(ui.ctx(), "page-menu-Delete page", b.rect);
                    if b.clicked() {
                        cmds.push(Command::DeletePage(i));
                        ui.close_menu();
                    }
                });
            }
            let add = ui.button(" + ");
            remember(ui.ctx(), "page-add", add.rect);
            if add.on_hover_text("Add a page").clicked() {
                cmds.push(Command::AddPage);
            }
        });
    });
}
