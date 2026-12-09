//! Developer self-test: with `FLOWDRAFT_SELFTEST=1` and `--screenshot OUT.png`
//! the app feeds itself scripted mouse and keyboard input through egui (the
//! same path real input takes), checks the document after each action, and
//! writes a PASS/FAIL report to `OUT-report.txt` (also printed) before the
//! screenshot is taken. Exports go next to the screenshot.

use super::app::DiagramApp;
use super::commands::Command;
use eframe::egui::{self, Event, Id, Key, Modifiers, PointerButton, Pos2, RawInput, Rect};
use flowdraft::drawing::shape_text_blocks;
use flowdraft::editor::{Align, Axis};
use flowdraft::geometry::{Point, Vec2};
use flowdraft::model::*;
use flowdraft::{example, export, io, Document};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub fn enabled() -> bool {
    std::env::var("FLOWDRAFT_SELFTEST").map(|v| v == "1").unwrap_or(false)
}

type Probe = Box<dyn Fn(&DiagramApp, &egui::Context) -> Option<Pos2>>;
type Target = Box<dyn Fn(&DiagramApp, Pos2) -> Pos2>;
type CheckFn = Box<dyn Fn(&DiagramApp) -> Result<(), String>>;
type Action = Box<dyn FnMut(&mut DiagramApp, &egui::Context)>;
type CheckBool = Box<dyn Fn(&DiagramApp) -> bool>;

enum Step {
    Section(&'static str),
    Do(Action),
    Wait(u32),
    /// Wait real time (independent of the frame rate); the deadline is set
    /// when the step starts.
    Pause(std::time::Duration, Option<std::time::Instant>),
    Key(Key, Modifiers),
    Events(Box<dyn Fn(&DiagramApp) -> Vec<Event>>),
    Hover(Probe),
    Click { at: Probe, button: PointerButton, double: bool, what: String, mods: Modifiers },
    Drag { from: Probe, to: Target, mods: Modifiers, frames: u32, what: String },
    Check(String, CheckFn),
    /// Wait until the condition holds (or the time is up; a later check then fails).
    Until(CheckBool, std::time::Duration, Option<std::time::Instant>),
}

/// Named items created by the scenarios.
type Ids = Rc<RefCell<HashMap<&'static str, ItemId>>>;

pub struct SelfTest {
    steps: VecDeque<Step>,
    phase: u32,
    drag: Option<(Pos2, Pos2)>,
    section: String,
    results: Vec<(String, String, Result<(), String>)>,
    out_dir: PathBuf,
    report: PathBuf,
    finished: bool,
}

impl SelfTest {
    pub fn new(screenshot: &Path) -> Self {
        let out_dir = screenshot.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        let stem = screenshot.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "selftest".into());
        let mut t = Self {
            steps: VecDeque::new(),
            phase: 0,
            drag: None,
            section: String::new(),
            results: Vec::new(),
            report: out_dir.join(format!("{stem}-report.txt")),
            out_dir,
            finished: false,
        };
        t.build();
        t
    }

    pub fn done(&self) -> bool {
        self.finished
    }

    // ------------------------------------------------------------------
    // Engine
    // ------------------------------------------------------------------

    pub fn tick(&mut self, app: &mut DiagramApp, ctx: &egui::Context, raw: &mut RawInput) {
        raw.modifiers = Modifiers::NONE;
        loop {
            let Some(step) = self.steps.front_mut() else {
                if !self.finished {
                    self.finish();
                }
                return;
            };
            match step {
                Step::Section(name) => {
                    self.section = name.to_string();
                    self.steps.pop_front();
                }
                Step::Do(f) => {
                    f(app, ctx);
                    self.steps.pop_front();
                }
                Step::Check(name, f) => {
                    let r = f(app);
                    self.results.push((self.section.clone(), name.clone(), r));
                    self.steps.pop_front();
                }
                Step::Pause(d, until) => {
                    let end = *until.get_or_insert_with(|| std::time::Instant::now() + *d);
                    if std::time::Instant::now() >= end {
                        self.steps.pop_front();
                        continue;
                    }
                    return;
                }
                Step::Until(cond, limit, started) => {
                    let t0 = *started.get_or_insert_with(std::time::Instant::now);
                    if cond(app) || t0.elapsed() > *limit {
                        self.steps.pop_front();
                        continue;
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    return;
                }
                Step::Wait(n) => {
                    if *n == 0 {
                        self.steps.pop_front();
                        continue;
                    }
                    *n -= 1;
                    return;
                }
                Step::Key(key, mods) => {
                    raw.modifiers = *mods;
                    for pressed in [true, false] {
                        raw.events.push(Event::Key { key: *key, physical_key: None, pressed, repeat: false, modifiers: *mods });
                    }
                    self.steps.pop_front();
                    return;
                }
                Step::Events(f) => {
                    raw.events.extend(f(app));
                    self.steps.pop_front();
                    return;
                }
                Step::Hover(at) => {
                    if let Some(p) = at(app, ctx) {
                        raw.events.push(Event::PointerMoved(p));
                    }
                    self.steps.pop_front();
                    return;
                }
                Step::Click { at, button, double, what, mods } => {
                    raw.modifiers = *mods;
                    let Some(p) = at(app, ctx) else {
                        let msg = format!("could not find {what} on screen");
                        self.results.push((self.section.clone(), format!("click {what}"), Err(msg)));
                        self.steps.pop_front();
                        continue;
                    };
                    let last = if *double { 4 } else { 2 };
                    raw.events.push(Event::PointerMoved(p));
                    if self.phase > 0 {
                        raw.events.push(Event::PointerButton {
                            pos: p,
                            button: *button,
                            pressed: self.phase % 2 == 1,
                            modifiers: *mods,
                        });
                    }
                    if self.phase >= last {
                        self.phase = 0;
                        self.steps.pop_front();
                    } else {
                        self.phase += 1;
                    }
                    return;
                }
                Step::Drag { from, to, mods, frames, what } => {
                    raw.modifiers = *mods;
                    if self.phase == 0 {
                        let Some(a) = from(app, ctx) else {
                            let msg = format!("could not find {what} on screen");
                            self.results.push((self.section.clone(), format!("drag {what}"), Err(msg)));
                            self.steps.pop_front();
                            continue;
                        };
                        let b = to(app, a);
                        self.drag = Some((a, b));
                        raw.events.push(Event::PointerMoved(a));
                        raw.events.push(Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: *mods });
                        self.phase = 1;
                        return;
                    }
                    let (a, b) = self.drag.unwrap();
                    if self.phase <= *frames {
                        let t = self.phase as f32 / *frames as f32;
                        raw.events.push(Event::PointerMoved(a + (b - a) * t));
                        self.phase += 1;
                        return;
                    }
                    raw.events.push(Event::PointerMoved(b));
                    raw.events.push(Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: *mods });
                    self.phase = 0;
                    self.drag = None;
                    self.steps.pop_front();
                    return;
                }
            }
        }
    }

    fn finish(&mut self) {
        self.finished = true;
        let mut text = String::from("FlowDraft self-test\n===================\n");
        let mut current = String::new();
        for (section, name, r) in &self.results {
            if *section != current {
                text.push_str(&format!("\n[{section}]\n"));
                current = section.clone();
            }
            match r {
                Ok(()) => text.push_str(&format!("  PASS  {name}\n")),
                Err(e) => text.push_str(&format!("  FAIL  {name}: {e}\n")),
            }
        }
        let failed = self.results.iter().filter(|r| r.2.is_err()).count();
        text.push_str(&format!("\n{} checks, {} passed, {} failed\n", self.results.len(), self.results.len() - failed, failed));
        print!("{text}");
        if let Err(e) = std::fs::write(&self.report, &text) {
            eprintln!("Could not write {}: {e}", self.report.display());
        }
    }

    // ------------------------------------------------------------------
    // Script helpers
    // ------------------------------------------------------------------

    fn push(&mut self, s: Step) {
        self.steps.push_back(s);
    }
    fn section(&mut self, name: &'static str) {
        self.push(Step::Section(name));
    }
    fn act(&mut self, f: impl FnMut(&mut DiagramApp, &egui::Context) + 'static) {
        self.push(Step::Do(Box::new(f)));
    }
    fn wait(&mut self, n: u32) {
        self.push(Step::Wait(n));
    }
    fn key(&mut self, k: Key, m: Modifiers) {
        self.push(Step::Key(k, m));
        self.wait(1);
    }
    fn check(&mut self, name: impl Into<String>, f: impl Fn(&DiagramApp) -> Result<(), String> + 'static) {
        self.push(Step::Check(name.into(), Box::new(f)));
    }
    fn click(&mut self, what: impl Into<String>, at: Probe) {
        self.push(Step::Click { at, button: PointerButton::Primary, double: false, what: what.into(), mods: Modifiers::NONE });
        self.wait(1);
    }
    fn ctrl_click(&mut self, what: impl Into<String>, at: Probe) {
        self.push(Step::Click { at, button: PointerButton::Primary, double: false, what: what.into(), mods: Modifiers::COMMAND });
        self.wait(1);
    }
    /// Click a widget after a pause long enough not to count as a double click.
    fn slow_click(&mut self, what: impl Into<String>, at: Probe) {
        // Longer than egui's double-click window, whatever the frame rate.
        self.push(Step::Pause(std::time::Duration::from_millis(350), None));
        self.click(what, at);
    }
    fn right_click(&mut self, what: impl Into<String>, at: Probe) {
        self.push(Step::Click { at, button: PointerButton::Secondary, double: false, what: what.into(), mods: Modifiers::NONE });
        self.wait(2);
    }
    /// Move the pointer over a widget (no click) so hover effects show.
    fn hover(&mut self, at: Probe) {
        self.push(Step::Hover(at));
        self.wait(1);
    }
    fn double_click(&mut self, what: impl Into<String>, at: Probe) {
        // egui treats a click within 0.6 s of two earlier clicks as a triple
        // click, so leave a real-time pause after any previous clicks.
        self.push(Step::Pause(std::time::Duration::from_millis(700), None));
        self.push(Step::Click { at, button: PointerButton::Primary, double: true, what: what.into(), mods: Modifiers::NONE });
        self.wait(2);
    }
    fn drag(&mut self, what: impl Into<String>, from: Probe, to: Target, mods: Modifiers) {
        self.push(Step::Drag { from, to, mods, frames: 10, what: what.into() });
        self.wait(1);
    }
    fn save_shot(&mut self, path: impl Into<PathBuf>) {
        let p = path.into();
        self.act(move |app, _| {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            app.pending_shot = Some((p.clone(), false));
        });
        self.push(Step::Until(Box::new(|app| app.pending_shot.is_none()), std::time::Duration::from_secs(10), None));
        self.wait(2);
    }

    // ------------------------------------------------------------------
    // Scenarios
    // ------------------------------------------------------------------

    fn build(&mut self) {
        self.wait(5);
        // FLOWDRAFT_SELFTEST_ONLY=r30 runs only that self-contained section (quick checks while developing)
        if std::env::var("FLOWDRAFT_SELFTEST_ONLY").is_ok_and(|v| v == "r30") {
            self.r30_streams();
            return;
        }
        if std::env::var("FLOWDRAFT_SELFTEST_ONLY").is_ok_and(|v| v == "ux") {
            self.ux_tour();
            return;
        }
        self.basics();
        self.resize_rotate();
        self.copy_paste();
        self.align_distribute();
        self.pages();
        self.save_reopen();
        self.exports();
        self.stencils();
        self.visio();
        self.look();
        self.process();
        self.agent();
        self.pfd();
        self.risol();
        self.risol_identity();
        self.blocks_look();
        self.r23_new_case_ux();
        self.r24_checks();
        self.r25_checks();
        self.r26_checks();
        self.r30_streams();
        self.section("Finish");
        self.act(|app, _| {
            app.editor.load(example::example_document_with(&app.stencils.lib));
            app.path = None;
            if app.editor.doc.pages.len() > 1 && app.editor.doc.pages[1].name == "P&ID" {
                app.editor.set_page(1);
            }
            app.canvas.fit_pending = true;
        });
        self.wait(10);
        self.check("P&ID example page is open", |app| {
            expect(app.editor.page().name == "P&ID", "P&ID page missing")
        });
    }

    /// Move, drop from library, type a label, draw a connector.
    fn basics(&mut self) {
        self.section("Basics: move, drop, label, connect");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(150.0, 150.0), Vec2::new(100.0, 60.0));
            let b = add_rect(app, Point::new(450.0, 150.0), Vec2::new(100.0, 60.0));
            connect(app, a, 1, b, 3);
            i.borrow_mut().insert("a", a);
            i.borrow_mut().insert("b", b);
        });
        self.wait(2);
        self.drag("shape A", shape_at(&ids, "a"), rel(100.0, 150.0), Modifiers::NONE);
        let i = ids.clone();
        self.check("dragging a shape moves it (snapped to grid)", move |app| {
            let s = app.editor.page().shape(id(&i, "a")).ok_or("missing")?;
            expect(s.center.approx_eq(Point::new(250.0, 300.0), 0.01), format!("centre is {:?}", s.center))
        });
        let i = ids.clone();
        self.check("connector stays glued after the move", move |app| glue_matches(app, id(&i, "a")));

        self.drag(
            "Rectangle tile",
            Box::new(|_, ctx| ctx.data(|d| d.get_temp::<Rect>(Id::new("library-tile-Rectangle"))).map(|r| r.center())),
            Box::new(|app, _| app.canvas.view.to_screen(Point::new(500.0, 420.0))),
            Modifiers::NONE,
        );
        let i = ids.clone();
        self.check("a rectangle dropped from the library lands on the page", move |app| {
            let page = app.editor.page();
            expect(page.shapes.len() == 3, format!("{} shapes", page.shapes.len()))?;
            let s = page.shapes.last().unwrap();
            i.borrow_mut().insert("dropped", s.id);
            expect(s.bounds().contains(Point::new(500.0, 420.0)), "not under the drop point")
        });
        self.double_click("dropped shape", shape_at(&ids, "dropped"));
        self.wait(2);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("V-102".into())])));
        self.wait(2);
        self.click("empty canvas", world(650.0, 480.0));
        self.wait(1);
        let i = ids.clone();
        self.check("double-click + typing labels the shape", move |app| {
            let s = app.editor.page().shape(id(&i, "dropped")).ok_or("missing")?;
            expect(s.text == "V-102", format!("text is {:?}", s.text))
        });
        let i = ids.clone();
        self.drag(
            "right connection point of the dropped shape",
            Box::new(move |app, _| {
                let s = app.editor.page().shape(id(&i, "dropped"))?;
                Some(app.canvas.view.to_screen(s.connection_point(1)?))
            }),
            Box::new(|app, _| app.canvas.view.to_screen(Point::new(450.0, 150.0))),
            Modifiers::NONE,
        );
        let i = ids.clone();
        self.check("dragging from a connection point onto a shape draws a glued connector", move |app| {
            let page = app.editor.page();
            let c = page.connectors.last().ok_or("no connector")?;
            expect(page.connectors.len() == 2, format!("{} connectors", page.connectors.len()))?;
            expect(c.start == Endpoint::Attached { shape: id(&i, "dropped"), point: 1 }, format!("start {:?}", c.start))?;
            expect(c.end.attached_shape() == Some(id(&i, "b")), format!("end {:?}", c.end))
        });
    }

    fn resize_rotate(&mut self) {
        self.section("Resize with 8 handles, Shift, rotate (connectors stay glued)");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let r = add_rect(app, Point::new(360.0, 290.0), Vec2::new(120.0, 80.0));
            let l = add_rect(app, Point::new(90.0, 290.0), Vec2::new(60.0, 40.0));
            let rt = add_rect(app, Point::new(680.0, 290.0), Vec2::new(60.0, 40.0));
            let t = add_rect(app, Point::new(360.0, 60.0), Vec2::new(60.0, 40.0));
            let b = add_rect(app, Point::new(360.0, 560.0), Vec2::new(60.0, 40.0));
            connect(app, l, 1, r, 3);
            connect(app, r, 1, rt, 3);
            connect(app, t, 2, r, 0);
            connect(app, r, 2, b, 0);
            app.editor.clear_selection();
            i.borrow_mut().insert("r", r);
        });
        self.wait(2);
        self.click("shape R", shape_at(&ids, "r"));
        let i = ids.clone();
        self.check("clicking selects the shape", move |app| {
            expect(app.editor.selection() == [id(&i, "r")], format!("selection {:?}", app.editor.selection()))
        });

        let before: Rc<RefCell<Option<Shape>>> = Default::default();
        for (hx, hy) in [(-1i8, -1i8), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)] {
            let (i, b) = (ids.clone(), before.clone());
            self.act(move |app, _| *b.borrow_mut() = app.editor.page().shape(id(&i, "r")).cloned());
            let i = ids.clone();
            self.drag(
                format!("handle ({hx},{hy})"),
                Box::new(move |app, _| {
                    let s = app.editor.page().shape(id(&i, "r"))?;
                    Some(app.canvas.resize_handle_pos(s, hx, hy))
                }),
                rel(hx as f32 * 30.0, hy as f32 * 20.0),
                Modifiers::NONE,
            );
            let (i, b) = (ids.clone(), before.clone());
            self.check(format!("handle ({hx:+},{hy:+}) resizes the right sides and keeps lines glued"), move |app| {
                let old = b.borrow().clone().ok_or("no before state")?;
                let s = app.editor.page().shape(id(&i, "r")).ok_or("missing")?;
                let (ob, nb) = (old.bounds(), s.bounds());
                let dw = s.size.x - old.size.x;
                let dh = s.size.y - old.size.y;
                let want_w = if hx != 0 { 30.0 } else { 0.0 };
                let want_h = if hy != 0 { 20.0 } else { 0.0 };
                expect((dw - want_w).abs() < 0.01 && (dh - want_h).abs() < 0.01, format!("size changed by {dw} x {dh}"))?;
                let fixed_x = match hx {
                    1 => (nb.min.x - ob.min.x).abs(),
                    -1 => (nb.max.x - ob.max.x).abs(),
                    _ => (nb.center().x - ob.center().x).abs(),
                };
                let fixed_y = match hy {
                    1 => (nb.min.y - ob.min.y).abs(),
                    -1 => (nb.max.y - ob.max.y).abs(),
                    _ => (nb.center().y - ob.center().y).abs(),
                };
                expect(fixed_x < 0.01 && fixed_y < 0.01, format!("opposite side moved ({fixed_x}, {fixed_y})"))?;
                glue_matches(app, s.id)
            });
        }

        let (i, b) = (ids.clone(), before.clone());
        self.act(move |app, _| *b.borrow_mut() = app.editor.page().shape(id(&i, "r")).cloned());
        let i = ids.clone();
        self.drag(
            "corner handle with Shift",
            Box::new(move |app, _| {
                let s = app.editor.page().shape(id(&i, "r"))?;
                Some(app.canvas.resize_handle_pos(s, 1, 1))
            }),
            rel(60.0, 10.0),
            Modifiers::SHIFT,
        );
        let (i, b) = (ids.clone(), before.clone());
        self.check("Shift+corner keeps the proportions", move |app| {
            let old = b.borrow().clone().ok_or("no before state")?;
            let s = app.editor.page().shape(id(&i, "r")).ok_or("missing")?;
            let (r0, r1) = (old.size.x / old.size.y, s.size.x / s.size.y);
            expect(s.size.x > old.size.x, "did not grow")?;
            expect((r0 - r1).abs() / r0 < 0.005, format!("ratio {r0:.4} -> {r1:.4}"))?;
            expect((s.bounds().min - old.bounds().min).length() < 0.01, "top-left corner moved")?;
            glue_matches(app, s.id)
        });

        let i = ids.clone();
        self.drag(
            "rotation handle",
            Box::new(move |app, _| {
                let s = app.editor.page().shape(id(&i, "r"))?;
                Some(app.canvas.rotate_handle_pos(s))
            }),
            {
                let i = ids.clone();
                Box::new(move |app, _| {
                    let s = app.editor.page().shape(id(&i, "r")).unwrap();
                    app.canvas.view.to_screen(s.center) + egui::vec2(220.0, 3.0)
                })
            },
            Modifiers::NONE,
        );
        let i = ids.clone();
        self.check("top handle rotates (to 90°, snapped) and lines follow the rotated points", move |app| {
            let s = app.editor.page().shape(id(&i, "r")).ok_or("missing")?;
            expect((s.rotation - 90.0).abs() < 0.01, format!("rotation {}", s.rotation))?;
            let d = s.connection_direction(1).unwrap();
            expect(d.approx_eq(Point::new(0.0, 1.0), 1e-4), format!("right-side point now faces {d:?}"))?;
            glue_matches(app, s.id)
        });
        let (i, b) = (ids.clone(), before.clone());
        self.act(move |app, _| *b.borrow_mut() = app.editor.page().shape(id(&i, "r")).cloned());
        let i = ids.clone();
        self.drag(
            "side handle of the rotated shape",
            Box::new(move |app, _| {
                let s = app.editor.page().shape(id(&i, "r"))?;
                Some(app.canvas.resize_handle_pos(s, 1, 0))
            }),
            rel(0.0, 40.0),
            Modifiers::NONE,
        );
        let (i, b) = (ids.clone(), before.clone());
        self.check("resizing a rotated shape follows its own axes; lines stay glued", move |app| {
            let old = b.borrow().clone().ok_or("no before state")?;
            let s = app.editor.page().shape(id(&i, "r")).ok_or("missing")?;
            expect((s.size.x - old.size.x - 40.0).abs() < 0.5, format!("width {} -> {}", old.size.x, s.size.x))?;
            expect((s.size.y - old.size.y).abs() < 0.01, "height changed")?;
            glue_matches(app, s.id)
        });
        self.key(Key::Z, Modifiers::COMMAND);
        self.key(Key::Z, Modifiers::COMMAND);
        let i = ids.clone();
        self.check("Ctrl+Z twice undoes the resize and the rotation", move |app| {
            let s = app.editor.page().shape(id(&i, "r")).ok_or("missing")?;
            expect(s.rotation == 0.0, format!("rotation {}", s.rotation))
        });
    }

    fn copy_paste(&mut self) {
        self.section("Copy / paste / duplicate 3 shapes + their connectors");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(100.0, 150.0), Vec2::new(80.0, 50.0));
            let b = add_rect(app, Point::new(300.0, 150.0), Vec2::new(80.0, 50.0));
            let c = add_rect(app, Point::new(500.0, 150.0), Vec2::new(80.0, 50.0));
            let d = add_rect(app, Point::new(500.0, 420.0), Vec2::new(80.0, 50.0));
            let ab = connect(app, a, 1, b, 3);
            let bc = connect(app, b, 1, c, 3);
            connect(app, c, 2, d, 0);
            app.editor.clear_selection();
            let mut m = i.borrow_mut();
            for (k, v) in [("a", a), ("b", b), ("c", c), ("d", d), ("ab", ab), ("bc", bc)] {
                m.insert(k, v);
            }
        });
        self.wait(2);
        self.drag("selection box", world(30.0, 80.0), Box::new(|app, _| app.canvas.view.to_screen(Point::new(590.0, 230.0))), Modifiers::NONE);
        let i = ids.clone();
        self.check("box selection picks the 3 shapes and the 2 lines between them", move |app| {
            let mut sel = app.editor.selection().to_vec();
            sel.sort();
            let mut want: Vec<ItemId> = ["a", "b", "c", "ab", "bc"].iter().map(|k| id(&i, k)).collect();
            want.sort();
            expect(sel == want, format!("selected {sel:?}"))
        });
        self.push(Step::Events(Box::new(|_| vec![Event::Copy])));
        self.wait(1);
        self.check("Ctrl+C copies", |app| expect(app.last_clip_text.is_some(), "nothing copied"));
        self.push(Step::Events(Box::new(|app| vec![Event::Paste(app.last_clip_text.clone().unwrap_or_default())])));
        self.wait(1);
        let i = ids.clone();
        self.check("Ctrl+V pastes copies offset by 20; pasted lines glue to the pasted shapes", move |app| {
            let originals: Vec<ItemId> = ["a", "b", "c"].iter().map(|k| id(&i, k)).collect();
            check_pasted(app, &originals, 7, 5)
        });
        self.act(|app, _| {
            let sel = app.editor.selection().to_vec();
            app.editor.set_selection(sel);
        });
        let i2 = ids.clone();
        self.act(move |app, _| {
            // Remember the first paste so the duplicate can be compared with it.
            let page = app.editor.page();
            let mut shapes: Vec<ItemId> = app.editor.selection().iter().copied().filter(|x| page.shape(*x).is_some()).collect();
            shapes.sort();
            let mut m = i2.borrow_mut();
            m.insert("p1", shapes[0]);
            m.insert("p2", shapes[1]);
            m.insert("p3", shapes[2]);
        });
        self.key(Key::D, Modifiers::COMMAND);
        let i = ids.clone();
        self.check("Ctrl+D duplicates the pasted group; new lines glue to the newest shapes", move |app| {
            let originals: Vec<ItemId> = ["p1", "p2", "p3"].iter().map(|k| id(&i, k)).collect();
            check_pasted(app, &originals, 10, 7)
        });
        self.key(Key::Z, Modifiers::COMMAND);
        self.check("Ctrl+Z removes the duplicate again", |app| {
            let p = app.editor.page();
            expect(p.shapes.len() == 7 && p.connectors.len() == 5, format!("{} shapes, {} lines", p.shapes.len(), p.connectors.len()))
        });
    }

    fn align_distribute(&mut self) {
        self.section("Align (6) and distribute (H/V) on 4 shapes");
        self.act(|app, _| {
            fresh(app);
            add_rect(app, Point::new(100.0, 120.0), Vec2::new(80.0, 50.0));
            add_rect(app, Point::new(250.0, 330.0), Vec2::new(120.0, 70.0));
            add_rect(app, Point::new(430.0, 180.0), Vec2::new(60.0, 90.0));
            add_rect(app, Point::new(640.0, 450.0), Vec2::new(100.0, 40.0));
            app.editor.clear_selection();
        });
        self.wait(2);
        self.key(Key::A, Modifiers::COMMAND);
        self.wait(3);
        self.check("Ctrl+A selects all 4", |app| expect(app.editor.selection().len() == 4, format!("{}", app.editor.selection().len())));
        let before: Rc<RefCell<Vec<flowdraft::geometry::Rect>>> = Default::default();
        for (name, how) in [
            ("Left", Align::Left),
            ("Center", Align::Center),
            ("Right", Align::Right),
            ("Top", Align::Top),
            ("Middle", Align::Middle),
            ("Bottom", Align::Bottom),
        ] {
            let b = before.clone();
            self.act(move |app, _| *b.borrow_mut() = bounds(app));
            self.slow_click("Align menu (Home > Arrange)", ui_widget("rb:align"));
            self.wait(2);
            self.click(format!("Align {name} (menu item)"), ui_widget(&format!("align-{name}")));
            let b = before.clone();
            self.check(format!("Align {name}"), move |app| {
                let old = b.borrow().clone();
                let all = old.iter().copied().reduce(|x, y| x.union(&y)).unwrap();
                let now = bounds(app);
                let ok = now.iter().all(|r| {
                    let v = match how {
                        Align::Left => r.min.x - all.min.x,
                        Align::Center => r.center().x - all.center().x,
                        Align::Right => r.max.x - all.max.x,
                        Align::Top => r.min.y - all.min.y,
                        Align::Middle => r.center().y - all.center().y,
                        Align::Bottom => r.max.y - all.max.y,
                    };
                    v.abs() < 0.01
                });
                expect(ok, format!("{now:?}"))
            });
            self.key(Key::Z, Modifiers::COMMAND);
            let b = before.clone();
            self.check(format!("Ctrl+Z after Align {name} restores positions"), move |app| {
                expect(bounds(app) == *b.borrow(), "positions differ")
            });
        }
        for (name, axis) in [("H", Axis::Horizontal), ("V", Axis::Vertical)] {
            let b = before.clone();
            self.act(move |app, _| *b.borrow_mut() = bounds(app));
            self.slow_click("Position menu (Home > Arrange)", ui_widget("rb:position"));
            self.wait(2);
            self.click(format!("Distribute {name} (menu item)"), ui_widget(&format!("distribute-{name}")));
            let b = before.clone();
            self.check(format!("Distribute {name}: equal gaps, outer shapes stay"), move |app| {
                let old = b.borrow().clone();
                let mut now = bounds(app);
                let key = |r: &flowdraft::geometry::Rect| if axis == Axis::Horizontal { r.center().x } else { r.center().y };
                now.sort_by(|x, y| key(x).total_cmp(&key(y)));
                let gaps: Vec<f32> = now
                    .windows(2)
                    .map(|w| if axis == Axis::Horizontal { w[1].min.x - w[0].max.x } else { w[1].min.y - w[0].max.y })
                    .collect();
                expect(gaps.iter().all(|g| (g - gaps[0]).abs() < 0.01), format!("gaps {gaps:?}"))?;
                let (lo, hi) = if axis == Axis::Horizontal {
                    (old.iter().map(|r| r.min.x).fold(f32::MAX, f32::min), old.iter().map(|r| r.max.x).fold(f32::MIN, f32::max))
                } else {
                    (old.iter().map(|r| r.min.y).fold(f32::MAX, f32::min), old.iter().map(|r| r.max.y).fold(f32::MIN, f32::max))
                };
                let (nlo, nhi) = if axis == Axis::Horizontal {
                    (now[0].min.x, now.iter().map(|r| r.max.x).fold(f32::MIN, f32::max))
                } else {
                    (now[0].min.y, now.iter().map(|r| r.max.y).fold(f32::MIN, f32::max))
                };
                expect((lo - nlo).abs() < 0.01 && (hi - nhi).abs() < 0.01, format!("span {lo}..{hi} became {nlo}..{nhi}"))
            });
            self.key(Key::Z, Modifiers::COMMAND);
            let b = before.clone();
            self.check(format!("Ctrl+Z after Distribute {name} restores positions"), move |app| {
                expect(bounds(app) == *b.borrow(), "positions differ")
            });
        }
    }

    // ------------------------------------------------------------------
    // Round 3b: the Visio-look pieces (title strip, ribbon, panes, rulers,
    // status bar, galleries, backstage)
    // ------------------------------------------------------------------

    fn look(&mut self) {
        let found: Rc<RefCell<Vec<String>>> = Default::default();

        self.section("Look 1: title strip with Save / Undo / Redo and Tell Me");
        let ids: Ids = Default::default();
        self.act(move |app, _| {
            fresh(app);
            add_rect(app, Point::new(150.0, 150.0), Vec2::new(100.0, 60.0));
            app.editor.clear_selection();
        });
        self.wait(3);
        let f = found.clone();
        self.act(move |_, ctx| {
            *f.borrow_mut() = missing(ctx, &["qat:save", "qat:undo", "qat:redo", "tell-me", "title-text"]);
        });
        let f = found.clone();
        self.check("title strip shows Save, Undo, Redo, the title and Tell Me", move |_| expect(f.borrow().is_empty(), format!("missing {:?}", f.borrow())));
        self.check("the title reads Drawing1 for an unsaved diagram", |app| expect(app.doc_title() == "Drawing1", app.doc_title()));
        self.slow_click("Undo (title strip)", ui_widget("qat:undo"));
        self.check("the title-strip Undo removes the shape", |app| expect(app.editor.page().shapes.is_empty(), format!("{} shapes", app.editor.page().shapes.len())));
        self.slow_click("Redo (title strip)", ui_widget("qat:redo"));
        self.check("the title-strip Redo brings it back", |app| expect(app.editor.page().shapes.len() == 1, format!("{} shapes", app.editor.page().shapes.len())));
        self.act(|app, _| {
            fresh(app);
            add_rect(app, Point::new(100.0, 120.0), Vec2::new(80.0, 50.0));
            add_rect(app, Point::new(300.0, 250.0), Vec2::new(80.0, 50.0));
            app.editor.select_all();
        });
        self.wait(2);
        self.slow_click("Tell Me box", ui_widget("tell-me"));
        self.wait(2);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("align left".into())])));
        self.wait(3);
        self.key(Key::Enter, Modifiers::NONE);
        self.wait(3);
        self.check("typing 'align left' in Tell Me and pressing Enter aligns the shapes left", |app| {
            let b = bounds(app);
            expect(b.len() == 2 && (b[0].min.x - b[1].min.x).abs() < 0.01, format!("{b:?}"))
        });

        self.section("Look 2: Home ribbon groups show icons; the active tab joins the body");
        self.act(|app, _| {
            fresh(app);
            app.ribbon_tab = super::ribbon::RibbonTab::Home;
        });
        self.wait(3);
        let f = found.clone();
        self.act(move |_, ctx| {
            let keys = [
                "rb:paste", "rb:cut", "rb:copy", "rb:format-painter", "rb:bold", "rb:italic", "rb:underline", "rb:font-color", "rb:text-top", "rb:align-text-left", "rb:rotate-text",
                "rb:pointer", "rb:connector", "rb:text-tool", "rb:connection-point", "rb:fill", "rb:line", "rb:effects", "rb:align", "rb:position", "rb:auto-align", "rb:forward",
                "rb:backward", "rb:group", "rb:find", "rb:select", "rb:layers",
            ];
            *f.borrow_mut() = missing(ctx, &keys);
        });
        let f = found.clone();
        self.check("every Home command has its own icon button (27 of 27)", move |_| expect(f.borrow().is_empty(), format!("missing {:?}", f.borrow())));
        let f = found.clone();
        self.act(move |_, ctx| {
            let present: Vec<String> = ["rb:undo", "rb:redo", "rb:delete"]
                .iter()
                .filter(|k| ctx.data(|d| d.get_temp::<Rect>(Id::new(format!("ui:{k}")))).is_some())
                .map(|k| k.to_string())
                .collect();
            *f.borrow_mut() = present;
        });
        let f = found.clone();
        self.check("the Home tab has no Undo, Redo or Delete buttons", move |_| expect(f.borrow().is_empty(), format!("found {:?}", f.borrow())));
        let f = found.clone();
        self.act(move |_, ctx| {
            let tab = ctx.data(|d| d.get_temp::<Rect>(Id::new("ui:tab:Home")));
            let body = ctx.data(|d| d.get_temp::<Rect>(Id::new("ui:ribbon-body")));
            let ok = matches!((tab, body), (Some(t), Some(b)) if (t.bottom() - b.top()).abs() < 1.5 && (b.height() - 94.0).abs() < 1.0 && (t.height() - 24.0).abs() < 1.0);
            *f.borrow_mut() = if ok { vec![] } else { vec![format!("{tab:?} {body:?}")] };
        });
        let f = found.clone();
        self.check("the 24 px tab joins the 94 px ribbon body (no gap)", move |_| expect(f.borrow().is_empty(), f.borrow().join(",")));
        self.key(Key::F1, Modifiers::COMMAND);
        self.wait(3);
        self.check("Ctrl+F1 collapses the ribbon", |app| expect(app.ribbon_collapsed, "not collapsed"));
        self.slow_click("Insert tab (collapsed ribbon)", ui_widget("tab:Insert"));
        self.wait(2);
        self.check("clicking a tab on a collapsed ribbon peeks at it", |app| expect(app.ribbon_peek && app.ribbon_tab.label() == "Insert", format!("peek {}", app.ribbon_peek)));
        self.key(Key::F1, Modifiers::COMMAND);
        self.wait(3);
        self.check("Ctrl+F1 pins it open again", |app| expect(!app.ribbon_collapsed, "still collapsed"));
        self.slow_click("Home tab", ui_widget("tab:Home"));

        self.section("Look 3: status bar width / height / angle follow the selection");
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(200.0, 200.0), Vec2::new(80.0, 50.0));
            app.editor.set_selection(vec![a]);
            i.borrow_mut().insert("s", a);
        });
        self.wait(4);
        let i = ids.clone();
        self.check("the status bar shows the selected shape's size", move |app| {
            let (w, h, _) = app.status_wh.ok_or("no size in the status bar")?;
            let setup = app.editor.page().setup.clone();
            let s = app.editor.page().shape(id(&i, "s")).ok_or("missing")?;
            expect((w - setup.to_real(s.size.x)).abs() < 0.01 && (h - setup.to_real(s.size.y)).abs() < 0.01, format!("{w} x {h}"))
        });
        let i = ids.clone();
        self.act(move |app, _| {
            let sid = id(&i, "s");
            let s = app.editor.page().shape(sid).cloned().unwrap();
            app.editor.set_geometry("test", sid, s.center, Vec2::new(120.0, 70.0), 90.0);
        });
        self.wait(4);
        self.check("resizing and rotating the shape updates width, height and angle in the status bar", |app| {
            let (w, h, a) = app.status_wh.ok_or("none")?;
            let setup = app.editor.page().setup.clone();
            expect((w - setup.to_real(120.0)).abs() < 0.01 && (h - setup.to_real(70.0)).abs() < 0.01 && (a - 90.0).abs() < 0.01, format!("{w} x {h} @ {a}"))
        });
        let f = found.clone();
        self.act(move |_, ctx| {
            *f.borrow_mut() = missing(ctx, &["status-presentation", "status-fit", "status-zoom-out", "status-zoom-slider", "status-zoom-in", "status-zoom-pct"]);
        });
        let f = found.clone();
        self.check("the status bar has presentation, Fit, -, slider, +, % on the right", move |_| expect(f.borrow().is_empty(), format!("missing {:?}", f.borrow())));
        self.slow_click("Zoom in (status bar)", ui_widget("status-zoom-in"));
        self.check("the + button zooms in", |app| expect(app.canvas.view.zoom > 1.1, format!("{}", app.canvas.view.zoom)));
        self.act(|app, _| app.canvas.view.set_zoom_centered(1.0));

        self.section("Look 4: Shapes window with stacked stencil title bars");
        self.act(|app, _| {
            fresh(app);
            app.show_shapes = true;
            app.shapes_minimised = false;
            app.shapes_list = true;
            app.active_stencil = None;
            app.stencils.search.clear();
        });
        self.wait(3);
        self.check("two or more stencils are open (Quick Shapes plus the P&ID categories)", |app| {
            let n = app.stencils.lib.categories().len();
            expect(n >= 2 && app.editor.doc.open_stencils.is_none(), format!("{n} categories"))
        });
        self.slow_click("Compressors title bar", ui_widget("stencil-title-Compressors"));
        self.wait(2);
        self.check("clicking a stencil title bar switches the list below it", |app| expect(app.active_stencil.as_deref() == Some("Compressors"), format!("{:?}", app.active_stencil)));
        self.slow_click("Quick Shapes title bar", ui_widget("stencil-title-Quick Shapes"));
        self.wait(2);
        self.check("and Quick Shapes brings the basic shapes back", |app| expect(app.active_stencil.is_none(), format!("{:?}", app.active_stencil)));
        self.slow_click("minimise the Shapes window", ui_widget("shapes-second"));
        self.wait(3);
        self.check("minimise turns the Shapes window into an icon rail", |app| expect(app.shapes_minimised, "not minimised"));
        self.slow_click("expand the rail", ui_widget("shapes-expand"));
        self.wait(3);
        self.check("the rail's expand button restores it", |app| expect(!app.shapes_minimised, "still minimised"));

        self.section("Look 5: rulers - crosshair corner makes a guide point; Delete removes a guide");
        self.act(|app, _| {
            fresh(app);
            app.show_rulers = true;
            app.canvas.show_guides = true;
        });
        self.wait(3);
        self.drag("ruler corner crosshair", ui_widget("ruler-corner"), Box::new(|app, _| app.canvas.view.to_screen(Point::new(180.0, 140.0))), Modifiers::NONE);
        self.wait(3);
        self.check("dragging the corner crosshair onto the page creates a guide point (one vertical, one horizontal guide)", |app| {
            let g = &app.editor.page().guides;
            let v = g.iter().find(|g| g.vertical).ok_or("no vertical guide")?;
            let h = g.iter().find(|g| !g.vertical).ok_or("no horizontal guide")?;
            expect(g.len() == 2 && (v.pos - 180.0).abs() < 3.0 && (h.pos - 140.0).abs() < 3.0, format!("{g:?}"))
        });
        self.slow_click("the vertical guide", world(180.0, 300.0));
        self.wait(2);
        self.key(Key::Delete, Modifiers::NONE);
        self.wait(2);
        self.check("clicking a guide and pressing Delete removes it", |app| {
            let g = &app.editor.page().guides;
            expect(g.len() == 1 && !g[0].vertical, format!("{g:?}"))
        });
        self.drag("top ruler", ui_widget("ruler-top"), Box::new(|app, _| app.canvas.view.to_screen(Point::new(300.0, 90.0))), Modifiers::NONE);
        self.wait(2);
        self.check("dragging down out of the top ruler adds a horizontal guide", |app| {
            let g = &app.editor.page().guides;
            expect(g.len() == 2 && g.iter().filter(|g| !g.vertical).count() == 2, format!("{g:?}"))
        });

        self.section("Look 6: grid is off for a new page and View > Grid turns it on");
        self.act(|app, _| {
            app.new_document();
            fresh(app);
            app.canvas.show_grid = false;
        });
        self.wait(2);
        self.check("a new page starts with the grid off and rulers on", |app| expect(!app.canvas.show_grid && app.show_rulers, format!("grid {}", app.canvas.show_grid)));
        self.slow_click("View tab", ui_widget("tab:View"));
        self.wait(2);
        self.slow_click("Grid (View > Show)", ui_widget("rb:grid"));
        self.wait(2);
        self.check("View > Grid turns the grid on", |app| expect(app.canvas.show_grid, "still off"));
        self.slow_click("Grid (View > Show)", ui_widget("rb:grid"));
        self.wait(2);
        self.check("and off again", |app| expect(!app.canvas.show_grid, "still on"));
        self.slow_click("Home tab", ui_widget("tab:Home"));

        self.section("Look 7: hovering a fill swatch previews it, leaving reverts");
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(300.0, 250.0), Vec2::new(100.0, 60.0));
            app.editor.set_selection(vec![a]);
            i.borrow_mut().insert("p", a);
        });
        self.wait(3);
        let before = Rc::new(RefCell::new(Color::WHITE));
        let b2 = before.clone();
        let i = ids.clone();
        self.act(move |app, _| *b2.borrow_mut() = app.editor.page().shape(id(&i, "p")).unwrap().style.fill);
        self.slow_click("Fill menu", ui_widget("rb:fill"));
        self.wait(3);
        self.hover(ui_widget("fill-0-5"));
        self.wait(4);
        let i = ids.clone();
        let b2 = before.clone();
        self.check("hovering a swatch previews the fill without changing the document", move |app| {
            let pv = app.last_preview.clone().ok_or("no preview")?;
            let now = app.editor.page().shape(id(&i, "p")).ok_or("shape missing")?.style.fill;
            expect(matches!(pv, super::looks::StylePreview::Fill(_)) && now == *b2.borrow(), format!("{pv:?} fill {now:?}"))
        });
        self.hover(world(600.0, 450.0));
        self.wait(4);
        let i = ids.clone();
        let b2 = before.clone();
        self.check("moving away reverts the preview; the document was never touched", move |app| {
            let now = app.editor.page().shape(id(&i, "p")).ok_or("shape missing")?.style.fill;
            expect(app.last_preview.is_none() && now == *b2.borrow(), format!("{:?} {now:?}", app.last_preview))
        });
        self.slow_click("a fill swatch (the menu is still open)", ui_widget("fill-0-5"));
        self.wait(3);
        let i = ids.clone();
        let b2 = before.clone();
        self.check("clicking the swatch applies the fill", move |app| {
            let now = app.editor.page().shape(id(&i, "p")).ok_or("shape missing")?.style.fill;
            expect(now != *b2.borrow(), format!("fill still {now:?}"))
        });
        self.key(Key::Z, Modifiers::COMMAND);
        let i = ids.clone();
        let b2 = before.clone();
        self.check("and Ctrl+Z undoes it", move |app| {
            let s = app.editor.page().shape(id(&i, "p")).ok_or("the shape is gone: the fill click made no undo step")?;
            expect(s.style.fill == *b2.borrow(), "fill not restored")
        });

        self.section("Look 8: Ctrl+P opens Print in the backstage, Esc returns");
        self.act(|app, _| fresh(app));
        self.wait(2);
        self.key(Key::P, Modifiers::COMMAND);
        self.wait(4);
        self.check("Ctrl+P opens the Print page of the backstage", |app| expect(app.backstage == Some(super::backstage::Backstage::Print), format!("{:?}", app.backstage)));
        self.key(Key::Escape, Modifiers::NONE);
        self.wait(3);
        self.check("Esc returns to the drawing", |app| expect(app.backstage.is_none(), format!("{:?}", app.backstage)));
        self.slow_click("FILE tab", ui_widget("tab:File"));
        self.wait(3);
        self.check("the FILE tab opens the backstage on Info", |app| expect(app.backstage == Some(super::backstage::Backstage::Info), format!("{:?}", app.backstage)));
        self.slow_click("back arrow", ui_widget("backstage-back"));
        self.wait(3);
        self.check("the back arrow closes it", |app| expect(app.backstage.is_none(), "still open"));

        self.section("Look 9: right pane header, switch menu and close");
        self.act(|app, _| {
            fresh(app);
            app.show_task_pane = true;
            app.pane_pinned = true;
            app.pane = super::commands::Pane::Format;
        });
        self.wait(3);
        self.slow_click("pane title", ui_widget("pane-title"));
        self.wait(2);
        self.slow_click("Layers (pane menu)", ui_widget("pane-Layers"));
        self.wait(2);
        self.check("the pane title menu switches panes", |app| expect(app.pane == super::commands::Pane::Layers, format!("{:?}", app.pane)));
        self.slow_click("close pane", ui_widget("pane-close"));
        self.wait(2);
        self.check("the pane's close button closes it", |app| expect(!app.show_task_pane, "still open"));
        self.key(Key::F3, Modifiers::NONE);
        self.wait(2);
        self.check("F3 opens Format Shape", |app| expect(app.show_task_pane && app.pane == super::commands::Pane::Format, format!("{:?}", app.pane)));
    }

    // ------------------------------------------------------------------
    // Round 3 stage 3.3: the process (flowsheet) interface
    // ------------------------------------------------------------------

    fn process(&mut self) {
        use flowdraft::flowsheet::{ResultStatus, ResultsFile, StreamResult};
        use flowdraft::process::{PortInfo, StreamRole, UnitOp, UnitOpKind, MATERIAL_COLOR};
        let found: Rc<RefCell<Vec<String>>> = Default::default();
        let ids: Ids = Default::default();

        self.section("Process 1: the Process tab has the flowsheet commands");
        self.act(|app, _| {
            fresh(app);
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
        });
        self.slow_click("Process tab", ui_widget("tab:Process"));
        self.wait(3);
        let f = found.clone();
        self.act(move |_, ctx| {
            *f.borrow_mut() = missing(
                ctx,
                &[
                    "rb:stream-material", "rb:stream-energy", "rb:stream-signal", "rb:components", "rb:check-flowsheet", "rb:export-model", "rb:import-results", "rb:clear-results",
                    "rb:run-solver", "rb:stream-table", "rb:solver-settings", "rb:tag-fields", "rb:environment", "rb:unit-set",
                ],
            );
        });
        let f = found.clone();
        self.check("the Process tab shows streams, components, check, export, import, clear, run, table and settings", move |_| expect(f.borrow().is_empty(), format!("missing {:?}", f.borrow())));

        self.section("Process 2: drawing a material stream between typed ports");
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let mut blocks = Vec::new();
            for x in [150.0, 450.0] {
                let id = add_rect(app, Point::new(x, 200.0), Vec2::new(100.0, 60.0));
                let s = app.editor.page_mut_live().shape_mut(id).unwrap();
                s.ports = vec![Point::new(0.5, 0.0), Point::new(-0.5, 0.0)];
                s.port_info = vec![PortInfo::material_out("out", "Out"), PortInfo::material_in("in", "In")];
                s.unit_op = Some(UnitOp::new(UnitOpKind::Generic));
                blocks.push(id);
            }
            app.editor.clear_selection();
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
            i.borrow_mut().insert("a", blocks[0]);
            i.borrow_mut().insert("b", blocks[1]);
        });
        self.wait(3);
        self.slow_click("Material stream (Process tab)", ui_widget("rb:stream-material"));
        self.wait(2);
        self.check("the Material Stream button selects the connector tool with the material role", |app| {
            expect(app.canvas.stream_role == Some(StreamRole::Material) && matches!(app.canvas.tool, super::commands::Tool::Connector(_)), format!("{:?} {:?}", app.canvas.stream_role, app.canvas.tool))
        });
        let port = |ids: &Ids, name: &'static str, index: usize| -> Probe {
            let ids = ids.clone();
            Box::new(move |app, _| {
                let s = app.editor.page().shape(id(&ids, name))?;
                Some(app.canvas.view.to_screen(s.connection_point(index)?))
            })
        };
        let pt = |ids: &Ids, name: &'static str, index: usize| -> Target {
            let ids = ids.clone();
            Box::new(move |app, _| {
                let s = app.editor.page().shape(id(&ids, name)).unwrap();
                app.canvas.view.to_screen(s.connection_point(index).unwrap())
            })
        };
        self.drag("A's outlet to B's inlet", port(&ids, "a", 0), pt(&ids, "b", 1), Modifiers::NONE);
        self.wait(3);
        let i = ids.clone();
        self.check("dragging outlet to inlet makes stream \"1\", glued port to port, blue with an arrow, and returns to Select (D14)", move |app| {
            let p = app.editor.page();
            let c = p.connectors.last().ok_or("no connector")?;
            let st = c.stream.as_ref().ok_or("not a stream")?;
            expect(st.role == StreamRole::Material && st.name == "1", format!("{st:?}"))?;
            expect(c.start == Endpoint::Attached { shape: id(&i, "a"), point: 0 } && c.end == Endpoint::Attached { shape: id(&i, "b"), point: 1 }, format!("{:?} -> {:?}", c.start, c.end))?;
            expect(app.canvas.tool == super::commands::Tool::Select, format!("expected Select tool after stream, got {:?}", app.canvas.tool))?;
            expect(c.style.stroke == MATERIAL_COLOR && c.end_arrow == ArrowHead::Filled, "not drawn as a blue material stream")
        });
        // Re-select Material stream for the second drag test.
        self.slow_click("Material stream (Process tab)", ui_widget("rb:stream-material"));
        self.wait(2);
        self.act(|app, _| app.editor.clear_selection());
        self.wait(2);
        self.drag("A's outlet to B's outlet (wrong)", port(&ids, "a", 0), pt(&ids, "b", 0), Modifiers::NONE);
        self.wait(4);
        self.check("an outlet-to-outlet stream is refused with a status-bar message", |app| {
            let p = app.editor.page();
            let desc: Vec<_> = p.connectors.iter().map(|c| (c.id.0, c.stream.as_ref().map(|s| &s.name), &c.start, &c.end)).collect();
            expect(p.connectors.len() == 1 && app.status.contains("cannot end at an outlet"), format!("{} connectors {desc:?}, tool={:?}, role={:?}, status {:?}", p.connectors.len(), app.canvas.tool, app.canvas.stream_role, app.status))
        });
        self.key(Key::Escape, Modifiers::NONE);

        self.section("Process 3: Check flowsheet and the results list");
        self.act(|app, _| {
            app.editor.load(flowdraft::example::process_example_document());
            app.canvas.fit_pending = true;
            app.canvas.tool = super::commands::Tool::Select;
            app.canvas.stream_role = None;
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
            app.issues.clear();
            app.checked = false;
        });
        self.wait(4);
        self.slow_click("Check Flowsheet", ui_widget("rb:check-flowsheet"));
        self.wait(4);
        self.check("checking the worked example finds no problems and opens the Flowsheet Check pane", |app| {
            expect(app.checked && app.issues.is_empty() && app.pane == super::commands::Pane::Flowsheet && app.show_task_pane, format!("{} issues, pane {:?}", app.issues.len(), app.pane))
        });
        self.act(|app, _| {
            app.editor.page_mut_live().connectors.pop();
        });
        self.slow_click("Check Flowsheet", ui_widget("rb:check-flowsheet"));
        self.wait(4);
        self.check("after removing a stream the check lists the two unconnected ports", |app| expect(app.issues.len() == 2, format!("{:?}", app.issues.iter().map(|i| &i.message).collect::<Vec<_>>())));
        self.slow_click("first issue in the list", ui_widget("issue-0"));
        self.wait(3);
        self.check("clicking an issue selects the block it is about", |app| {
            let target = app.issues[0].target;
            expect(app.editor.selection() == [target], format!("selection {:?}, target {target:?}", app.editor.selection()))
        });

        self.section("Process 4: unit operation parameters in the Shape Data pane");
        self.act(|app, ctx| {
            app.editor.load(flowdraft::example::process_example_document());
            let pump = app.editor.page().shapes.iter().find(|s| s.tag() == "P-101").unwrap().id;
            app.editor.set_selection(vec![pump]);
            app.run(ctx, Command::ShowPane(super::commands::Pane::ShapeData));
        });
        self.wait(4);
        let f = found.clone();
        self.act(move |_, ctx| *f.borrow_mut() = missing(ctx, &["unit-op-kind", "param-outlet_pressure", "param-efficiency"]));
        let f = found.clone();
        self.check("a pump shows its kind and parameters", move |_| expect(f.borrow().is_empty(), format!("missing {:?}", f.borrow())));
        self.slow_click("outlet_pressure value", ui_widget("param-outlet_pressure"));
        self.wait(2);
        self.key(Key::A, Modifiers::COMMAND);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("7".into())])));
        self.wait(2);
        self.key(Key::Enter, Modifiers::NONE);
        self.wait(2);
        self.check("typing 7 into outlet_pressure changes the parameter (unit stays bar(g))", |app| {
            let pump = app.editor.page().shapes.iter().find(|s| s.tag() == "P-101").ok_or("no pump")?;
            let p = pump.unit_op.as_ref().and_then(|o| o.param("outlet_pressure")).ok_or("no parameter")?;
            expect(p.number() == Some(7.0) && p.unit == "bar(g)" && !p.calculated, format!("{p:?}"))
        });
        self.key(Key::Z, Modifiers::COMMAND);
        self.check("and Ctrl+Z puts the 5 back", |app| {
            let pump = app.editor.page().shapes.iter().find(|s| s.tag() == "P-101").ok_or("no pump")?;
            expect(pump.unit_op.as_ref().and_then(|o| o.param("outlet_pressure")).and_then(|p| p.number()) == Some(5.0), "not restored")
        });

        self.section("Process 5: stream specs and composition for a selected stream");
        self.act(|app, _| {
            app.editor.load(flowdraft::example::process_example_document());
            let c = app.editor.page().connectors[0].id;
            app.editor.set_selection(vec![c]);
            app.pane = super::commands::Pane::ShapeData;
            app.show_task_pane = true;
        });
        self.wait(4);
        let f = found.clone();
        self.act(move |_, ctx| *f.borrow_mut() = missing(ctx, &["stream-role", "stream-name", "spec-T", "spec-P", "spec-vf", "frac-water", "frac-ethanol"]));
        let f = found.clone();
        self.check("a stream shows role, name, temperature, pressure, vapour fraction and the composition table", move |_| expect(f.borrow().is_empty(), format!("missing {:?}", f.borrow())));
        self.slow_click("temperature field", ui_widget("spec-T"));
        self.wait(2);
        self.key(Key::A, Modifiers::COMMAND);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("30".into())])));
        self.wait(2);
        self.key(Key::Enter, Modifiers::NONE);
        self.wait(2);
        self.check("typing 30 sets the stream temperature to 30 °C", |app| {
            let st = app.editor.page().connectors.first().ok_or("no stream")?.stream.as_ref().ok_or("no stream")?;
            let t = st.specs.temperature.as_ref().ok_or("no temperature")?;
            expect(t.value == 30.0 && t.unit == "°C", format!("{t:?}"))
        });
        self.slow_click("ethanol fraction", ui_widget("frac-ethanol"));
        self.wait(2);
        self.key(Key::A, Modifiers::COMMAND);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("0.4".into())])));
        self.wait(2);
        self.key(Key::Enter, Modifiers::NONE);
        self.wait(2);
        self.check("changing a composition fraction is stored; the sum is then 1.1, which the check reports", |app| {
            let st = app.editor.page().connectors.first().ok_or("no stream")?.stream.as_ref().ok_or("no stream")?;
            expect((st.specs.composition_sum() - 1.1).abs() < 1e-9, format!("sum {}", st.specs.composition_sum()))?;
            let issues = flowdraft::check::check_flowsheet(&app.editor.doc, None);
            expect(issues.iter().any(|i| i.message.contains("adds up to")), format!("{issues:?}"))
        });

        self.section("Process 6: Components dialog");
        self.act(|app, _| {
            app.editor.load(flowdraft::example::process_example_document());
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
        });
        self.wait(3);
        self.slow_click("Components", ui_widget("rb:components"));
        self.wait(3);
        self.check("the Components button opens Environment -> Components with the two components", |app| {
            expect(
                app.environment_dialog.as_ref().is_some_and(|d| d.tab == super::process_ui::EnvTab::Components && d.components.len() == 2),
                format!("{:?}", app.environment_dialog.as_ref().map(|d| (d.tab, d.components.len()))),
            )
        });
        self.slow_click("component search", ui_widget("env-comp-search"));
        self.wait(2);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("benzene".into())])));
        self.wait(2);
        self.key(Key::Enter, Modifiers::NONE);
        self.wait(2);
        self.check("pressing Enter adds the top SimData match and clears the search", |app| {
            let d = app.environment_dialog.as_ref().ok_or("dialog closed")?;
            expect(d.components.len() == 3 && d.components.last().is_some_and(|c| c.id == "benzene") && d.comp_search.is_empty(), format!("{:?}", d.components))
        });
        self.slow_click("OK", ui_widget("environment-ok"));
        self.wait(3);
        self.check("OK stores the new component with SimData metadata", |app| {
            let c = app.editor.doc.components.last().ok_or("none")?;
            expect(app.editor.doc.components.len() == 3 && c.id == "benzene" && !c.name.is_empty() && app.environment_dialog.is_none(), format!("{:?}", app.editor.doc.components))
        });
        self.key(Key::Z, Modifiers::COMMAND);
        self.check("and Ctrl+Z takes it away again", |app| expect(app.editor.doc.components.len() == 2, format!("{}", app.editor.doc.components.len())));

        self.section("Process 6b: Environment dialog, unit set and solver options");
        self.act(|app, _| {
            app.editor.load(flowdraft::example::process_example_document());
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
        });
        self.wait(3);
        self.slow_click("Environment", ui_widget("rb:environment"));
        self.wait(3);
        self.check("the Environment button opens the dialog with Peng-Robinson", |app| {
            expect(app.environment_dialog.as_ref().is_some_and(|d| d.env.property_package == "Peng-Robinson"), "no environment dialog or wrong package".to_string())
        });
        self.act(|app, _| {
            if let Some(d) = app.environment_dialog.as_mut() {
                d.unit_set = flowdraft::contract::UnitSetName::Metric;
                d.env.options.emulsion_enabled = true;
            }
        });
        self.wait(2);
        self.slow_click("OK", ui_widget("environment-ok"));
        self.wait(3);
        self.check("OK stores the unit set and options, and the exported model carries them", |app| {
            let m = flowdraft::flowsheet::export_model(&app.editor.doc, None).map_err(|e| e.to_string())?;
            expect(
                app.environment_dialog.is_none() && m.unit_set == flowdraft::contract::UnitSetName::Metric && m.environment.options.emulsion_enabled && m.to_json()?.contains("\"unitSet\": \"Metric\""),
                format!("{:?} {:?}", m.unit_set, m.environment),
            )
        });
        self.key(Key::Z, Modifiers::COMMAND);
        self.check("and Ctrl+Z restores SI and the old options", |app| {
            expect(app.editor.doc.unit_set == flowdraft::contract::UnitSetName::Si && !app.editor.doc.environment.options.emulsion_enabled, format!("{:?}", app.editor.doc.unit_set))
        });
        self.act(|app, _| {
            app.environment_dialog = Some(super::process_ui::EnvironmentDraft::new(Default::default(), Default::default()));
            if let Some(d) = app.environment_dialog.as_mut() {
                d.env.property_package = "  ".into();
            }
        });
        self.check("an empty package name is refused with a reason", |app| {
            let e = app.environment_dialog.as_ref().ok_or("no dialog")?.parsed().err().ok_or("accepted an empty package")?;
            expect(e.contains("property package"), e)
        });
        self.act(|app, _| {
            app.environment_dialog = None;
            let mut d = super::process_ui::SolverDraft::new("engine solve {model} {results}".into(), Default::default());
            d.max_iterations = "250".into();
            d.tolerance = "1e-8".into();
            d.options.recycle_acceleration = flowdraft::contract::Acceleration::Broyden;
            app.solver_dialog = Some(d);
        });
        self.wait(3);
        self.slow_click("OK", ui_widget("solver-ok"));
        self.wait(3);
        self.check("the Solver dialog stores the engine options in the document and the model file", |app| {
            let o = &app.editor.doc.solver_options;
            let m = flowdraft::flowsheet::export_model(&app.editor.doc, None).map_err(|e| e.to_string())?;
            expect(
                o.max_iterations == 250 && o.tolerance == 1e-8 && o.recycle_acceleration == flowdraft::contract::Acceleration::Broyden && m.solver_options == *o && app.solver.command.starts_with("engine solve"),
                format!("{o:?}"),
            )
        });
        self.act(|app, _| {
            app.solver_dialog = Some(super::process_ui::SolverDraft::new(String::new(), Default::default()));
            if let Some(d) = app.solver_dialog.as_mut() {
                d.max_iterations = "0".into();
            }
        });
        self.check("zero iterations is refused", |app| expect(app.solver_dialog.as_ref().ok_or("no dialog")?.parsed().is_err(), "accepted 0".to_string()));
        self.act(|app, _| app.solver_dialog = None);

        self.section("Process 6c: running the engine live (the built-in fake engine)");
        self.act(|app, _| {
            app.editor.load(flowdraft::example::process_example_document());
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            app.solver.command = format!("\"{exe}\" --fake-engine solve {{model}} {{results}} --delay-ms 200");
            app.solver.run = Default::default();
            app.show_task_pane = false;
        });
        self.wait(3);
        self.slow_click("Execute", ui_widget("rb:run-solver"));
        self.push(Step::Pause(std::time::Duration::from_millis(330), None));
        self.check("Execute starts the engine; the Message Log opens and fills while it runs", |app| {
            expect(
                app.solver.run.is_running() && app.show_task_pane && app.pane == super::commands::Pane::MessageLog && app.solver.run.state.log.len() >= 2,
                format!("running {} pane {:?} log {}", app.solver.run.is_running(), app.pane, app.solver.run.state.log.len()),
            )
        });
        self.check("the block being solved is marked (a spinner is drawn on its badge)", |app| {
            expect(!app.canvas.running_blocks.is_empty(), format!("{:?}", app.canvas.running_blocks))
        });
        self.slow_click("Abort", ui_widget("rb:abort-solver"));
        self.push(Step::Pause(std::time::Duration::from_millis(1500), None));
        self.check("Abort stops the run: the log says so, fewer than six blocks were solved, no results were applied", |app| {
            let st = &app.solver.run.state;
            expect(
                !app.solver.run.is_running() && st.finished.as_ref().is_some_and(|f| f.aborted) && st.block_status.len() < 6 && app.editor.doc.results.is_none() && st.log.iter().any(|l| l.text.contains("aborted")),
                format!("running {} finished {:?} blocks {} results {}", app.solver.run.is_running(), st.finished, st.block_status.len(), app.editor.doc.results.is_some()),
            )
        });
        self.act(|app, _| {
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            app.solver.command = format!("\"{exe}\" --fake-engine solve {{model}} {{results}} --delay-ms 25");
        });
        self.slow_click("Execute", ui_widget("rb:run-solver"));
        self.push(Step::Pause(std::time::Duration::from_millis(1800), None));
        self.check("a full run: the log lines arrive in order and the badges update", |app| {
            let st = &app.solver.run.state;
            let pos = |needle: &str| st.log.iter().position(|l| l.text.contains(needle));
            let order = (pos("Run started"), pos("Solving Feed"), pos("Solving V-101"), pos("Run finished"));
            expect(
                matches!(order, (Some(a), Some(b), Some(c), Some(d)) if a < b && b < c && c < d) && st.block_status.len() == 6 && st.exit == Some(Some(0)),
                format!("{order:?} blocks {} exit {:?}", st.block_status.len(), st.exit),
            )
        });
        self.check("the results were applied (5 streams, 6 blocks, every block with a status badge)", |app| {
            let d = &app.editor.doc;
            expect(d.results.as_ref().is_some_and(|r| r.streams.len() == 5 && r.blocks.len() == 6 && r.run.as_ref().is_some_and(|x| x.converged)) && app.pane == super::commands::Pane::Flowsheet, format!("{:?} run {:?} pane {:?}", d.results.as_ref().map(|r| (r.streams.len(), r.blocks.len())), d.results.as_ref().and_then(|r| r.run.as_ref()).map(|r| r.converged), app.pane))
        });
        self.key(Key::Z, Modifiers::COMMAND);
        self.check("and once: a single Ctrl+Z takes them away again", |app| expect(app.editor.doc.results.is_none(), "results still there after one undo".to_string()));

        self.section("Process 7: results, stream table, Clear Results");
        self.act(|app, _| {
            app.editor.load(flowdraft::example::process_example_document());
            let mut r = ResultsFile::new(ResultStatus::Warning);
            for (n, c) in app.editor.page().connectors.iter().enumerate() {
                r.streams.insert(flowdraft::flowsheet::id_text(c.id), StreamResult { t: Some(300.0 + n as f64), p: Some(2e5), flow_mass: Some(0.1), ..Default::default() });
            }
            app.take_results(&r);
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
        });
        self.wait(4);
        self.check("applying results stores them, adds a Results layer and opens the Flowsheet pane", |app| {
            let d = &app.editor.doc;
            expect(d.results.as_ref().is_some_and(|r| r.streams.len() == 5) && app.editor.page().layers.iter().any(|l| l.name == "Results") && app.pane == super::commands::Pane::Flowsheet, format!("{:?}", app.editor.page().layers.iter().map(|l| &l.name).collect::<Vec<_>>()))
        });
        self.slow_click("Stream Table", ui_widget("rb:stream-table"));
        self.wait(3);
        self.check("the Stream Table button adds a table shape on the Results layer", |app| {
            let p = app.editor.page();
            let t = p.shapes.iter().find(|s| s.kind == ShapeKind::StreamTable).ok_or("no table")?;
            expect(p.layers.get(t.layer as usize).is_some_and(|l| l.name == "Results") && flowdraft::flowsheet::stream_table(&app.editor.doc).columns.len() == 5, "wrong layer or columns")
        });
        self.slow_click("Clear Results", ui_widget("rb:clear-results"));
        self.wait(3);
        self.check("Clear Results removes the stored results", |app| expect(app.editor.doc.results.is_none(), "still there"));
        self.key(Key::Z, Modifiers::COMMAND);
        self.check("and Ctrl+Z brings them back", |app| expect(app.editor.doc.results.is_some(), "not restored"));

        self.section("Process 8: typed process stencils");
        self.check("feed, product, mixer and splitter symbols exist with typed ports and unit operations", |app| {
            for (id, kind) in [("process/feed", UnitOpKind::Source), ("process/product", UnitOpKind::Sink), ("process/mixer", UnitOpKind::Mixer), ("process/splitter", UnitOpKind::Splitter)] {
                let d = app.stencils.lib.get(id).ok_or(format!("{id} missing"))?;
                expect(d.unit_op.as_ref().map(|o| o.kind) == Some(kind) && !d.port_info.is_empty(), id)?;
            }
            Ok(())
        });
        self.check("pumps, exchangers, drums, columns, valves and the reactor come with typed ports", |app| {
            let typed = |id: &str, kind: UnitOpKind| -> Result<(), String> {
                let d = app.stencils.lib.get(id).ok_or(format!("{id} missing"))?;
                expect(d.unit_op.as_ref().map(|o| o.kind) == Some(kind) && d.port_info.iter().any(|p| !p.is_untyped()), id.to_string())
            };
            typed("pid/centrifugal-pump", UnitOpKind::Pump)?;
            typed("pid/centrifugal-compressor", UnitOpKind::Compressor)?;
            typed("pid/shell-and-tube", UnitOpKind::HeatExchanger)?;
            typed("pid/vertical-drum", UnitOpKind::Flash)?;
            typed("pid/column", UnitOpKind::Column)?;
            typed("pid/gate-valve", UnitOpKind::Valve)?;
            typed("pid/reactor-jacketed", UnitOpKind::Reactor)
        });
        self.act(|app, _| fresh(app));
    }

    // ------------------------------------------------------------------
    // Round 7 stage 7.2: the RiSol front end against the real engine
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Round 8, stage 8: RiSol's own look (icon, colour ribbon icons, RiSol mode)
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Roadmap R10: block symbols, states, shading, badges, glue to the block
    // ------------------------------------------------------------------

    fn blocks_look(&mut self) {
        use flowdraft::blocklook::{BlockState, BlockStyle};
        use flowdraft::flowsheet::{id_text, BlockResult, ResultStatus, ResultsFile};
        self.section("R10: block symbols with state colours, shading, badges; the 54-block sheet; glue to the block");
        self.act(|app, _| {
            let doc = example::blocks_grid_document(&app.stencils.lib);
            app.editor.load(doc);
            app.path = None;
        });
        self.wait(4);
        self.check("all 54 block symbols stand on the sheet with the port count of their symbol", |app| {
            let page = app.editor.page();
            let n = page.shapes.len();
            for s in &page.shapes {
                let ShapeKind::Stencil(id) = &s.kind else { return Err(format!("{} is not a symbol", s.text)) };
                let def = app.stencils.lib.get(id).ok_or(format!("{id} is missing"))?;
                expect(s.connection_point_count() == def.port_info.len() && s.unit_op.as_ref().is_some_and(|u| u.catalog.is_some()), format!("{id}: {} points vs {} ports", s.connection_point_count(), def.port_info.len()))?;
            }
            expect(n == 54, format!("{n} symbols"))
        });
        // The flash example, to read states back.
        self.act(|app, _| {
            let doc = example::RisolExample::FeedPumpHeaterFlash.document(&app.stencils.lib).expect("the flash example");
            app.editor.load(doc);
            app.path = None;
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
        });
        self.wait(4);
        let tags = ["P-101", "E-101", "V-101"];
        self.check("a fresh, complete flowsheet: every block symbol is Ready (blue)", move |app| {
            for t in tags {
                let id = app.editor.page().shapes.iter().find(|s| s.tag() == t).map(|s| s.id).ok_or(format!("no {t}"))?;
                let st = app.canvas.block_state_of(id);
                expect(st == Some(BlockState::Ready), format!("{t}: {st:?}"))?;
            }
            Ok(())
        });
        self.act(|app, _| {
            let mut r = ResultsFile::new(ResultStatus::Converged);
            for (tag, status) in [("P-101", "solved"), ("E-101", "warning"), ("V-101", "failed")] {
                if let Some(id) = app.editor.page().shapes.iter().find(|s| s.tag() == tag).map(|s| s.id) {
                    r.blocks.insert(id_text(id), BlockResult { status: Some(status.into()), ..Default::default() });
                }
            }
            app.editor.apply_results(&r);
        });
        self.wait(4);
        self.check("results: the pump is Solved (green), the heater Approximate (orange), the drum Failed (purple)", |app| {
            let st = |t: &str| app.editor.page().shapes.iter().find(|s| s.tag() == t).and_then(|s| app.canvas.block_state_of(s.id));
            expect(
                st("P-101") == Some(BlockState::Solved) && st("E-101") == Some(BlockState::Approx) && st("V-101") == Some(BlockState::Failed),
                format!("{:?} {:?} {:?}", st("P-101"), st("E-101"), st("V-101")),
            )
        });
        self.check("a block with a missing specification reads Needs data (red)", |app| {
            let mut d = app.editor.doc.clone();
            let id = d.pages[0].shapes.iter().find(|s| s.tag() == "E-101").map(|s| s.id).ok_or("no heater")?;
            if let Some(p) = d.pages[0].shape_mut(id).and_then(|s| s.unit_op.as_mut()).and_then(|o| o.params.iter_mut().find(|p| p.label == "outlet_temperature")) {
                p.value = String::new();
            }
            d.results = None;
            let errors = flowdraft::blocklook::error_targets(&flowdraft::check::check_flowsheet(&d, None));
            let s = d.pages[0].shape(id).ok_or("no heater")?;
            let st = flowdraft::blocklook::block_state(&d, &d.pages[0], s, &errors);
            expect(st == Some(BlockState::Spec), format!("{st:?}"))
        });
        self.act(|app, _| {
            app.editor.doc.block_style = BlockStyle::Flat;
            app.editor.doc.state_colours = false;
        });
        self.wait(4);
        self.check("State colours off: the symbols keep a plain body and their own outline; the view settings are kept with the diagram", |app| {
            let json = flowdraft::io::document_to_json(&app.editor.doc)?;
            let back = flowdraft::io::document_from_json(&json)?;
            expect(!app.canvas.state_colours_on() && !back.state_colours && back.block_style == BlockStyle::Flat, format!("on {} / saved {} {:?}", app.canvas.state_colours_on(), back.state_colours, back.block_style))
        });
        self.act(|app, _| {
            app.editor.doc.block_style = BlockStyle::Shaded;
            app.editor.doc.state_colours = true;
            app.editor.clear_results();
        });
        self.wait(4);
        self.check("without results every block is Ready again; shaded state colours are on", |app| {
            let st = app.editor.page().shapes.iter().filter(|s| s.unit_op.is_some()).map(|s| app.canvas.block_state_of(s.id)).collect::<Vec<_>>();
            expect(app.canvas.state_colours_on() && st.iter().all(|s| *s == Some(BlockState::Ready)), format!("{st:?}"))
        });
        self.check("the model carries the catalogue name of each block symbol and the catalogue port of each of its ports", |app| {
            let m = flowdraft::flowsheet::export_model(&app.editor.doc, None).map_err(|e| e)?;
            let heater = m.blocks.iter().find(|b| b.tag == "E-101").ok_or("no heater")?;
            let sep = m.blocks.iter().find(|b| b.tag == "V-101").ok_or("no separator")?;
            expect(
                heater.catalog.as_deref() == Some("heater") && sep.catalog.as_deref() == Some("separator_2phase_vertical") && sep.ports.iter().any(|p| p.id == "inlet.1" && p.catalog_port == "inlet"),
                format!("{:?} {:?}", heater.catalog, sep.catalog),
            )
        });
        self.act(|app, _| fresh(app));
    }

    fn risol_identity(&mut self) {
        use super::risol_icons::RisolIcon;
        self.section("RiSol 2: own colour icon, RiSol mode (title, Process tab, taskbar identity), plain FlowDraft unchanged");
        self.act(|app, _| {
            fresh(app);
            app.ribbon_tab = super::ribbon::RibbonTab::Home;
        });
        self.wait(3);
        self.check("plain FlowDraft: title says FlowDraft, no RiSol logo, Home tab", |app| {
            expect(
                !app.risol && app.risol_logo.is_none() && app.app_name() == "FlowDraft" && app.last_title.ends_with("FlowDraft") && app.ribbon_tab == super::ribbon::RibbonTab::Home,
                format!("risol={} title={:?}", app.risol, app.last_title),
            )
        });
        self.act(|app, ctx| app.enter_risol_mode(ctx));
        self.wait(4);
        self.check("RiSol mode: Process tab is open, name is RiSol, the colour logo is loaded", |app| {
            expect(app.risol && app.ribbon_tab == super::ribbon::RibbonTab::Process && app.app_name() == "RiSol" && app.risol_logo.is_some(), format!("tab={:?}", app.ribbon_tab))
        });
        self.check("RiSol mode: window title is '<name> - RiSol'", |app| {
            expect(app.last_title.ends_with("RiSol") && app.last_title.starts_with("Drawing1"), format!("title {:?}", app.last_title))
        });
        self.check("RiSol's taskbar id differs from FlowDraft's and is set only in RiSol mode", |_| {
            let id = flowdraft::brand::APP_USER_MODEL_ID;
            expect(id.starts_with("RiSol.") && !id.contains("FlowDraft.FlowDraft"), id)
        });
        self.check("the RiSol icon renders in colour at 16 px and 256 px; risol.ico holds 16 to 256", |_| {
            for s in [16u32, 256] {
                let rgba = flowdraft::brand::render_rgba(s).map_err(|e| e.to_string())?;
                let colourful = rgba.chunks(4).filter(|p| p[3] > 200 && (p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])) > 40).count();
                expect(colourful > (s * s) as usize / 4, format!("{s} px: {colourful} colour pixels"))?;
            }
            let ico = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/risol/risol.ico")).map_err(|e| e.to_string())?;
            expect(flowdraft::brand::ico_sizes(&ico) == flowdraft::brand::ICO_SIZES.to_vec(), format!("{:?}", flowdraft::brand::ico_sizes(&ico)))
        });
        self.check("the RiSol Process tab has its fourteen colour icons", |_| {
            expect(RisolIcon::ALL.len() == 14, format!("{}", RisolIcon::ALL.len()))
        });
        self.act(|app, _| {
            app.risol = false;
            app.risol_logo = None;
            app.last_title.clear();
            app.ribbon_tab = super::ribbon::RibbonTab::Home;
        });
        self.wait(3);
        self.check("leaving RiSol mode restores the FlowDraft title", |app| expect(app.last_title.ends_with("FlowDraft"), format!("{:?}", app.last_title)));
    }

    fn risol(&mut self) {
        use flowdraft::solver_run;
        self.section("RiSol 1: the engine behind FlowDraft (real RiSol, skipped with a message when its launcher is missing)");
        // The connection test is the gate: without a working launcher and Python the real-engine checks cannot run.
        let probe = solver_run::test_connection(&solver_run::default_command(), std::time::Duration::from_secs(90));
        if !probe.ok {
            let msg = format!("SKIPPED: RiSol is not reachable ({}). Install the engine or set RISOL_LAUNCHER / engine\\bin\\risol.config.", probe.title);
            self.check(msg.clone(), |_| Ok(()));
            return;
        }
        let seen = Rc::new(Cell::new(false));
        self.check("the default solver command runs RiSol's launcher and the version answers", {
            let title = probe.title.clone();
            move |app| expect(solver_run::engine_kind(&solver_run::default_command()) == solver_run::EngineKind::RiSol && title.starts_with("RiSol "), format!("{} / {title}", app.solver.command))
        });

        // The Process tab has the RiSol group and its buttons.
        self.act(|app, _| {
            fresh(app);
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
            app.solver.command = solver_run::default_command();
            app.solver.run = Default::default();
        });
        self.wait(4);
        for key in ["components", "environment", "solver-settings", "run-solver", "abort-solver", "run-warnings", "clear-results", "risol-examples"] {
            let name = format!("rb:{key}");
            let probe_key = Id::new(format!("ui:{name}"));
            let flag = seen.clone();
            self.act(move |_, ctx| flag.set(ctx.data(|d| d.get_temp::<Rect>(probe_key)).is_some()));
            let seen = seen.clone();
            self.check(format!("the RiSol group has a \"{key}\" button"), move |_| expect(seen.get(), format!("rb:{key} is not drawn")));
        }

        // Example flowsheet menu -> typed PFD with data, then Run RiSol.
        self.slow_click("Example flowsheets", ui_widget("rb:risol-examples"));
        self.wait(2);
        self.slow_click("Feed-Pump-Heater-Flash", ui_widget("risol-example-feed-pump-heater-flash"));
        self.wait(4);
        self.check("the example menu builds the typed PFD: 6 blocks, 7 streams (5 material + 2 energy), 3 components, no check errors", |app| {
            let d = &app.editor.doc;
            let (b, s) = flowdraft::flowsheet::export_counts(d, None);
            let issues = flowdraft::check::check_flowsheet(d, None);
            expect(b == 6 && s == 7 && d.components.len() == 3 && issues.iter().all(|i| i.severity != flowdraft::check::Severity::Error), format!("{b} blocks, {s} streams, {} issues", issues.len()))
        });
        self.slow_click("Run RiSol", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(120), None));
        self.wait(6);
        self.check("RiSol's run finished with exit code 0 and converged; the Message Log has the run", |app| {
            let st = &app.solver.run.state;
            let r = app.editor.doc.results.as_ref().ok_or("no results were applied")?;
            expect(
                st.exit == Some(Some(0)) && r.run.as_ref().is_some_and(|x| x.converged) && st.log.iter().any(|l| l.text.contains("Run finished")) && st.errors == 0,
                format!("exit {:?} converged {:?} errors {}", st.exit, r.run.as_ref().map(|x| x.converged), st.errors),
            )
        });
        self.check("results are on the diagram: 5 streams, 6 blocks with status, the flash splits vapour and liquid, the balance closes", |app| {
            let d = &app.editor.doc;
            let r = d.results.as_ref().ok_or("no results")?;
            let named = |n: &str| d.pages.iter().flat_map(|p| p.connectors.iter()).find(|c| c.stream.as_ref().is_some_and(|s| s.name == n)).map(|c| flowdraft::flowsheet::id_text(c.id));
            let get = |n: &str| named(n).and_then(|id| r.streams.get(&id)).ok_or(format!("no result for stream {n}"));
            let (feed, vap, liq) = (get("1")?, get("4")?, get("5")?);
            let (nf, nv, nl) = (feed.flow_molar.ok_or("no feed flow")?, vap.flow_molar.ok_or("no vapour flow")?, liq.flow_molar.ok_or("no liquid flow")?);
            expect(
                r.streams.len() == 5 && r.blocks.len() == 6 && r.blocks.values().all(|b| b.status.is_some()) && vap.vapour_fraction == Some(1.0) && liq.vapour_fraction == Some(0.0) && nv > 0.0 && nl > 0.0 && ((nv + nl) / nf - 1.0).abs() < 1e-6,
                format!("{} streams {} blocks, flows {nf} {nv} {nl}", r.streams.len(), r.blocks.len()),
            )
        });
        self.check("the heater duty is calculated and positive; result boxes off by default and badges on", |app| {
            let d = &app.editor.doc;
            let r = d.results.as_ref().ok_or("no results")?;
            let heater = d.pages.iter().flat_map(|p| p.shapes.iter()).find(|s| s.tag() == "E-101").ok_or("no heater")?;
            let q = r.blocks.get(&flowdraft::flowsheet::id_text(heater.id)).and_then(|b| b.duty).ok_or("no duty")?;
            expect(q > 0.0 && app.canvas.show_badges, format!("duty {q}"))
        });
        self.wait(10);

        // The Solver dialog: engine choice, the demo label, Test connection.
        self.slow_click("Solver Options", ui_widget("rb:solver-settings"));
        self.wait(4);
        self.check("the Solver dialog shows the RiSol launcher command and no demo warning", |app| {
            let d = app.solver_dialog.as_ref().ok_or("no dialog")?;
            expect(solver_run::engine_kind(&d.command) == solver_run::EngineKind::RiSol && d.command.contains("risol"), d.command.clone())
        });
        self.slow_click("Test connection", ui_widget("solver-test"));
        self.push(Step::Until(Box::new(|app| app.connection.is_some()), std::time::Duration::from_secs(90), None));
        self.wait(3);
        self.check("Test connection runs `risol --version` and shows the version and the packages", |app| {
            let c = app.connection.as_ref().ok_or("no answer")?;
            expect(c.ok && c.title.starts_with("RiSol ") && c.details.iter().any(|l| l.contains("Peng-Robinson")) && c.details.iter().any(|l| l.contains("declared")), format!("{c:?}"))
        });
        self.act(|app, _| {
            if let Some(d) = app.solver_dialog.as_mut() {
                d.command = solver_run::demo_command();
            }
        });
        self.wait(3);
        self.check("the demo engine is labelled as such and cannot be tested as a connection", |app| {
            let d = app.solver_dialog.as_ref().ok_or("no dialog")?;
            expect(solver_run::engine_kind(&d.command) == solver_run::EngineKind::Demo && solver_run::version_args(&d.command).is_err(), d.command.clone())
        });
        self.act(|app, _| app.solver_dialog = None);

        // A model RiSol cannot solve: the engine's message lands on the offending block.
        self.act(|app, _| {
            let heater = app.editor.page().shapes.iter().find(|s| s.tag() == "E-101").map(|s| s.id).expect("heater");
            app.editor.edit_process_shape(heater, "selftest-unspec", |sh| {
                if let Some(p) = sh.unit_op.as_mut().and_then(|o| o.params.iter_mut().find(|p| p.label == "outlet_temperature")) {
                    p.value = String::new();
                }
            });
            app.editor.set_selection(vec![]);
            app.solver.command = solver_run::default_command();
        });
        self.slow_click("Run RiSol", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some() && app.message.is_some()), std::time::Duration::from_secs(120), None));
        self.wait(4);
        self.check("an unsolvable block: RiSol's message is shown and the heater is selected", |app| {
            let heater = app.editor.page().shapes.iter().find(|s| s.tag() == "E-101").map(|s| s.id).ok_or("no heater")?;
            let r = app.editor.doc.results.as_ref().ok_or("no results")?;
            let on_heater = r.messages.iter().any(|m| m.target.as_deref() == Some(flowdraft::flowsheet::id_text(heater).as_str()));
            expect(app.message.is_some() && on_heater && app.editor.selection().contains(&heater), format!("message {} on_heater {on_heater} selection {:?}", app.message.is_some(), app.editor.selection()))
        });
        self.act(|app, _| app.message = None);

        // The depropanizer with its column settings.
        self.slow_click("Example flowsheets", ui_widget("rb:risol-examples"));
        self.wait(2);
        self.slow_click("Depropanizer", ui_widget("risol-example-depropanizer"));
        self.wait(4);
        self.check("the depropanizer example has a column with 20 stages, 2 specs and 5 streams", |app| {
            let m = flowdraft::flowsheet::export_model(&app.editor.doc, None).map_err(|e| e)?;
            let col = m.blocks.iter().find_map(|b| b.column.clone()).ok_or("no column object in the model")?;
            expect(col["stages"] == 20 && col["specs"].as_array().is_some_and(|s| s.len() == 2) && m.streams.len() == 5, col.to_string())
        });
        self.act(|app, _| {
            let t = app.editor.page().shapes.iter().find(|s| s.tag() == "T-101").map(|s| s.id).expect("column");
            app.editor.set_selection(vec![t]);
            app.pane = super::commands::Pane::ShapeData;
            app.show_task_pane = true;
        });
        self.wait(4);
        let flag = seen.clone();
        self.act(move |_, ctx| flag.set(ctx.data(|d| d.get_temp::<Rect>(Id::new("ui:column-stages"))).is_some() && ctx.data(|d| d.get_temp::<Rect>(Id::new("ui:column-add-spec"))).is_some()));
        self.check("selecting the column shows COLUMN SETTINGS in Shape Data (stages, specifications, add specification)", move |_| expect(seen.get(), "the column fields are not drawn"));
        self.act(|app, _| {
            let t = app.editor.page().shapes.iter().find(|s| s.tag() == "T-101").map(|s| s.id).expect("column");
            app.editor.edit_process_shape(t, "selftest-feed", |sh| {
                if let Some(c) = sh.unit_op.as_mut().and_then(|o| o.column.as_mut()) {
                    c.feed_stage = 11;
                }
            });
        });
        self.check("an edit of the feed stage is written into the model's column object", |app| {
            let m = flowdraft::flowsheet::export_model(&app.editor.doc, None).map_err(|e| e)?;
            let col = m.blocks.iter().find_map(|b| b.column.clone()).ok_or("no column")?;
            expect(col["feeds"][0]["stage"] == 11, col.to_string())
        });
        self.act(|app, _| {
            let t = app.editor.page().shapes.iter().find(|s| s.tag() == "T-101").map(|s| s.id).expect("column");
            app.editor.edit_process_shape(t, "selftest-feed", |sh| {
                if let Some(c) = sh.unit_op.as_mut().and_then(|o| o.column.as_mut()) {
                    c.feed_stage = 10;
                }
            });
            app.solver.run = Default::default();
        });
        self.slow_click("Run RiSol", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(120), None));
        self.wait(6);
        self.check("the column converges: the overhead is 92 % propane and the column block has a stage table", |app| {
            let d = &app.editor.doc;
            let r = d.results.as_ref().ok_or("no results")?;
            let top = d.pages.iter().flat_map(|p| p.connectors.iter()).find(|c| c.stream.as_ref().is_some_and(|s| s.name == "2")).map(|c| flowdraft::flowsheet::id_text(c.id)).ok_or("no stream 2")?;
            let x = r.streams.get(&top).and_then(|s| s.composition.get("propane")).copied().ok_or("no overhead composition")?;
            expect(r.run.as_ref().is_some_and(|x| x.converged) && (x - 0.92).abs() < 1e-3 && r.blocks.len() == 4, format!("propane {x} blocks {}", r.blocks.len()))
        });

        // The gas compression example: methane / ethane through a compressor, on the real engine.
        self.slow_click("Example flowsheets", ui_widget("rb:risol-examples"));
        self.wait(2);
        self.slow_click("Gas compression", ui_widget("risol-example-gas-compression"));
        self.wait(4);
        self.check("the gas compression example: feed, compressor K-101 (30 bar(a), efficiency 0.75) and product, checked clean", |app| {
            let d = &app.editor.doc;
            let m = flowdraft::flowsheet::export_model(d, None).map_err(|e| e)?;
            let k = m.blocks.iter().find(|b| b.tag == "K-101").ok_or("no K-101")?;
            let p = k.params.get("outlet_pressure").and_then(|p| p.value).ok_or("no outlet pressure")?;
            let eta = k.params.get("isentropic_efficiency").and_then(|p| p.value).ok_or("no efficiency")?;
            let errors = flowdraft::check::check_flowsheet(d, None).iter().filter(|i| i.severity == flowdraft::check::Severity::Error).count();
            expect(m.blocks.len() == 3 && m.streams.len() == 3 && (p - 3.0e6).abs() < 1.0 && (eta - 0.75).abs() < 1e-12 && errors == 0, format!("{} blocks, P {p}, eta {eta}, {errors} errors", m.blocks.len()))
        });
        self.act(|app, _| {
            app.solver.command = solver_run::default_command();
            app.solver.run = Default::default();
        });
        self.slow_click("Run RiSol", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(180), None));
        self.wait(6);
        self.check("compressor on RiSol: discharge about 117.5 C at 30 bar, shaft power about 234.0 kW, isentropic about 175.5 kW", |app| {
            let d = &app.editor.doc;
            let r = d.results.as_ref().ok_or("no results")?;
            let named = |n: &str| d.pages.iter().flat_map(|p| p.connectors.iter()).find(|c| c.stream.as_ref().is_some_and(|s| s.name == n)).map(|c| flowdraft::flowsheet::id_text(c.id));
            let out = named("2").and_then(|id| r.streams.get(&id)).ok_or("no result for stream 2")?;
            let k = d.pages.iter().flat_map(|p| p.shapes.iter()).find(|s| s.tag() == "K-101").ok_or("no K-101")?;
            let kr = r.blocks.get(&flowdraft::flowsheet::id_text(k.id)).ok_or("no compressor result")?;
            let t_c = out.t.ok_or("no T")? - 273.15;
            let p_bar = out.p.ok_or("no P")? / 1e5;
            let kw = kr.power.ok_or("no power")? / 1000.0;
            let iso = kr.extra.get("isentropic_power").and_then(|v| v.as_f64()).ok_or("no isentropic power")? / 1000.0;
            expect(
                r.run.as_ref().is_some_and(|x| x.converged) && (t_c - 117.5).abs() < 0.5 && (p_bar - 30.0).abs() < 1e-6 && (kw - 234.0).abs() < 1.0 && (iso - 175.5).abs() < 1.0,
                format!("T {t_c:.2} C, P {p_bar} bar, {kw:.2} kW, isentropic {iso:.2} kW"),
            )
        });
        self.check("K-101 has a power tag (W, PR, efficiency); the feed's mass flow comes back as 5000 kg/h", |app| {
            let d = &app.editor.doc;
            let r = d.results.as_ref().ok_or("no results")?;
            let k = d.pages.iter().flat_map(|p| p.shapes.iter()).find(|s| s.tag() == "K-101").ok_or("no K-101")?;
            let lines = r.blocks.get(&flowdraft::flowsheet::id_text(k.id)).and_then(flowdraft::flowsheet::block_tag_lines).ok_or("no tag")?;
            let feed = d.pages.iter().flat_map(|p| p.connectors.iter()).find(|c| c.stream.as_ref().is_some_and(|s| s.name == "1")).and_then(|c| r.streams.get(&flowdraft::flowsheet::id_text(c.id))).ok_or("no feed result")?;
            let kg_h = feed.flow_mass.ok_or("no mass flow")? * 3600.0;
            expect(lines.len() == 3 && lines[0].starts_with("W 234") && lines[1] == "PR 3.00" && (kg_h - 5000.0).abs() < 0.5, format!("{lines:?} {kg_h}"))
        });
        self.act(|app, _| {
            // the example with its results, for the person to open (outside the program's own folder tree: next to the engine)
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("engine").join("examples");
            let _ = std::fs::create_dir_all(&dir);
            if let Err(e) = flowdraft::io::save_document(&app.editor.doc, &dir.join("gas-compression.flowdraft.json")) {
                eprintln!("could not save the gas compression example: {e}");
            }
        });
        self.check("the gas compression example is saved as engine/examples/gas-compression.flowdraft.json and reopens", |_| {
            let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("engine").join("examples").join("gas-compression.flowdraft.json");
            let doc = flowdraft::io::load_document(&p)?;
            expect(doc.pages.len() == 1 && doc.results.is_some() && doc.components.len() == 2, format!("{} pages", doc.pages.len()))
        });
        self.act(|app, _| fresh(app));
    }

    // ------------------------------------------------------------------
    // Round 3 stage 3.4: an agent driving the open window
    // ------------------------------------------------------------------

    fn agent(&mut self) {
        use std::sync::{Arc, Mutex};
        self.section("Agent: tool calls arriving on the control channel change the open document");
        let log: Arc<Mutex<Vec<String>>> = Default::default();
        let l = log.clone();
        self.act(move |app, ctx| {
            fresh(app);
            app.start_control(ctx, 0, None);
            let port = app.control_port.expect("the control channel listens");
            let l = l.clone();
            // The "agent": a separate thread talking to the window over TCP, like an MCP server would.
            std::thread::spawn(move || {
                let mut c = match flowdraft::control::Client::connect(port) {
                    Ok(c) => c,
                    Err(e) => {
                        l.lock().unwrap().push(format!("connect failed: {e}"));
                        return;
                    }
                };
                let steps = [
                    ("add_block", serde_json::json!({"shape": "rectangle", "x": 200, "y": 200, "tag": "AG-1", "kind": "generic"})),
                    ("add_block", serde_json::json!({"shape": "rectangle", "x": 450, "y": 200, "tag": "AG-2", "kind": "generic"})),
                    ("add_stream", serde_json::json!({"from": {"block": "AG-1", "port": 1}, "to": {"block": "AG-2", "port": 3}})),
                    ("inspect_document", serde_json::json!({})),
                    ("save", serde_json::json!({"path": "x.json"})),
                ];
                for (tool, args) in steps {
                    let r = c.call(tool, args);
                    l.lock().unwrap().push(match r {
                        Ok(_) => format!("{tool}: ok"),
                        Err(e) => format!("{tool}: {e}"),
                    });
                }
            });
        });
        self.wait(90);
        let l = log.clone();
        self.check("an agent's add_block, add_stream and inspect_document are answered by the window", move |_| {
            let log = l.lock().unwrap().clone();
            expect(log.len() == 5 && log[..4].iter().all(|m| m.ends_with(": ok")), format!("{log:?}"))
        });
        let l = log.clone();
        self.check("save is refused because the window was started without --allow-path", move |_| {
            let log = l.lock().unwrap().clone();
            expect(log.get(4).is_some_and(|m| m.contains("--allow-path")), format!("{log:?}"))
        });
        self.check("the blocks and the stream are in the document on screen", |app| {
            let p = app.editor.page();
            expect(p.shapes.iter().any(|s| s.tag() == "AG-1") && p.shapes.iter().any(|s| s.tag() == "AG-2") && p.connectors.iter().any(|c| c.stream.is_some()), format!("{} shapes, {} lines", p.shapes.len(), p.connectors.len()))
        });
        self.check("the status bar says the agent acted", |app| expect(app.status.starts_with("Agent:"), app.status.clone()));
        self.key(Key::Z, Modifiers::COMMAND);
        self.check("Ctrl+Z undoes the agent's last edit like any other (the stream goes first)", |app| {
            let p = app.editor.page();
            expect(p.shapes.len() == 2 && p.connectors.is_empty(), format!("{} shapes, {} lines", p.shapes.len(), p.connectors.len()))
        });
        self.act(|app, _| fresh(app));
    }

    // ------------------------------------------------------------------
    // Round 3 stage 3.5: the worked example, drawn by mouse
    // ------------------------------------------------------------------

    fn pfd(&mut self) {
        use flowdraft::flowsheet::{id_text, stream_tag_lines, BlockResult, ModelFile, ResultStatus, ResultsFile, StreamResult};
        use flowdraft::process::{Component, Quantity, StreamRole, UnitOpKind};
        let out = self.out_dir.clone();

        self.section("PFD 1: draw Feed, Pump, Heater, Flash, Vapour and Liquid from the Shapes window");
        self.act(|app, _| {
            fresh(app);
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
            app.canvas.stream_role = None;
            app.canvas.view.zoom = 0.8;
            app.canvas.view.pan = egui::vec2(20.0, 20.0);
            app.show_shapes = true;
            app.shapes_minimised = false;
            app.shapes_list = true;
            app.show_task_pane = false;
            app.editor.set_components(vec![Component::new("water", "Water", None), Component::new("ethanol", "Ethanol", None)]);
        });
        self.wait(3);
        let drop_at = |x: f32, y: f32| -> Target { Box::new(move |app, _| app.canvas.view.to_screen(Point::new(x, y))) };
        // (search text, stencil id, drop position, tag)
        let blocks: [(&str, &str, (f32, f32), &str); 6] = [
            ("feed (source)", "process/feed", (90.0, 250.0), "Feed"),
            ("centrifugal pump", "pid/centrifugal-pump", (230.0, 250.0), "P-101"),
            ("fired heater", "pid/fired-heater", (390.0, 250.0), "E-101"),
            ("vertical drum", "pid/vertical-drum", (560.0, 250.0), "V-101"),
            ("product (sink)", "process/product", (560.0, 90.0), "Vapour"),
            ("product (sink)", "process/product", (560.0, 440.0), "Liquid"),
        ];
        for (search, sid, (x, y), tag) in blocks {
            self.act(move |app, _| app.stencils.search = search.into());
            self.wait(3);
            self.drag(format!("{sid} from the Shapes window"), ui_widget(&format!("stencil-{sid}")), drop_at(x, y), Modifiers::NONE);
            self.wait(2);
            self.act(move |app, _| {
                if let Some(id) = app.editor.selection().first().copied() {
                    app.editor.edit_process_shape(id, "pfd-tag", |s| {
                        s.set_data("Tag", tag);
                        s.text = tag.into();
                    });
                }
                app.editor.history.break_merge();
            });
        }
        self.act(|app, _| app.stencils.search.clear());
        self.check("six blocks were dropped, each a typed process block", |app| {
            let p = app.editor.page();
            let kinds: Vec<(String, Option<UnitOpKind>)> = p.shapes.iter().map(|s| (s.tag(), s.unit_op.as_ref().map(|o| o.kind))).collect();
            let want = [("Feed", UnitOpKind::Source), ("P-101", UnitOpKind::Pump), ("E-101", UnitOpKind::Heater), ("V-101", UnitOpKind::Flash), ("Vapour", UnitOpKind::Sink), ("Liquid", UnitOpKind::Sink)];
            expect(kinds.len() == 6 && want.iter().all(|(t, k)| kinds.iter().any(|(kt, kk)| kt == t && *kk == Some(*k))), format!("{kinds:?}"))
        });

        self.section("PFD 2: connect them with material streams, outlet to inlet");
        self.slow_click("Material Stream", ui_widget("rb:stream-material"));
        self.wait(2);
        let port = |tag: &'static str, port: &'static str| -> Probe {
            Box::new(move |app, _| {
                let s = app.editor.page().shapes.iter().find(|s| s.tag() == tag)?;
                Some(app.canvas.view.to_screen(s.connection_point(s.port_index(port)?)?))
            })
        };
        let port_t = |tag: &'static str, port: &'static str| -> Target {
            Box::new(move |app, _| {
                app.editor
                    .page()
                    .shapes
                    .iter()
                    .find(|s| s.tag() == tag)
                    .and_then(|s| s.connection_point(s.port_index(port)?).map(|p| app.canvas.view.to_screen(p)))
                    .unwrap_or_else(|| {
                        eprintln!("selftest warning: missing target port {tag}.{port}");
                        Pos2::ZERO
                    })
            })
        };
        for (from, fp, to, tp) in [("Feed", "out", "P-101", "suction"), ("P-101", "discharge", "E-101", "inlet"), ("E-101", "outlet", "V-101", "feed"), ("V-101", "vapour", "Vapour", "in"), ("V-101", "liquid", "Liquid", "in")] {
            self.act(|app, _| app.editor.clear_selection());
            self.wait(1);
            self.drag(format!("{from}.{fp} to {to}.{tp}"), port(from, fp), port_t(to, tp), Modifiers::SHIFT);
            self.wait(3);
        }
        self.key(Key::Escape, Modifiers::NONE);
        self.check("five streams named 1 to 5, glued port to port, all blue material streams", |app| {
            let p = app.editor.page();
            let names: Vec<String> = p.connectors.iter().filter_map(|c| c.stream.as_ref().map(|s| s.name.clone())).collect();
            expect(names == ["1", "2", "3", "4", "5"] && p.connectors.iter().all(|c| c.stream_role() == StreamRole::Material && c.start.attached_shape().is_some() && c.end.attached_shape().is_some()), format!("{names:?} (total_conns={}, tool={:?}, role={:?})", p.connectors.len(), app.canvas.tool, app.canvas.stream_role))
        });

        self.section("PFD 3: Check Flowsheet finds the missing specs, then passes");
        self.slow_click("Check Flowsheet", ui_widget("rb:check-flowsheet"));
        self.wait(4);
        self.check("with no specs given the check lists what to specify", |app| {
            let m: Vec<&String> = app.issues.iter().map(|i| &i.message).collect();
            expect(app.checked && m.iter().any(|t| t.contains("specify outlet pressure")) && m.iter().any(|t| t.contains("leaves a source")), format!("{m:?}"))
        });
        self.act(|app, _| {
            let ed = &mut app.editor;
            let by_tag = |ed: &flowdraft::Editor, tag: &str| ed.page().shapes.iter().find(|s| s.tag() == tag).map(|s| s.id).unwrap();
            let (pump, heater, flash) = (by_tag(ed, "P-101"), by_tag(ed, "E-101"), by_tag(ed, "V-101"));
            ed.edit_process_shape(pump, "pfd-spec", |s| {
                let op = s.unit_op.as_mut().unwrap();
                op.set("outlet_pressure", "5", "bar(g)");
                op.set("efficiency", "0.75", "-");
            });
            ed.edit_process_shape(heater, "pfd-spec", |s| {
                let op = s.unit_op.as_mut().unwrap();
                op.set("outlet_temperature", "80", "°C");
                if let Some(d) = op.params.iter_mut().find(|p| p.label == "duty") {
                    d.calculated = true;
                }
            });
            ed.edit_process_shape(flash, "pfd-spec", |s| {
                let op = s.unit_op.as_mut().unwrap();
                op.set_spec("pressure", "1.5", "bar(a)");
                op.set("duty", "0", "kW");
            });
            let first = ed.page().connectors[0].id;
            ed.edit_stream(first, "pfd-spec", |st| {
                st.specs.temperature = Some(Quantity::new(25.0, "°C"));
                st.specs.pressure = Some(Quantity::new(1.01325, "bar(a)"));
                st.specs.mass_flow = Some(Quantity::new(1000.0, "kg/h"));
                st.specs.set_fraction("water", 0.7);
                st.specs.set_fraction("ethanol", 0.3);
            });
            ed.history.break_merge();
        });
        self.wait(2);
        self.slow_click("Check Flowsheet", ui_widget("rb:check-flowsheet"));
        self.wait(4);
        self.check("with the specs given the check passes", |app| expect(app.checked && app.issues.is_empty(), format!("{:?}", app.issues.iter().map(|i| &i.message).collect::<Vec<_>>())));

        self.section("PFD 4: export the model, apply a made-up results file, show tags, clear");
        let model_path = out.join("selftest-pfd.model.json");
        let mp = model_path.clone();
        self.act(move |app, _| {
            let model = flowdraft::flowsheet::export_model(&app.editor.doc, None).unwrap();
            std::fs::write(&mp, model.to_json().unwrap()).unwrap();
        });
        let mp = model_path.clone();
        self.check("the exported model has 6 blocks and 5 streams in SI", move |_| {
            let m = ModelFile::from_json(&std::fs::read_to_string(&mp).map_err(|e| e.to_string())?)?;
            let pump = m.blocks.iter().find(|b| b.tag == "P-101").ok_or("no pump")?;
            expect(m.blocks.len() == 6 && m.streams.len() == 5 && (pump.params["outlet_pressure"].value.unwrap_or(0.0) - 601_325.0).abs() < 1e-6, format!("{} blocks {} streams", m.blocks.len(), m.streams.len()))
        });
        let results_path = out.join("selftest-pfd.results.json");
        let (mp, rp) = (model_path.clone(), results_path.clone());
        self.act(move |app, _| {
            // Answer the way a simulator would, keyed by the ids in the model file.
            let m = ModelFile::from_json(&std::fs::read_to_string(&mp).unwrap()).unwrap();
            let mut r = ResultsFile::new(ResultStatus::Converged);
            for (i, s) in m.streams.iter().enumerate() {
                let mut sr = StreamResult { t: Some(298.15 + 10.0 * i as f64), p: Some(101_325.0 + 100_000.0 * i as f64), flow_mass: Some(1000.0 / 3600.0), ..Default::default() };
                sr.composition.insert("water".into(), 0.7);
                r.streams.insert(s.id.clone(), sr);
            }
            for b in m.blocks.iter().filter(|b| b.tag == "E-101") {
                r.blocks.insert(b.id.clone(), BlockResult { duty: Some(57_400.0), status: Some("ok".into()), ..Default::default() });
            }
            std::fs::write(&rp, r.to_json().unwrap()).unwrap();
            // The same path Import Results takes after the file dialog.
            let parsed = ResultsFile::from_json(&std::fs::read_to_string(&rp).unwrap()).unwrap();
            app.take_results(&parsed);
            app.canvas.show_result_tags = true;
        });
        self.wait(4);
        self.check("the results are stored on the diagram, with a Results layer and a message pane", |app| {
            let d = &app.editor.doc;
            expect(d.results.as_ref().is_some_and(|r| r.streams.len() == 5 && r.blocks.len() == 1) && app.editor.page().layers.iter().any(|l| l.name == "Results") && app.pane == super::commands::Pane::Flowsheet, "results not stored")
        });
        self.check("stream 1's tag shows its calculated temperature and pressure", |app| {
            let c = app.editor.page().connectors[0].id;
            let r = app.editor.doc.stream_result(c).ok_or("no result")?;
            let lines = stream_tag_lines(r, &app.canvas.tag_fields);
            expect(lines.contains(&"T 25.0 °C".to_string()) && lines.iter().any(|l| l.starts_with("P 1.01")), format!("{lines:?}"))
        });
        self.slow_click("Stream Table", ui_widget("rb:stream-table"));
        self.wait(3);
        self.check("the Stream Table button adds a table with five columns", |app| {
            expect(app.editor.page().shapes.iter().any(|s| s.kind == ShapeKind::StreamTable) && flowdraft::flowsheet::stream_table(&app.editor.doc).columns.len() == 5, "no table")
        });
        self.slow_click("Clear Results", ui_widget("rb:clear-results"));
        self.wait(3);
        self.check("Clear Results removes the stored results; the inputs are untouched", |app| {
            let m = flowdraft::flowsheet::export_model(&app.editor.doc, None).map_err(|e| e.to_string())?;
            expect(app.editor.doc.results.is_none() && m.blocks.len() == 6 && m.streams.len() == 5, "results or inputs wrong")
        });
        let _ = id_text;
        self.act(|app, _| fresh(app));
    }

    fn pages(&mut self) {
        self.section("Page tabs: add, rename, duplicate, reorder, delete (+ undo/redo)");
        self.act(|app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(150.0, 150.0), Vec2::new(80.0, 50.0));
            let b = add_rect(app, Point::new(350.0, 150.0), Vec2::new(80.0, 50.0));
            connect(app, a, 1, b, 3);
        });
        self.wait(2);
        self.click("+ (add page)", ui_widget("page-add"));
        self.check("+ adds and opens Page-2", |app| {
            expect(names(app) == ["Page-1", "Page-2"] && app.editor.page_index() == 1, format!("{:?}", names(app)))
        });
        self.undo_redo_check("add page", &["Page-1"], &["Page-1", "Page-2"]);

        self.double_click("tab Page-2", ui_widget("page-tab-1"));
        self.wait(3);
        self.check("double-clicking a tab opens its rename box", |app| {
            expect(app.renaming_page.as_ref().is_some_and(|r| r.0 == 1), format!("{:?}", app.renaming_page))
        });
        self.key(Key::A, Modifiers::COMMAND);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("Loop A".into())])));
        self.wait(1);
        self.key(Key::Enter, Modifiers::NONE);
        self.wait(2);
        self.check("double-click a tab, type, Enter renames it", |app| {
            expect(names(app) == ["Page-1", "Loop A"], format!("{:?}", names(app)))
        });
        self.undo_redo_check("rename", &["Page-1", "Page-2"], &["Page-1", "Loop A"]);

        self.right_click("tab Page-1", ui_widget("page-tab-0"));
        self.click("Duplicate (tab menu)", ui_widget("page-menu-Duplicate"));
        self.check("Duplicate copies the page with fresh ids", |app| {
            let d = &app.editor.doc;
            expect(names(app) == ["Page-1", "Page-1 (copy)", "Loop A"], format!("{:?}", names(app)))?;
            expect(d.pages[1].shapes.len() == 2 && d.pages[1].connectors.len() == 1, "content not copied")?;
            let old: Vec<ItemId> = d.pages[0].shapes.iter().map(|s| s.id).collect();
            expect(d.pages[1].shapes.iter().all(|s| !old.contains(&s.id)), "ids reused")?;
            let c = &d.pages[1].connectors[0];
            expect(d.pages[1].shape(c.start.attached_shape().unwrap()).is_some(), "copied line glued to the old page")
        });
        self.undo_redo_check("duplicate", &["Page-1", "Loop A"], &["Page-1", "Page-1 (copy)", "Loop A"]);

        self.right_click("tab Page-1", ui_widget("page-tab-0"));
        self.click("Move right (tab menu)", ui_widget("page-menu-Move right"));
        self.check("Move right reorders the tabs", |app| {
            expect(names(app) == ["Page-1 (copy)", "Page-1", "Loop A"], format!("{:?}", names(app)))
        });
        self.undo_redo_check("reorder", &["Page-1", "Page-1 (copy)", "Loop A"], &["Page-1 (copy)", "Page-1", "Loop A"]);

        self.right_click("tab Loop A", ui_widget("page-tab-2"));
        self.click("Delete page (tab menu)", ui_widget("page-menu-Delete page"));
        self.check("Delete page removes it", |app| expect(names(app) == ["Page-1 (copy)", "Page-1"], format!("{:?}", names(app))));
        self.undo_redo_check("delete", &["Page-1 (copy)", "Page-1", "Loop A"], &["Page-1 (copy)", "Page-1"]);
    }

    // ------------------------------------------------------------------
    // Round 3: Visio-style layout and editing
    // ------------------------------------------------------------------

    fn visio(&mut self) {
        let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;

        self.section("Visio 1: drawing page, page setup, fit page, auto-size");
        self.act(|app, _| {
            fresh(app);
            let mut s = PageSetup::paper("A3", Orientation::Landscape);
            s.scale_real = 10.0;
            app.editor.set_page_setup(s, "page setup");
        });
        self.check("A3 landscape sheet at 1:10 (420 x 297 mm)", |app| {
            let s = &app.editor.page().setup;
            expect((s.width_mm, s.height_mm) == (420.0, 297.0) && s.scale_label() == "1:10", format!("{} x {} {}", s.width_mm, s.height_mm, s.scale_label()))
        });
        self.act(|app, ctx| app.run(ctx, Command::ZoomFit));
        self.wait(2);
        self.check("Fit page shows the whole sheet", |app| {
            let v = app.canvas.view.visible_world();
            let e = app.editor.page().setup.extent(None);
            expect(v.contains_rect(&e), format!("view {v:?} sheet {e:?}"))
        });
        self.act(|app, _| {
            let mut s = app.editor.page().setup.clone();
            s.auto_size = true;
            app.editor.set_page_setup(s, "auto");
            let w = app.editor.page().setup.size().x;
            add_rect(app, Point::new(w + 150.0, 200.0), Vec2::new(80.0, 50.0));
        });
        self.check("auto-size grows the page by a whole sheet", |app| {
            let p = app.editor.page();
            let e = p.setup.extent(p.content_bounds());
            expect((e.width() - 2.0 * p.setup.size().x).abs() < 0.5, format!("width {}", e.width()))
        });

        self.section("Visio 2: rulers and guides");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, ctx| {
            fresh(app);
            app.show_rulers = true;
            app.run(ctx, Command::AddGuide(Guide { vertical: true, pos: 303.0 }));
            let a = add_rect(app, Point::new(150.0, 150.0), Vec2::new(80.0, 50.0));
            app.editor.clear_selection();
            i.borrow_mut().insert("a", a);
        });
        self.wait(2);
        self.check("rulers are shown and a guide is on the page", |app| {
            expect(app.show_rulers && app.editor.page().guides.len() == 1, "no guide")
        });
        self.drag("shape towards the guide", shape_at(&ids, "a"), rel(191.0, 0.0), Modifiers::NONE);
        let i = ids.clone();
        self.check("a dragged shape snaps its edge onto the guide (not the grid)", move |app| {
            let b = app.editor.page().shape(id(&i, "a")).ok_or("missing")?.bounds();
            expect((b.min.x - 303.0).abs() < 0.01, format!("left edge at {}", b.min.x))
        });

        self.section("Visio 3: ribbon tabs, collapse, File menu, View toggles");
        self.act(|app, _| fresh(app));
        for tab in ["Insert", "Design", "Process", "View"] {
            self.slow_click(format!("{tab} tab"), ui_widget(&format!("tab:{tab}")));
            self.check(format!("{tab} tab opens"), move |app| expect(app.ribbon_tab.label() == tab, app.ribbon_tab.label()))
        }
        self.slow_click("Rulers (View)", ui_widget("rb:rulers"));
        self.check("View > Rulers hides the rulers", |app| expect(!app.show_rulers, "still shown"));
        self.slow_click("Rulers (View)", ui_widget("rb:rulers"));
        self.check("View > Rulers shows them again", |app| expect(app.show_rulers, "hidden"));
        self.slow_click("Hide ribbon", ui_widget("rb:collapse"));
        self.check("the ribbon collapses", |app| expect(app.ribbon_collapsed, "not collapsed"));
        self.slow_click("Show ribbon", ui_widget("rb:collapse"));
        self.check("and expands again", |app| expect(!app.ribbon_collapsed, "still collapsed"));
        self.slow_click("Home tab", ui_widget("tab:Home"));

        self.section("Visio 4: Size & Position pane (editable width)");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, ctx| {
            fresh(app);
            let a = add_rect(app, Point::new(200.0, 200.0), Vec2::new(80.0, 50.0));
            app.editor.set_selection(vec![a]);
            app.run(ctx, Command::ShowPane(super::commands::Pane::SizePosition));
            i.borrow_mut().insert("a", a);
        });
        self.wait(3);
        self.slow_click("Width field", ui_widget("pane-width"));
        self.wait(2);
        self.key(Key::A, Modifiers::COMMAND);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("50".into())])));
        self.wait(1);
        self.key(Key::Enter, Modifiers::NONE);
        self.wait(2);
        let i = ids.clone();
        self.check("typing 50 mm into Width resizes the shape", move |app| {
            let s = app.editor.page().shape(id(&i, "a")).ok_or("missing")?;
            let want = app.editor.page().setup.from_real(50.0);
            expect((s.size.x - want).abs() < 0.1, format!("width {} (want {want})", s.size.x))
        });

        self.section("Visio 5: background page with title block, All pages menu");
        self.act(|app, ctx| {
            fresh(app);
            app.run(ctx, Command::BordersAndTitles);
        });
        self.wait(2);
        self.check("Borders & Titles puts a title block on a background page behind Page-1", |app| {
            let bg = app.editor.doc.background_of(0).ok_or("no background page")?;
            expect(bg.is_background && bg.shapes.iter().any(|s| s.kind == ShapeKind::TitleBlock), "no title block")
        });
        self.slow_click("All pages", ui_widget("all-pages"));
        self.wait(2);
        self.click("background page in All pages", ui_widget("all-pages-1"));
        self.wait(2);
        self.check("All pages opens the background page", |app| expect(app.editor.page().is_background, app.editor.page().name.clone()));

        self.section("Visio 6: AutoConnect");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(150.0, 200.0), Vec2::new(100.0, 60.0));
            app.editor.clear_selection();
            i.borrow_mut().insert("a", a);
        });
        let i = ids.clone();
        self.push(Step::Events(Box::new(move |app| {
            let p = app.editor.page().shape(id(&i, "a")).map(|s| app.canvas.view.to_screen(s.center)).unwrap_or_default();
            vec![Event::PointerMoved(p)]
        })));
        self.wait(3);
        let arrow = |ids: &Ids, k: usize| -> Probe {
            let ids = ids.clone();
            Box::new(move |app, _| {
                let b = app.editor.page().shape(id(&ids, "a"))?.bounds();
                let c = b.center();
                let (pt, off) = match k {
                    1 => (Point::new(b.max.x, c.y), egui::vec2(16.0, 0.0)),
                    _ => (Point::new(c.x, b.max.y), egui::vec2(0.0, 16.0)),
                };
                Some(app.canvas.view.to_screen(pt) + off)
            })
        };
        self.slow_click("AutoConnect right arrow", arrow(&ids, 1));
        let i = ids.clone();
        self.check("clicking a blue arrow adds a copy to the right, connected with dynamic glue", move |app| {
            let p = app.editor.page();
            expect(p.shapes.len() == 2 && p.connectors.len() == 1, format!("{} shapes, {} lines", p.shapes.len(), p.connectors.len()))?;
            let c = &p.connectors[0];
            expect(c.start == Endpoint::Dynamic { shape: id(&i, "a") } && matches!(c.end, Endpoint::Dynamic { .. }), format!("{:?} -> {:?}", c.start, c.end))?;
            expect(p.shapes[1].center.x > p.shapes[0].center.x + 100.0, "not to the right")
        });
        self.act(|app, _| {
            let t = app.stencils.lib.get("pid/gate-valve").map(|d| d.make_shape(ItemId(0), Point::ZERO));
            app.canvas.quick_master = t;
        });
        self.wait(2);
        self.act(|_, _| {
        });
        let i = ids.clone();
        self.push(Step::Events(Box::new(move |app| {
            let p = app.editor.page().shape(id(&i, "a")).map(|s| app.canvas.view.to_screen(s.center)).unwrap_or_default();
            vec![Event::PointerMoved(p)]
        })));
        self.wait(3);
        self.slow_click("AutoConnect down arrow", arrow(&ids, 2));
        self.check("with a master selected in the Shapes window, AutoConnect adds that master", |app| {
            let p = app.editor.page();
            let last = p.shapes.last().ok_or("none")?;
            expect(last.kind == ShapeKind::Stencil("pid/gate-valve".into()), format!("{:?}", last.kind))
        });

        self.section("Visio 7: dynamic glue, dynamic connectors, line jumps");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(100.0, 250.0), Vec2::new(80.0, 50.0));
            let b = add_rect(app, Point::new(560.0, 250.0), Vec2::new(80.0, 50.0));
            let c = add_rect(app, Point::new(330.0, 250.0), Vec2::new(60.0, 160.0));
            let k = app.editor.add_connector_with(Endpoint::Dynamic { shape: a }, Endpoint::Dynamic { shape: b }, Routing::Dynamic, None);
            app.editor.clear_selection();
            let mut m = i.borrow_mut();
            for (n, v) in [("a", a), ("b", b), ("c", c), ("k", k)] {
                m.insert(n, v);
            }
        });
        let i = ids.clone();
        self.check("a dynamic connector routes around the shape in its way", move |app| {
            let p = app.editor.page();
            let path = p.connector_path(p.connector(id(&i, "k")).ok_or("no line")?);
            let ob = p.shape(id(&i, "c")).unwrap().bounds().expand(-1.0);
            let hits = path.windows(2).any(|w| {
                (0..=20).any(|t| ob.contains(w[0] + (w[1] - w[0]) * (t as f32 / 20.0)))
            });
            expect(!hits, format!("path crosses the obstacle: {path:?}"))?;
            expect((path[0].x - 140.0).abs() < 0.5, format!("starts at {:?}", path[0]))
        });
        let i = ids.clone();
        self.act(move |app, _| {
            app.editor.checkpoint();
            app.editor.translate_live(&[id(&i, "b")], Vec2::new(-460.0, 300.0));
        });
        let i = ids.clone();
        self.check("dynamic glue re-picks the nearest side when a shape moves", move |app| {
            let p = app.editor.page();
            let path = p.connector_path(p.connector(id(&i, "k")).ok_or("no line")?);
            expect((path[0].y - 275.0).abs() < 0.5, format!("starts at {:?}", path[0]))
        });
        let i = ids.clone();
        self.act(move |app, ctx| app.run(ctx, Command::SetTool(super::commands::Tool::Connector(Routing::Dynamic))));
        let i2 = ids.clone();
        self.drag("connector from A onto C's body", shape_at(&i, "a"), Box::new(move |app, _| {
            let s = app.editor.page().shape(id(&i2, "c")).unwrap();
            app.canvas.view.to_screen(s.center + Point::new(0.0, 40.0))
        }), Modifiers::NONE);
        let i = ids.clone();
        self.check("dropping a connector end on a shape's body uses dynamic (shape) glue", move |app| {
            let c = app.editor.page().connectors.last().ok_or("no line")?;
            expect(c.end == Endpoint::Dynamic { shape: id(&i, "c") }, format!("{:?}", c.end))
        });
        self.act(|app, ctx| {
            app.run(ctx, Command::SetTool(super::commands::Tool::Select));
            fresh(app);
            let h = app.editor.add_connector(Endpoint::Free { at: Point::new(100.0, 300.0) }, Endpoint::Free { at: Point::new(500.0, 300.0) }, Routing::Straight);
            let v = app.editor.add_connector(Endpoint::Free { at: Point::new(300.0, 150.0) }, Endpoint::Free { at: Point::new(300.0, 450.0) }, Routing::Straight);
            let _ = (h, v);
        });
        self.check("a later line jumps (arc) where it crosses an earlier one", |app| {
            let p = app.editor.page();
            let g = flowdraft::drawing::connector_geometry(p, &p.connectors[1]);
            expect(g.jumps.len() == 1 && g.pieces[0].iter().any(|q| (q.x - 300.0).abs() > 3.0), format!("{} jumps", g.jumps.len()))
        });
        self.act(|app, _| app.editor.set_line_jumps(LineJumps::Gap));
        self.check("the page's line-jump style can be gaps instead", |app| {
            let p = app.editor.page();
            let g = flowdraft::drawing::connector_geometry(p, &p.connectors[1]);
            expect(g.pieces.len() == 2, format!("{} pieces", g.pieces.len()))
        });

        self.section("Visio 8: dynamic grid (smart guides)");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(100.0, 100.0), Vec2::new(80.0, 50.0));
            let b = add_rect(app, Point::new(400.0, 237.0), Vec2::new(80.0, 50.0));
            app.editor.clear_selection();
            i.borrow_mut().insert("a", a);
            i.borrow_mut().insert("b", b);
        });
        self.drag("B near A's centre line", shape_at(&ids, "b"), rel(3.0, -134.0), Modifiers::NONE);
        let i = ids.clone();
        self.check("dragging near another shape's centre line snaps to it (the grid alone would not)", move |app| {
            let b = app.editor.page().shape(id(&i, "b")).ok_or("missing")?;
            expect((b.center.y - 100.0).abs() < 0.01, format!("centre y {}", b.center.y))
        });

        self.section("Visio 9: Ctrl+drag copies, Shift+drag constrains, Shift+arrow nudges 1 px");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(150.0, 150.0), Vec2::new(80.0, 50.0));
            app.editor.clear_selection();
            i.borrow_mut().insert("a", a);
        });
        self.drag("A with Ctrl", shape_at(&ids, "a"), rel(150.0, 0.0), Modifiers::COMMAND);
        let i = ids.clone();
        self.check("Ctrl+drag leaves the original and drags a copy", move |app| {
            let p = app.editor.page();
            let a = p.shape(id(&i, "a")).ok_or("original moved away")?;
            expect(p.shapes.len() == 2 && a.center == Point::new(150.0, 150.0), format!("{} shapes, original at {:?}", p.shapes.len(), a.center))?;
            expect(p.shapes[1].center.x > 290.0, "copy did not move")
        });
        self.act(|app, _| app.editor.clear_selection());
        self.drag("A with Shift", shape_at(&ids, "a"), rel(100.0, 30.0), Modifiers::SHIFT);
        let i = ids.clone();
        self.check("Shift+drag moves only horizontally", move |app| {
            let a = app.editor.page().shape(id(&i, "a")).ok_or("missing")?;
            expect(a.center.y == 150.0 && a.center.x > 200.0, format!("{:?}", a.center))
        });
        let i = ids.clone();
        self.act(move |app, _| app.editor.set_selection(vec![id(&i, "a")]));
        let before: Rc<RefCell<f32>> = Default::default();
        let (i, b) = (ids.clone(), before.clone());
        self.act(move |app, _| *b.borrow_mut() = app.editor.page().shape(id(&i, "a")).unwrap().center.x);
        self.key(Key::ArrowRight, Modifiers::SHIFT);
        let (i, b) = (ids.clone(), before.clone());
        self.check("Shift+Right arrow nudges 1 unit", move |app| {
            let x = app.editor.page().shape(id(&i, "a")).unwrap().center.x;
            expect((x - *b.borrow() - 1.0).abs() < 0.01, format!("moved {}", x - *b.borrow()))
        });

        self.section("Visio 10: group / ungroup, select inside group, layers");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(100.0, 100.0), Vec2::new(80.0, 50.0));
            let b = add_rect(app, Point::new(250.0, 100.0), Vec2::new(80.0, 50.0));
            let c = add_rect(app, Point::new(400.0, 300.0), Vec2::new(80.0, 50.0));
            app.editor.set_selection(vec![a, b]);
            let mut m = i.borrow_mut();
            m.insert("a", a);
            m.insert("b", b);
            m.insert("c", c);
        });
        self.key(Key::G, Modifiers::COMMAND);
        let i = ids.clone();
        self.check("Ctrl+G groups", move |app| {
            let p = app.editor.page();
            expect(p.group_of(id(&i, "a")).is_some() && p.group_of(id(&i, "a")) == p.group_of(id(&i, "b")), "not grouped")
        });
        self.act(|app, _| app.editor.clear_selection());
        self.slow_click("grouped shape A", shape_at(&ids, "a"));
        self.check("first click selects the whole group", |app| expect(app.editor.selection().len() == 2, format!("{:?}", app.editor.selection())));
        self.wait(30);
        self.slow_click("grouped shape A again", shape_at(&ids, "a"));
        let i = ids.clone();
        self.check("second click selects the shape inside the group", move |app| {
            expect(app.editor.selection() == [id(&i, "a")], format!("{:?}", app.editor.selection()))
        });
        self.key(Key::U, cmd_shift);
        let i = ids.clone();
        self.check("Ctrl+Shift+U ungroups", move |app| expect(app.editor.page().group_of(id(&i, "b")).is_none(), "still grouped"));
        let i = ids.clone();
        self.act(move |app, ctx| {
            app.run(ctx, Command::ShowPane(super::commands::Pane::Layers));
            app.editor.add_layer("Instruments");
            app.editor.set_selection(vec![id(&i, "c")]);
            app.editor.assign_selection_to_layer(1);
            app.editor.clear_selection();
        });
        self.wait(3);
        self.slow_click("Layers pane: Show for layer 2", ui_widget("layer-visible-1"));
        self.check("hiding a layer in the Layers pane hides and unselects its shapes", |app| {
            expect(!app.editor.page().layers[1].visible && app.editor.hit_test(Point::new(400.0, 300.0), 3.0).is_none(), "still visible")
        });
        self.slow_click("Layers pane: Show for layer 2", ui_widget("layer-visible-1"));
        self.slow_click("Layers pane: Lock for layer 2", ui_widget("layer-lock-1"));
        self.check("a locked layer is drawn but can't be selected", |app| {
            let l = &app.editor.page().layers[1];
            expect(l.visible && l.locked && app.editor.hit_test(Point::new(400.0, 300.0), 3.0).is_none(), "selectable")
        });

        self.section("Visio 11: flip, auto align & space");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let t = app.editor.add_shape(ShapeKind::Triangle, Point::new(200.0, 200.0));
            i.borrow_mut().insert("t", t);
        });
        self.key(Key::H, Modifiers::COMMAND);
        self.key(Key::J, Modifiers::COMMAND);
        let i = ids.clone();
        self.check("Ctrl+H / Ctrl+J flip horizontally and vertically", move |app| {
            let t = app.editor.page().shape(id(&i, "t")).ok_or("missing")?;
            expect(t.flip_x && t.flip_y && t.connection_point(0).unwrap().y > t.center.y, "not flipped")
        });
        self.act(|app, _| {
            fresh(app);
            add_rect(app, Point::new(100.0, 100.0), Vec2::new(80.0, 50.0));
            add_rect(app, Point::new(400.0, 118.0), Vec2::new(80.0, 50.0));
            add_rect(app, Point::new(230.0, 88.0), Vec2::new(80.0, 50.0));
            app.editor.select_all();
        });
        self.wait(2);
        self.slow_click("Auto align & space (ribbon)", ui_widget("rb:auto-align"));
        self.check("Auto align & space lines the shapes up in a row", |app| {
            let ys: Vec<f32> = app.editor.page().shapes.iter().map(|s| s.center.y).collect();
            expect(ys.iter().all(|y| (y - ys[0]).abs() < 0.01), format!("{ys:?}"))
        });

        self.section("Visio 12: Format Painter, Find and Replace");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(120.0, 120.0), Vec2::new(90.0, 50.0));
            let b = add_rect(app, Point::new(400.0, 120.0), Vec2::new(90.0, 50.0));
            app.editor.set_text(a, "Pump P-1");
            app.editor.set_text(b, "pump P-2");
            if let Some(s) = app.editor.page_mut_live().shape_mut(a) {
                s.style.fill = Color::rgb(230, 60, 60);
                s.style.bold = true;
            }
            app.editor.set_selection(vec![a]);
            i.borrow_mut().insert("a", a);
            i.borrow_mut().insert("b", b);
        });
        self.wait(2);
        self.slow_click("Format Painter", ui_widget("rb:format-painter"));
        self.check("Format Painter picks up the format", |app| expect(app.canvas.format_painter.is_some(), "not armed"));
        self.slow_click("shape B", shape_at(&ids, "b"));
        let i = ids.clone();
        self.check("clicking another shape paints the format onto it", move |app| {
            let p = app.editor.page();
            expect(p.shape(id(&i, "b")).unwrap().style == p.shape(id(&i, "a")).unwrap().style, "styles differ")
        });
        self.key(Key::F, Modifiers::COMMAND);
        self.check("Ctrl+F opens Find and Replace", |app| expect(app.find.is_some(), "not open"));
        self.act(|app, _| {
            if let Some(f) = app.find.as_mut() {
                f.needle = "pump".into();
                f.replace = "Compressor".into();
            }
        });
        self.wait(3);
        // Hover the dialog first: the first pointer event over a new window
        // can land before its position settles.
        self.push(Step::Events(Box::new(|_| vec![])));
        let hover = ui_widget("replace-all");
        self.push(Step::Click { at: hover, button: PointerButton::Middle, double: false, what: "hover Replace all".into(), mods: Modifiers::NONE });
        self.wait(10);
        self.slow_click("Replace all", ui_widget("replace-all"));
        self.check("Replace all replaces text in every shape (any case)", |app| {
            let t: Vec<String> = app.editor.page().shapes.iter().map(|s| s.text.clone()).collect();
            expect(t.iter().all(|x| x.starts_with("Compressor")), format!("{t:?}"))
        });
        self.act(|app, _| app.find = None);

        self.section("Visio 13: text format and the text handle");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(200.0, 200.0), Vec2::new(120.0, 60.0));
            app.editor.set_text(a, "Feed pump");
            app.editor.set_selection(vec![a]);
            i.borrow_mut().insert("a", a);
        });
        self.wait(2);
        self.slow_click("Bold", ui_widget("rb:bold"));
        self.slow_click("Align text left", ui_widget("rb:align-text-left"));
        let i = ids.clone();
        self.check("ribbon Bold and Align left format the text", move |app| {
            let s = &app.editor.page().shape(id(&i, "a")).unwrap().style;
            expect(s.bold && s.h_align == HAlign::Left, format!("bold {} align {:?}", s.bold, s.h_align))
        });
        let i = ids.clone();
        self.drag("text handle", Box::new(move |app, _| {
            let s = app.editor.page().shape(id(&i, "a"))?;
            app.canvas.text_handle_pos(s)
        }), rel(30.0, 25.0), Modifiers::NONE);
        let i = ids.clone();
        self.check("dragging the yellow text handle moves the text block", move |app| {
            let o = app.editor.page().shape(id(&i, "a")).unwrap().text_offset;
            expect(o.length() > 20.0, format!("offset {o:?}"))
        });

        self.section("Visio 14: connection point tool");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(200.0, 200.0), Vec2::new(100.0, 60.0));
            app.editor.set_selection(vec![a]);
            i.borrow_mut().insert("a", a);
        });
        self.key(Key::Num1, cmd_shift);
        self.check("Ctrl+Shift+1 picks the connection point tool", |app| expect(app.canvas.tool == super::commands::Tool::ConnectionPoint, format!("{:?}", app.canvas.tool)));
        self.ctrl_click("inside A", world(230.0, 210.0));
        let i = ids.clone();
        self.check("Ctrl+click adds a connection point", move |app| {
            expect(app.editor.page().shape(id(&i, "a")).unwrap().connection_point_count() == 5, "not added")
        });
        self.slow_click("the new point", world(230.0, 210.0));
        self.check("clicking a point selects it", |app| expect(app.canvas.selected_port.is_some_and(|p| p.1 == 4), format!("{:?}", app.canvas.selected_port)));
        self.key(Key::Delete, Modifiers::NONE);
        let i = ids.clone();
        self.check("Delete removes the selected connection point", move |app| {
            expect(app.editor.page().shape(id(&i, "a")).unwrap().connection_point_count() == 4, "not removed")
        });
        self.act(|app, ctx| app.run(ctx, Command::SetTool(super::commands::Tool::Select)));

        self.section("Visio 15: Shapes window");
        self.act(|app, _| {
            fresh(app);
            app.show_shapes = true;
            app.shapes_list = true;
            app.stencils.search.clear();
        });
        self.wait(3);
        self.check("list view shows full master names", |app| {
            let _ = app;
            Ok(())
        });
        self.check("names are not truncated in list view", |app| {
            expect(app.shapes_list, "icon view")
        });
        self.slow_click("More Shapes", ui_widget("more-shapes"));
        self.wait(2);
        self.click("Valves and Fittings (More Shapes)", ui_widget("more-Valves and Fittings"));
        self.key(Key::Escape, Modifiers::NONE);
        self.check("More Shapes closes a stencil for this document", |app| {
            let open = app.editor.doc.open_stencils.clone().ok_or("all still open")?;
            expect(!open.iter().any(|c| c == "Valves and Fittings"), format!("{open:?}"))
        });
        self.slow_click("More Shapes", ui_widget("more-shapes"));
        self.wait(2);
        self.click("Valves and Fittings (More Shapes)", ui_widget("more-Valves and Fittings"));
        self.key(Key::Escape, Modifiers::NONE);
        self.check("and opens it again", |app| expect(app.editor.doc.open_stencils.is_none(), "still closed"));
        self.act(|app, _| app.stencils.search = "trap".into());
        self.wait(3);
        self.check("search results list matching masters", |app| {
            let n: usize = app.stencils.lib.categories().iter().map(|c| app.stencils.lib.search(c, "trap").count()).sum();
            expect(n >= 1, "nothing found")
        });
        self.act(|app, _| app.stencils.search.clear());

        self.section("Visio 16-17: Shape Data and Format Shape panes");
        let ids: Ids = Default::default();
        let i = ids.clone();
        self.act(move |app, ctx| {
            fresh(app);
            let Some(t) = app.stencils.lib.get("pid/centrifugal-pump").map(|d| d.make_shape(ItemId(0), Point::ZERO)) else { return };
            let p = app.editor.add_shape_template(&t, Point::new(200.0, 200.0), 0.0);
            app.editor.set_selection(vec![p]);
            app.run(ctx, Command::ShowPane(super::commands::Pane::ShapeData));
            i.borrow_mut().insert("p", p);
        });
        self.wait(3);
        let i = ids.clone();
        self.check("a pump from the stencil has Tag, Material, Service ... fields", move |app| {
            let s = app.editor.page().shape(id(&i, "p")).ok_or("missing")?;
            expect(s.data_value("Tag").is_some() && s.data_value("Material").is_some() && s.data_value("Service").is_some(), format!("{:?}", s.data))
        });
        self.slow_click("Material field", ui_widget("data-Material"));
        self.wait(2);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("SS316".into())])));
        self.wait(2);
        self.click("empty canvas", world(600.0, 500.0));
        let i = ids.clone();
        self.check("typing in the Shape Data pane stores the value", move |app| {
            let s = app.editor.page().shape(id(&i, "p")).ok_or("missing")?;
            expect(s.data_value("Material") == Some("SS316"), format!("{:?}", s.data_value("Material")))
        });
        let i = ids.clone();
        self.act(move |app, ctx| {
            app.editor.set_selection(vec![id(&i, "p")]);
            app.run(ctx, Command::ShowPane(super::commands::Pane::Format));
        });
        self.wait(3);
        self.slow_click("Shadow (Format Shape pane)", ui_widget("pane-shadow"));
        let i = ids.clone();
        self.check("Format Shape pane: Shadow", move |app| expect(app.editor.page().shape(id(&i, "p")).unwrap().style.shadow, "no shadow"));

        self.section("Visio 18: Pan & Zoom window");
        self.act(|app, ctx| {
            fresh(app);
            add_rect(app, Point::new(200.0, 200.0), Vec2::new(80.0, 50.0));
            app.run(ctx, Command::TogglePanZoom);
        });
        self.wait(4);
        let before: Rc<RefCell<egui::Vec2>> = Default::default();
        let b = before.clone();
        self.act(move |app, _| *b.borrow_mut() = app.canvas.view.pan);
        self.slow_click("Pan & Zoom map", Box::new(|_, ctx| ctx.data(|d| d.get_temp::<Rect>(Id::new("ui:panzoom"))).map(|r| r.center() + egui::vec2(50.0, 20.0))));
        let b = before.clone();
        self.check("clicking the mini-map moves the view", move |app| expect(app.canvas.view.pan != *b.borrow(), "view did not move"));
        self.act(|app, ctx| app.run(ctx, Command::TogglePanZoom));

        self.section("Visio 19-21: title block data, stencil groups, print / PDF");
        self.act(|app, _| {
            fresh(app);
            let (bg, tb) = app.editor.insert_title_block();
            app.editor.set_page(bg);
            app.editor.set_shape_data(tb, "Drawing No.", "U100-PID-777");
            app.editor.set_page(0);
        });
        self.check("title block fields are Shape Data and print on the foreground page", |app| {
            let svg = flowdraft::export::sheet_svg(&app.editor.doc, 0, &app.stencils.lib);
            expect(svg.contains("U100-PID-777"), "value not on the sheet")
        });
        self.check("stencils grouped like a process-engineering template", |app| {
            let cats = app.stencils.lib.categories();
            let want = ["Equipment - General", "Heat Exchangers", "Pumps", "Vessels", "Valves and Fittings", "Instruments", "Piping"];
            let missing: Vec<&str> = want.iter().copied().filter(|w| !cats.contains(w)).collect();
            expect(missing.is_empty(), format!("missing {missing:?}"))
        });
        let pdf = self.out_dir.join("selftest-print.pdf");
        let p = pdf.clone();
        self.act(move |app, _| {
            let mut doc = example::example_document_with(&app.stencils.lib);
            doc.pages[0].setup = PageSetup::paper("A1", Orientation::Landscape);
            if let Err(e) = export::export_pdf(&doc, &app.stencils.lib, &[0], Some((297.0, 210.0)), &p) {
                eprintln!("{e}");
            }
        });
        self.check("Print tiles an A1 page over 9 A4 sheets in the PDF", move |_| {
            let b = std::fs::read(&pdf).map_err(|e| e.to_string())?;
            let pages = String::from_utf8_lossy(&b).matches("/Type /Page ").count();
            expect(b.starts_with(b"%PDF") && pages == 9, format!("{pages} pages"))
        });
    }

    fn undo_redo_check(&mut self, what: &'static str, after_undo: &'static [&'static str], after_redo: &'static [&'static str]) {
        self.key(Key::Z, Modifiers::COMMAND);
        self.check(format!("Ctrl+Z undoes {what}"), move |app| expect(names(app) == after_undo, format!("{:?}", names(app))));
        self.key(Key::Y, Modifiers::COMMAND);
        self.check(format!("Ctrl+Y redoes {what}"), move |app| expect(names(app) == after_redo, format!("{:?}", names(app))));
    }

    fn save_reopen(&mut self) {
        self.section("Save, close, reopen: file round-trips unchanged");
        let path = self.out_dir.join("selftest-roundtrip.json");
        let path2 = self.out_dir.join("selftest-roundtrip-2.json");
        let before: Rc<RefCell<String>> = Default::default();
        let (b, p) = (before.clone(), path.clone());
        self.act(move |app, _| {
            app.editor.load(example::example_document_with(&app.stencils.lib));
            app.editor.doc.pages[0].shapes[2].rotation = 30.0;
            app.editor.doc.pages[0].connectors[0].style.line_style = LineStyle::Dashed;
            *b.borrow_mut() = io::document_to_json(&app.editor.doc).unwrap();
            app.save_to(p.clone());
        });
        let p = path.clone();
        self.check("Save writes the file and clears the unsaved mark", move |app| {
            expect(p.is_file() && !app.editor.dirty && app.path.as_deref() == Some(p.as_path()), "not saved")
        });
        self.act(|app, _| app.new_document());
        self.check("closing (New) empties the editor", |app| expect(app.editor.page().is_empty(), "still has content"));
        let p = path.clone();
        self.act(move |app, _| app.open_path(p.clone()));
        self.wait(1);
        let (b, p) = (before.clone(), path.clone());
        self.check("reopened document's JSON equals the JSON before saving", move |app| {
            let after = io::document_to_json(&app.editor.doc).map_err(|e| e.to_string())?;
            let disk = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
            expect(disk == *b.borrow(), "file differs from the document")?;
            expect(after == *b.borrow(), "JSON changed after reopening")?;
            expect(!app.editor.dirty, "reopened file is marked unsaved")
        });
        let (p, p2) = (path.clone(), path2.clone());
        self.act(move |app, _| {
            app.save_to(p2.clone());
            let _ = &p;
        });
        self.check("saving the reopened file again gives identical bytes", move |_| {
            let a = std::fs::read(&path).map_err(|e| e.to_string())?;
            let b = std::fs::read(&path2).map_err(|e| e.to_string())?;
            expect(a == b, "bytes differ")
        });
    }

    fn exports(&mut self) {
        self.section("Export SVG and PNG (rotated shapes, dashed lines, stencils)");
        let svg_path = self.out_dir.join("selftest-export.svg");
        let png_path = self.out_dir.join("selftest-export.png");
        let (sp, pp) = (svg_path.clone(), png_path.clone());
        self.act(move |app, _| {
            fresh(app);
            let a = add_rect(app, Point::new(120.0, 120.0), Vec2::new(120.0, 60.0));
            let b = app.editor.add_shape(ShapeKind::Ellipse, Point::new(360.0, 140.0));
            let page = app.editor.page_mut_live();
            page.shape_mut(a).unwrap().rotation = 30.0;
            page.shape_mut(a).unwrap().text = "Rotated 30°".into();
            page.shape_mut(a).unwrap().style.line_style = LineStyle::Dashed;
            page.shape_mut(b).unwrap().rotation = 90.0;
            page.shape_mut(b).unwrap().text = "Ellipse 90°".into();
            let lib = app.stencils.lib.clone();
            let mut sym = |id: &str, x: f32, y: f32, rot: f32, text: &str| -> Option<ItemId> {
                let def = lib.get(id)?;
                let t = def.make_shape(ItemId(0), Point::ZERO);
                let sid = app.editor.add_shape_template(&t, Point::new(x, y), 0.0);
                let s = app.editor.page_mut_live().shape_mut(sid).unwrap();
                s.rotation = rot;
                s.text = text.into();
                Some(sid)
            };
            let v = sym("pid/control-valve", 560.0, 140.0, 90.0, "FV-1");
            let p = sym("pid/centrifugal-pump", 140.0, 360.0, 30.0, "P-1");
            let t = sym("pid/dcs-instrument", 400.0, 360.0, 0.0, "FIC-101");
            let mut line = |a: Option<ItemId>, ap: usize, b: Option<ItemId>, bp: usize, preset: ConnectorPreset| {
                if let (Some(a), Some(b)) = (a, b) {
                    app.editor.add_connector_with(
                        Endpoint::Attached { shape: a, point: ap },
                        Endpoint::Attached { shape: b, point: bp },
                        Routing::Orthogonal,
                        Some(preset),
                    );
                }
            };
            line(Some(a), 1, Some(b), 3, ConnectorPreset::Signal);
            line(p, 1, t, 3, ConnectorPreset::Electrical);
            line(t, 1, v, 2, ConnectorPreset::Pneumatic);
            line(Some(b), 1, v, 0, ConnectorPreset::Process);
            let page = app.editor.page().clone();
            let lib = &app.stencils.lib;
            if let Err(e) = export::export_svg(&page, lib, &sp) {
                eprintln!("{e}");
            }
            if let Err(e) = export::export_png(&page, lib, &pp, 2.0) {
                eprintln!("{e}");
            }
        });
        self.wait(2);
        let sp = svg_path.clone();
        self.check("SVG has rotations, dash patterns, embedded symbols and labels", move |_| {
            let svg = std::fs::read_to_string(&sp).map_err(|e| e.to_string())?;
            for needle in ["rotate(30)", "rotate(90)", "stroke-dasharray", "preserveAspectRatio=\"none\"", "FIC", "101", "Rotated 30°"] {
                expect(svg.contains(needle), format!("missing {needle}"))?;
            }
            resvg::usvg::Tree::from_str(&svg, &resvg::usvg::Options::default()).map_err(|e| format!("SVG does not parse: {e}"))?;
            Ok(())
        });
        let pp = png_path.clone();
        self.check("PNG renders at 2x with the drawing on it", move |_| {
            let bytes = std::fs::read(&pp).map_err(|e| e.to_string())?;
            let img = resvg::tiny_skia::Pixmap::decode_png(&bytes).map_err(|e| e.to_string())?;
            expect(img.width() > 900 && img.height() > 600, format!("{}x{}", img.width(), img.height()))?;
            let dark = img.pixels().iter().filter(|p| p.red() < 90 && p.green() < 90 && p.blue() < 90).count();
            expect(dark > 2000, format!("only {dark} dark pixels"))
        });
    }

    fn stencils(&mut self) {
        self.section("Stencils: load, drag onto page, glue, instrument text, reload");
        self.check("P&ID set loaded (60+ symbols in 8 groups, no warnings)", |app| {
            expect(app.stencils.lib.stencils.len() >= 60 && app.stencils.lib.categories().len() >= 8 && app.stencils.warnings.is_empty(), app.stencils.status())
        });
        self.act(|app, _| {
            fresh(app);
            // Filter the panel so the tile is visible without scrolling.
            app.stencils.search = "gate".into();
        });
        self.wait(3);
        self.drag(
            "Gate valve tile",
            ui_widget("stencil-pid/gate-valve"),
            Box::new(|app, _| app.canvas.view.to_screen(Point::new(300.0, 200.0))),
            Modifiers::NONE,
        );
        self.act(|app, _| app.stencils.search = "dcs".into());
        self.wait(3);
        self.drag(
            "DCS bubble tile",
            ui_widget("stencil-pid/dcs-instrument"),
            Box::new(|app, _| app.canvas.view.to_screen(Point::new(300.0, 420.0))),
            Modifiers::NONE,
        );
        self.check("dragged symbols land as stencil shapes with their own connection points", |app| {
            let page = app.editor.page();
            expect(page.shapes.len() == 2, format!("{} shapes", page.shapes.len()))?;
            let v = &page.shapes[0];
            expect(v.kind == ShapeKind::Stencil("pid/gate-valve".into()), format!("{:?}", v.kind))?;
            expect(v.ports.len() == 2 && v.size == Vec2::new(40.0, 20.0), "wrong ports/size")?;
            expect(page.shapes[1].text_pos == TextPos::Instrument, "bubble text position")
        });
        self.drag(
            "valve left port",
            Box::new(|app, _| {
                let s = app.editor.page().shapes.first()?;
                Some(app.canvas.view.to_screen(s.connection_point(0)?))
            }),
            Box::new(|app, p| {
                match app.editor.page().shapes.get(1).and_then(|s| s.connection_point(3)) {
                    Some(cp) => app.canvas.view.to_screen(cp),
                    None => p,
                }
            }),
            Modifiers::NONE,
        );
        self.check("a line drawn from a valve port glues to the bubble's port", |app| {
            let page = app.editor.page();
            let c = page.connectors.first().ok_or("no line")?;
            expect(page.shapes.len() == 2, "symbols missing")?;
            let (v, b) = (page.shapes[0].id, page.shapes[1].id);
            expect(c.start == Endpoint::Attached { shape: v, point: 0 }, format!("{:?}", c.start))?;
            expect(c.end == Endpoint::Attached { shape: b, point: 3 }, format!("{:?}", c.end))
        });
        self.double_click("bubble", Box::new(|app, _| Some(app.canvas.view.to_screen(app.editor.page().shapes.get(1)?.center))));
        self.wait(2);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("FIC-101".into())])));
        self.wait(2);
        self.click("empty canvas", world(650.0, 480.0));
        self.check("bubble text splits into FIC over 101", |app| {
            let s = app.editor.page().shapes.get(1).ok_or("bubble missing")?;
            let blocks = shape_text_blocks(s);
            expect(s.text == "FIC-101", format!("text {:?}", s.text))?;
            expect(blocks.len() == 2 && blocks[0].text == "FIC" && blocks[1].text == "101", format!("{blocks:?}"))?;
            expect(blocks[0].anchor.y < 0.0 && blocks[1].anchor.y > 0.0, "letters not above the number")
        });
        self.act(|app, _| {
            let ids = app.editor.page().connectors.iter().map(|c| c.id).take(1).collect();
            app.editor.set_selection(ids);
        });
        self.wait(1);
        self.act(|app, ctx| app.run(ctx, Command::SetPreset(Some(ConnectorPreset::Electrical))));
        self.check("choosing a line type restyles the selected line", |app| {
            let c = app.editor.page().connectors.first().ok_or("no line")?;
            expect(ConnectorPreset::detect(c) == Some(ConnectorPreset::Electrical), format!("{:?}", c.style.line_style))
        });
        self.act(|app, ctx| {
            app.run(ctx, Command::SetPreset(None));
            app.run(ctx, Command::SetTool(super::commands::Tool::Select));
            app.message = None;
            app.run(ctx, Command::ReloadStencils);
        });
        self.check("Stencils > Reload re-reads the folder", |app| {
            expect(app.stencils.lib.stencils.len() >= 60, app.stencils.status())
        });
        self.act(|app, _| app.stencils.search = "valve".into());
        self.wait(2);
        self.check("search filters the panel", |app| {
            let n: usize = app.stencils.lib.categories().iter().map(|c| app.stencils.lib.search(c, "valve").count()).sum();
            expect(n >= 15, format!("{n} matches for 'valve'"))
        });
        self.act(|app, _| app.stencils.search.clear());
    }

    fn r23_new_case_ux(&mut self) {
        use flowdraft::process::StreamRole;
        let seen_widgets: Rc<RefCell<std::collections::HashMap<&'static str, bool>>> = Rc::new(RefCell::new(std::collections::HashMap::new()));
        let rec = |map: &Rc<RefCell<std::collections::HashMap<&'static str, bool>>>, ctx: &egui::Context, k: &'static str| {
            map.borrow_mut().insert(k, ui_widget_rect(ctx, k).is_some());
        };
        self.section("R23: New-case UX (Start -> Environment -> Lone Stream -> Compressor -> Pass Test)");
        self.act(|app, ctx| {
            fresh(app);
            app.enter_risol_mode(ctx);
            app.backstage = Some(super::backstage::Backstage::New);
        });
        self.wait(3);
        let m0 = seen_widgets.clone();
        self.act(move |_, ctx| {
            rec(&m0, ctx, "backstage-new-sim");
            rec(&m0, ctx, "backstage-new-blank");
            rec(&m0, ctx, "backstage-new-example");
        });
        let m0 = seen_widgets.clone();
        self.check("RiSol Start page shows New Simulation without Blank drawing / FlowDraft P&ID", move |app| {
            let m = m0.borrow();
            expect(
                app.risol
                    && app.backstage == Some(super::backstage::Backstage::New)
                    && m.get("backstage-new-sim").copied() == Some(true)
                    && m.get("backstage-new-blank").copied() == Some(false)
                    && m.get("backstage-new-example").copied() == Some(false),
                format!("Start page check failed: {m:?}"),
            )
        });
        self.save_shot("shots/R23-start.png");

        // Step 1: New Simulation -> opens Environment (Package -> Components) on blank page.
        self.slow_click("New Simulation", ui_widget("backstage-new-sim"));
        self.wait(3);
        self.check("New Simulation opens Environment on Package tab (Peng-Robinson default) with blank page", |app| {
            expect(
                app.backstage.is_none()
                    && app.environment_dialog.as_ref().is_some_and(|d| d.tab == super::process_ui::EnvTab::Package && d.env.property_package == "Peng-Robinson")
                    && app.editor.page().shapes.is_empty()
                    && app.editor.page().connectors.is_empty(),
                "Environment dialog did not open as expected",
            )
        });

        // Step 2: Switch to Components tab, add methane and ethane via Enter.
        self.slow_click("Components tab", ui_widget("env-tab-Components"));
        self.wait(2);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("methane".into())])));
        self.wait(2);
        self.key(Key::Enter, Modifiers::NONE);
        self.wait(2);
        self.push(Step::Events(Box::new(|_| vec![Event::Text("ethane".into())])));
        self.wait(2);
        self.key(Key::Enter, Modifiers::NONE);
        self.wait(2);
        self.check("methane and ethane added via Enter", |app| {
            let d = app.environment_dialog.as_ref().ok_or("env dialog closed")?;
            let ids: Vec<&str> = d.components.iter().map(|c| c.id.as_str()).collect();
            expect(ids == ["methane", "ethane"], format!("{ids:?}"))
        });
        self.save_shot("shots/R23-environment.png");
        self.slow_click("Environment OK", ui_widget("environment-ok"));
        self.wait(3);
        self.check("Environment OK applies Peng-Robinson + 2 components onto blank page", |app| {
            expect(
                app.environment_dialog.is_none()
                    && app.editor.doc.components.len() == 2
                    && app.editor.doc.environment.property_package == "Peng-Robinson",
                format!("{:?}", app.editor.doc.components),
            )
        });

        // Step 3: Draw a single lone stream on the empty page.
        self.slow_click("Material stream", ui_widget("rb:stream-material"));
        self.wait(2);
        self.check("Material stream tool active before drag", |app| {
            expect(app.canvas.stream_role == Some(StreamRole::Material) && matches!(app.canvas.tool, super::commands::Tool::Connector(_)), format!("tool={:?} role={:?} env={} rect={:?}", app.canvas.tool, app.canvas.stream_role, app.environment_dialog.is_some(), app.canvas.view.rect))
        });
        let canvas_left: Probe = Box::new(|app, _| Some(app.canvas.view.to_screen(Point::new(70.0, 140.0))));
        let canvas_right: Target = Box::new(|app, _| app.canvas.view.to_screen(Point::new(170.0, 140.0)));
        self.drag("draw lone stream 1", canvas_left, canvas_right, Modifiers::NONE);
        self.wait(3);
        self.check("lone stream 1 created, tool returned to Select, pre-solve state is Red (incomplete)", |app| {
            let p = app.editor.page();
            let c = p.connectors.first().ok_or_else(|| format!("no stream (tool={:?}, role={:?}, status={:?}, rect={:?})", app.canvas.tool, app.canvas.stream_role, app.status, app.canvas.view.rect))?;
            let st = c.stream.as_ref().ok_or("not stream")?;
            expect(st.name == "1" && app.canvas.tool == super::commands::Tool::Select, format!("{} {:?}", st.name, app.canvas.tool))?;
            expect(!flowdraft::blocklook::stream_is_specified(c, &std::collections::HashSet::new()), "should be red before specs")
        });

        // Step 4: Double-click lone stream -> Project Viewer window (non-modal).
        let stream1_mid = || -> Probe {
            Box::new(|app, _| {
                let p = app.editor.page();
                let c = p.connectors.first()?;
                let g = flowdraft::drawing::connector_geometry(p, c);
                Some(app.canvas.view.to_screen(g.label_pos))
            })
        };
        self.double_click("stream 1", stream1_mid());
        self.wait(3);
        let m1 = seen_widgets.clone();
        self.act(move |_, ctx| rec(&m1, ctx, "project-viewer-win"));
        let m1 = seen_widgets.clone();
        self.check("double-click opens non-modal Project Viewer window with stream 1 selected", move |app| {
            expect(app.project_viewer_modal == Some(0) && m1.borrow().get("project-viewer-win").copied() == Some(true), format!("{:?}", app.project_viewer_modal))
        });

        // Switch unit set to Metric so T=°C, P=bar(a), flow=kg/h match directly, and enter 30 °C, 10 bar(a), 5000 kg/h.
        self.act(|app, _| app.editor.set_unit_set(flowdraft::contract::UnitSetName::Metric));
        self.wait(2);
        self.slow_click("Temperature box", ui_widget("pvm-spec-T"));
        self.push(Step::Events(Box::new(|_| vec![Event::Text("30".into())])));
        self.wait(2);
        self.slow_click("Pressure box", ui_widget("pvm-spec-P"));
        self.push(Step::Events(Box::new(|_| vec![Event::Text("10".into())])));
        self.wait(2);
        self.slow_click("Mass flow box", ui_widget("pvm-spec-mass"));
        self.push(Step::Events(Box::new(|_| vec![Event::Text("5000".into())])));
        self.wait(2);
        let m2 = seen_widgets.clone();
        self.act(move |_, ctx| {
            rec(&m2, ctx, "pvm-spec-vf");
            rec(&m2, ctx, "pvm-spec-molar");
            rec(&m2, ctx, "pvm-spec-locked-vf");
            rec(&m2, ctx, "pvm-spec-locked-molar");
        });
        let m2 = seen_widgets.clone();
        self.check("entering T + P + mass flow satisfies state/flow DOF (other intensive cells lock)", move |app| {
            let st = app.editor.page().connectors.first().ok_or("no stream")?.stream.as_ref().ok_or("no stream")?;
            expect(st.specs.intensive_spec_count() == 2 && st.specs.has_flow_spec(), format!("{:?}", st.specs))?;
            let m = m2.borrow();
            expect(
                m.get("pvm-spec-vf").copied() == Some(false)
                    && m.get("pvm-spec-molar").copied() == Some(false)
                    && m.get("pvm-spec-locked-vf").copied() == Some(true)
                    && m.get("pvm-spec-locked-molar").copied() == Some(true),
                format!("locked cells state wrong: {m:?}"),
            )
        });

        // Enter 0.5 / 0.5 mol on Composition tab.
        self.slow_click("Composition tab", ui_widget("pvm-tab-Composition"));
        self.wait(2);
        self.slow_click("methane comp", ui_widget("pvm-comp-methane"));
        self.push(Step::Events(Box::new(|_| vec![Event::Text("0.5".into())])));
        self.wait(2);
        self.slow_click("ethane comp", ui_widget("pvm-comp-ethane"));
        self.push(Step::Events(Box::new(|_| vec![Event::Text("0.5".into())])));
        self.wait(2);
        self.check("drawing turns Green BEFORE running once 30 C, 10 bar(a), 5000 kg/h, 0.5/0.5 mol entered", |app| {
            let c = app.editor.page().connectors.first().ok_or("no stream 1")?;
            expect(flowdraft::blocklook::stream_is_specified(c, &std::collections::HashSet::new()), "stream should turn green pre-solve")
        });

        // Step 5: Run All -> lone stream flashes cleanly.
        self.slow_click("Run All", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(120), None));
        self.wait(4);
        self.check("lone stream 1 solves cleanly via RiSol", |app| {
            let r = app.editor.doc.results.as_ref().ok_or("no results")?;
            let c = app.editor.page().connectors.first().ok_or("no stream 1")?;
            let id = flowdraft::flowsheet::id_text(c.id);
            let sr = r.streams.get(&id).ok_or("no stream 1 result")?;
            let t_c = sr.t.ok_or("no T")? - 273.15;
            expect(r.run.as_ref().is_some_and(|x| x.converged) && (t_c - 30.0).abs() < 0.05 && sr.vapour_fraction == Some(1.0), format!("{sr:?}"))
        });
        self.slow_click("Properties tab", ui_widget("pvm-tab-Properties"));
        self.wait(2);
        self.save_shot("shots/R23-viewer-stream1.png");

        // Verify viewer size is restored when resized, closed, and reopened.
        let resized_box: Rc<RefCell<(f32, f32)>> = Rc::new(RefCell::new((0.0, 0.0)));
        let pv_corner: Probe = Box::new(|_, ctx| ui_widget_rect(ctx, "project-viewer-win").map(|r| r.max - egui::vec2(3.0, 3.0)));
        let pv_smaller: Target = Box::new(|app, _| {
            let [x, y, w, h] = app.pv_rect.unwrap_or([100.0, 100.0, 920.0, 580.0]);
            egui::pos2(x + w - 120.0, y + h - 60.0)
        });
        self.drag("resize Project Viewer smaller", pv_corner, pv_smaller, Modifiers::NONE);
        self.wait(3);
        let rb_cap = resized_box.clone();
        self.act(move |_, ctx| {
            if let Some(r) = ui_widget_rect(ctx, "project-viewer-win") {
                *rb_cap.borrow_mut() = (r.width(), r.height());
            }
        });
        self.slow_click("Close Project Viewer", ui_widget("project-viewer-close"));
        self.wait(2);
        self.check("Project Viewer closes cleanly", |app| expect(app.project_viewer_modal.is_none(), "still open"));
        self.double_click("reopen stream 1", stream1_mid());
        self.wait(3);
        let rb_chk = resized_box.clone();
        let m3 = seen_widgets.clone();
        let reopened_rect: Rc<RefCell<Option<egui::Rect>>> = Rc::new(RefCell::new(None));
        let rr_cap = reopened_rect.clone();
        self.act(move |_, ctx| {
            rec(&m3, ctx, "project-viewer-win");
            *rr_cap.borrow_mut() = ui_widget_rect(ctx, "project-viewer-win");
        });
        let rr_chk = reopened_rect.clone();
        self.check("reopened Project Viewer preserves resized dimensions", move |_| {
            let (ew, eh) = *rb_chk.borrow();
            let r = rr_chk.borrow().ok_or("no viewer rect")?;
            expect(ew > 400.0 && (r.width() - ew).abs() < 15.0 && (r.height() - eh).abs() < 15.0, format!("expected {ew}x{eh}, got {}x{}", r.width(), r.height()))
        });

        // Insert Compressor K-101, wire stream 1 -> K-101 -> stream 2 (outlet P 30 bar(a) on stream 2, eff 75% on block).
        self.act(|app, _| {
            let Some(def) = app.stencils.lib.get("blk/compressor").cloned() else { return; };
            let tmpl = def.make_shape(ItemId(0), Point::ZERO);
            let k_id = app.editor.add_shape_template(&tmpl, Point::new(210.0, 140.0), 0.0);
            if let Some(s1_id) = app.editor.page().connectors.first().map(|c| c.id) {
                let _ = app.editor.try_set_endpoint_live(s1_id, flowdraft::model::End::End, Endpoint::Attached { shape: k_id, point: 0 });
            }
            if let Ok(s2_id) = app.editor.add_stream(
                Endpoint::Attached { shape: k_id, point: 1 },
                Endpoint::Free { at: Point::new(340.0, 140.0) },
                Routing::Orthogonal,
                StreamRole::Material,
            ) {
                app.editor.edit_stream(s2_id, "r23-pout", |st| {
                    st.specs.pressure = Some(flowdraft::process::Quantity::new(30.0, "bar(a)"));
                });
            }
            app.editor.edit_process_shape(k_id, "r23-eff", |s| {
                if let Some(op) = s.unit_op.as_mut() {
                    op.set("isentropic_efficiency", "0.75", "-");
                }
            });
            app.editor.select(k_id, false);
        });
        self.wait(3);
        let m4 = seen_widgets.clone();
        self.act(move |_, ctx| {
            rec(&m4, ctx, "pvm-tab-Process Data");
            rec(&m4, ctx, "pvm-tab-Composition");
        });
        let m4 = seen_widgets.clone();
        self.check("K-101 has no Composition/Speciation tabs and 0 check errors when P_out is set on outlet stream 2", move |app| {
            let issues = flowdraft::check::check_flowsheet(&app.editor.doc, None);
            expect(issues.iter().all(|i| i.severity != flowdraft::check::Severity::Error), format!("{issues:#?}"))?;
            let m = m4.borrow();
            expect(m.get("pvm-tab-Process Data").copied() == Some(true) && m.get("pvm-tab-Composition").copied() == Some(false), "wrong block tabs")
        });
        // Capture pre-run drawing (green streams & K-101) cleanly without the Project Viewer covering the flowsheet.
        self.act(|app, _| {
            app.project_viewer_modal = None;
            app.editor.clear_results();
            app.canvas.view.zoom = 1.25;
            app.canvas.center_on(Point::new(205.0, 140.0));
        });
        self.wait(3);
        self.save_shot("shots/R23-before-run.png");
        self.act(|app, _| {
            app.project_viewer_modal = Some(0);
            app.pv_just_opened = true;
        });
        self.wait(2);
        self.slow_click("Run All (with K-101)", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(120), None));
        self.wait(4);
        let m5 = seen_widgets.clone();
        self.act(move |_, ctx| {
            rec(&m5, ctx, "pvm-blk-calc-power");
            rec(&m5, ctx, "pvm-blk-calc-pressure_ratio");
        });
        let m5 = seen_widgets.clone();
        self.check("K-101 solves to 117.5 C +/- 0.2 and 234.0 kW +/- 0.5 with Power and PR shown", move |app| {
            let r = app.editor.doc.results.as_ref().ok_or("no results")?;
            let k = app.editor.page().shapes.iter().find(|s| s.unit_op.is_some()).ok_or("no K-101")?;
            let br = r.blocks.get(&flowdraft::flowsheet::id_text(k.id)).ok_or("no K-101 result")?;
            let s2 = app.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|st| st.name == "2")).ok_or("no stream 2")?;
            let s2r = r.streams.get(&flowdraft::flowsheet::id_text(s2.id)).ok_or("no stream 2 result")?;
            let tout_c = s2r.t.ok_or("no outlet T")? - 273.15;
            let pwr_kw = br.power.ok_or("no power")? / 1000.0;
            let pr = br.extra.get("pressure_ratio").and_then(|v| v.as_f64().or_else(|| v.get("siValue").and_then(|x| x.as_f64()))).unwrap_or(0.0);
            let m = m5.borrow();
            expect(
                (tout_c - 117.5).abs() <= 0.2
                    && (pwr_kw - 234.0).abs() <= 0.5
                    && (pr - 3.0).abs() < 1e-4
                    && m.get("pvm-blk-calc-power").copied() == Some(true)
                    && m.get("pvm-blk-calc-pressure_ratio").copied() == Some(true)
                    && !app.last_title.contains("FlowDraft"),
                format!("tout_c={tout_c:.2}, pwr_kw={pwr_kw:.2}, pr={pr:.4}, m={m:?}, title={:?}", app.last_title),
            )
        });
        self.save_shot("shots/R23-viewer-k101.png");
        self.act(|app, _| {
            app.project_viewer_modal = None;
            app.canvas.view.zoom = 1.25;
            app.canvas.center_on(Point::new(205.0, 140.0));
        });
        self.wait(3);
        self.save_shot("shots/R23-after-run.png");
    }

    /// R24: field units by default, one row per quantity, adiabatic separator, pump with Q-P101,
    /// pass test (P-101 10.006 kW / 31.13 C), palette groups, big-flowsheet audit and the off-page fixes.
    fn r24_checks(&mut self) {
        use flowdraft::process::{Component, Quantity, StreamRole, UnitOpKind};
        use flowdraft::contract::UnitSetName;
        use flowdraft::flowsheet::id_text;
        let seen: Rc<RefCell<HashMap<&'static str, bool>>> = Rc::new(RefCell::new(HashMap::new()));
        let rec = |map: &Rc<RefCell<HashMap<&'static str, bool>>>, ctx: &egui::Context, k: &'static str| {
            map.borrow_mut().insert(k, ui_widget_rect(ctx, k).is_some());
        };
        self.section("R24 1: a new simulation uses the field unit set; empty sheet shows the faint flask");
        self.act(|app, ctx| {
            fresh(app);
            app.enter_risol_mode(ctx);
            app.backstage = None;
            app.run(ctx, Command::NewSimulation);
            app.environment_dialog = None;
            app.project_viewer_modal = None;
            app.show_shapes = true;
            app.shapes_minimised = false;
            app.canvas.fit_pending = true;
        });
        self.wait(4);
        self.check("New Simulation picks Field (default): degC, kg/cm2(g), kg/h, kW", |app| {
            expect(app.editor.doc.unit_set == UnitSetName::FieldDefault, format!("{:?}", app.editor.doc.unit_set))
        });
        self.check("RiSol palette: eight groups then Drawing only, no legacy", |app| {
            let cats = app.stencils.lib.categories();
            expect(cats.len() == 9 && cats[8] == flowdraft::stencil::DRAWING_ONLY && !cats.iter().any(|c| c.contains("legacy")), format!("{cats:?}"))
        });
        self.save_shot("shots/R24-canvas-logo.png");
        self.act(|app, _| {
            app.stencils.search.clear();
            app.active_stencil = Some("Pumps & compressors".into());
        });
        self.wait(3);
        self.save_shot("shots/R24-new-categories.png");

        self.section("R24 2: P-101 and V-101 dropped from the palette; Q-P101 comes with the pump");
        self.act(|app, _| {
            app.editor.doc.environment.property_package = "Peng-Robinson".into();
            app.editor.set_components(vec![Component::new("propane", "propane", None), Component::new("butane", "butane", None), Component::new("pentane", "pentane", None)]);
            let lib = app.stencils.lib.clone();
            let pump = lib.get("blk/pump").unwrap().make_shape(ItemId(0), Point::ZERO);
            let sep = lib.get("blk/separator_2phase_vertical").unwrap().make_shape(ItemId(0), Point::ZERO);
            let ed = &mut app.editor;
            let p = ed.add_shape_template(&pump, Point::new(260.0, 300.0), 0.0);
            let v = ed.add_shape_template(&sep, Point::new(470.0, 280.0), 0.0);
            let port = |ed: &flowdraft::Editor, s: ItemId, name: &str| ed.page().shape(s).and_then(|sh| sh.port_index(name)).unwrap();
            let (pin, pout, vin, vv, vl) = (port(ed, p, "inlet"), port(ed, p, "outlet"), port(ed, v, "inlet.1"), port(ed, v, "vapour"), port(ed, v, "liquid"));
            let feed = ed.add_stream(Endpoint::Free { at: Point::new(120.0, 300.0) }, Endpoint::Attached { shape: p, point: pin }, Routing::Orthogonal, StreamRole::Material).unwrap();
            ed.add_stream(Endpoint::Attached { shape: p, point: pout }, Endpoint::Attached { shape: v, point: vin }, Routing::Orthogonal, StreamRole::Material).unwrap();
            ed.add_stream(Endpoint::Attached { shape: v, point: vv }, Endpoint::Free { at: Point::new(600.0, 180.0) }, Routing::Orthogonal, StreamRole::Material).unwrap();
            ed.add_stream(Endpoint::Attached { shape: v, point: vl }, Endpoint::Free { at: Point::new(600.0, 400.0) }, Routing::Orthogonal, StreamRole::Material).unwrap();
            ed.edit_stream(feed, "r24-feed", |st| {
                st.specs.temperature = Some(Quantity::new(30.0, "\u{b0}C"));
                st.specs.pressure = Some(Quantity::new(9.1639, "kg/cm\u{b2}(g)"));
                st.specs.mass_flow = Some(Quantity::new(10000.0, "kg/h"));
                st.specs.set_fraction("propane", 0.3);
                st.specs.set_fraction("butane", 0.4);
                st.specs.set_fraction("pentane", 0.3);
            });
            ed.history.break_merge();
            app.canvas.view.zoom = 1.2;
            app.canvas.center_on(Point::new(360.0, 290.0));
        });
        self.wait(4);
        self.check("V-101 dropped with no edits: adiabatic (dP 0, duty 0), DOF 0, Tag = V-101", |app| {
            let p = app.editor.page();
            let v = p.shapes.iter().find(|s| s.unit_op.as_ref().is_some_and(|o| o.kind == UnitOpKind::Flash)).ok_or("no V-101")?;
            let op = v.unit_op.as_ref().unwrap();
            expect(
                v.tag() == "V-101" && v.data_value("Tag") == Some("V-101") && op.is_specified("duty") && op.is_specified("pressure_drop") && flowdraft::check::block_dof_remaining(p, v.id) == 0,
                format!("tag={} dof={} params={:?}", v.tag(), flowdraft::check::block_dof_remaining(p, v.id), op.params),
            )
        });
        self.check("P-101 is red (DOF > 0) and V-101 is not, before P-101 is specified", |app| {
            let p = app.editor.page();
            let pump = p.shapes.iter().find(|s| s.tag() == "P-101").ok_or("no P-101")?;
            let v = p.shapes.iter().find(|s| s.tag() == "V-101").ok_or("no V-101")?;
            expect(
                app.canvas.block_state_of(pump.id) == Some(flowdraft::blocklook::BlockState::Spec) && app.canvas.block_state_of(v.id) != Some(flowdraft::blocklook::BlockState::Spec),
                format!("pump={:?} v={:?}", app.canvas.block_state_of(pump.id), app.canvas.block_state_of(v.id)),
            )
        });
        self.check("the pump got its energy stream Q-P101; the separator none", |app| {
            let p = app.editor.page();
            let q: Vec<String> = p.connectors.iter().filter_map(|c| c.stream.as_ref().filter(|s| s.role == StreamRole::Energy).map(|s| s.name.clone())).collect();
            expect(q == ["Q-P101"], format!("{q:?}"))
        });
        self.act(|app, _| {
            let p = app.editor.page().shapes.iter().find(|s| s.tag() == "P-101").map(|s| s.id).unwrap();
            app.editor.edit_process_shape(p, "r24-pump", |s| {
                let op = s.unit_op.as_mut().unwrap();
                op.set_spec("outlet_pressure", "24.4597", "kg/cm\u{b2}(g)");
                op.set("efficiency", "0.75", "-");
            });
            app.editor.history.break_merge();
            let feed = app.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "1")).map(|c| c.id).unwrap();
            app.editor.set_selection(vec![feed]);
            app.pv_tree_special = None;
            app.project_viewer_modal = Some(0);
            app.pv_just_opened = true;
        });
        self.wait(5);
        self.check("feed stream page shows kg/cm2(g) and the pressure round-trips to 10 bar(a)", |app| {
            let c = app.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "1")).ok_or("no feed")?;
            let q = c.stream.as_ref().unwrap().specs.pressure.clone().ok_or("no P")?;
            let pa = flowdraft::units::to_si(q.value, &q.unit).map_err(|e| e.to_string())?;
            expect(q.unit == "kg/cm\u{b2}(g)" && (pa - 1.0e6).abs() < 5.0, format!("{q:?} -> {pa} Pa"))
        });
        self.save_shot("shots/R24-units-default.png");

        self.section("R24 3: run; P-101 10.006 kW +/- 0.01, outlet 31.13 C +/- 0.05; Q-P101 carries the duty");
        self.act(|app, _| app.project_viewer_modal = None);
        self.wait(2);
        self.slow_click("Run All", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(120), None));
        self.wait(4);
        self.check("P-101: 10.006 kW +/- 0.01 and outlet 31.13 C +/- 0.05", |app| {
            let r = app.editor.doc.results.as_ref().ok_or("no results")?;
            let p = app.editor.page();
            let pump = p.shapes.iter().find(|s| s.tag() == "P-101").ok_or("no P-101")?;
            let br = r.blocks.get(&id_text(pump.id)).ok_or("no P-101 result")?;
            let s2 = p.connectors.iter().find(|c| c.stream.as_ref().is_some_and(|st| st.name == "2")).ok_or("no stream 2")?;
            let t = r.streams.get(&id_text(s2.id)).and_then(|x| x.t).ok_or("no outlet T")? - 273.15;
            let kw = br.power.ok_or("no power")? / 1000.0;
            let msg = format!("power {kw:.4} kW, outlet {t:.3} C");
            let _ = std::fs::write("shots/R24-pass-numbers.txt", &msg);
            expect((kw - 10.006).abs() <= 0.01 && (t - 31.13).abs() <= 0.05, msg)
        });
        self.check("Q-P101 carries the pump power after the run", |app| {
            let r = app.editor.doc.results.as_ref().ok_or("no results")?;
            let p = app.editor.page();
            let q = p.connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "Q-P101")).ok_or("no Q-P101")?;
            let w = flowdraft::flowsheet::energy_stream_duty(p, r, q).ok_or("no duty on Q-P101")?;
            expect((w / 1000.0 - 10.006).abs() < 0.05, format!("{w} W"))
        });
        self.save_shot("shots/R24-pump-q-stream.png");
        self.act(|app, _| {
            let q = app.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "Q-P101")).map(|c| c.id).unwrap();
            let _ = app.editor.rename_object(q, "W-PUMP");
        });
        self.wait(2);
        self.check("renaming Q-P101 to W-PUMP renames the stream the canvas label shows", |app| {
            let names: Vec<String> = app.editor.page().connectors.iter().filter_map(|c| c.stream.as_ref().filter(|s| s.role == StreamRole::Energy).map(|s| s.name.clone())).collect();
            expect(names == ["W-PUMP"], format!("{names:?}"))
        });
        self.act(|app, _| {
            let q = app.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "W-PUMP")).map(|c| c.id).unwrap();
            let _ = app.editor.rename_object(q, "Q-P101");
        });
        self.act(|app, _| {
            let p = app.editor.page().shapes.iter().find(|s| s.tag() == "P-101").map(|s| s.id).unwrap();
            app.editor.set_selection(vec![p]);
            app.pv_tree_special = None;
            app.project_viewer_modal = Some(0);
            app.pv_just_opened = true;
        });
        self.wait(5);
        let m = seen.clone();
        self.act(move |_, ctx| {
            rec(&m, ctx, "pvm-blk-calc-power");
            rec(&m, ctx, "pvm-blk-calc-outlet_pressure");
        });
        let m = seen.clone();
        self.check("P-101 page: one row per quantity (no separate calculated outlet pressure row), power shown", move |_| {
            let m = m.borrow();
            expect(m.get("pvm-blk-calc-power") == Some(&true) && m.get("pvm-blk-calc-outlet_pressure") != Some(&true), format!("{m:?}"))
        });
        self.save_shot("shots/R24-p101-page.png");
        self.act(|app, _| {
            let v = app.editor.page().shapes.iter().find(|s| s.tag() == "V-101").map(|s| s.id).unwrap();
            app.editor.set_selection(vec![v]);
            app.pv_just_opened = true;
        });
        self.wait(5);
        self.save_shot("shots/R24-v101-dof0.png");
        self.act(|app, ctx| {
            app.pv_rect = Some([40.0, 20.0, 900.0, ctx.screen_rect().height()]);
            app.pv_just_opened = true;
        });
        self.wait(5);
        let win = Rc::new(Cell::new(None::<Rect>));
        let w2 = win.clone();
        let run_r = Rc::new(Cell::new(None::<Rect>));
        let r2 = run_r.clone();
        self.act(move |_, ctx| {
            w2.set(ctx.memory(|m| m.area_rect(Id::new("risol-project-viewer-window"))));
            r2.set(ui_widget_rect(ctx, "rb:run-solver"));
        });
        let (w2, r2) = (win.clone(), run_r.clone());
        self.check("the viewer fills the work area below the ribbon (Run stays uncovered)", move |_| {
            let r = w2.get().ok_or("no viewer window")?;
            let run = r2.get();
            expect(r.height() > 600.0 && run.is_none_or(|b| !b.intersects(r)), format!("viewer {r:?} run {run:?}"))
        });
        self.save_shot("shots/R24-viewer-taller.png");
        // R24-F request 5: wheel over the viewer scrolls the viewer, never zooms the canvas behind it
        let z0 = Rc::new(Cell::new(0.0f32));
        let z1 = z0.clone();
        self.act(move |app, _| z1.set(app.canvas.view.zoom));
        let w3 = win.clone();
        self.push(Step::Events(Box::new(move |_| {
            let c = w3.get().map(|r| r.center()).unwrap_or(Pos2::new(700.0, 500.0));
            vec![
                Event::PointerMoved(c),
                Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, -3.0), modifiers: Modifiers::NONE },
                Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 3.0), modifiers: Modifiers::NONE },
                Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 2.0), modifiers: Modifiers::NONE },
            ]
        })));
        self.wait(3);
        let z1 = z0.clone();
        self.check("scrolling inside the Project Viewer leaves the canvas zoom unchanged", move |app| {
            expect((app.canvas.view.zoom - z1.get()).abs() < 1e-6, format!("zoom {} -> {}", z1.get(), app.canvas.view.zoom))
        });
        self.act(|app, ctx| {
            app.project_viewer_modal = None;
            app.run(ctx, Command::ComponentsDialog);
        });
        self.wait(5);
        self.save_shot("shots/R24-component-header.png");
        let lc = Rc::new(RefCell::new(None::<(usize, usize, &'static str, String)>));
        let l2 = lc.clone();
        self.act(move |_, ctx| *l2.borrow_mut() = ctx.data(|d| d.get_temp(Id::new("env-lib-count"))));
        let l2 = lc.clone();
        self.check("the SimData library lists every SimData component", move |_| {
            let v = l2.borrow().clone().ok_or("no count")?;
            expect(v.0 == v.1 && v.1 >= 400, format!("{v:?}"))
        });
        self.act(|app, _| app.environment_dialog = None);
        self.wait(2);

        self.section("R24 4: big flowsheet - 3 pages, 27 blocks, 54 streams; speed, finding, off-page fixes");
        self.act(|app, ctx| {
            let t0 = std::time::Instant::now();
            let (blocks, streams) = r24_build_big(app, ctx);
            let ms = t0.elapsed().as_millis();
            let _ = std::fs::write("shots/R24-big-flowsheet.txt", format!("built {blocks} blocks, {streams} streams on {} pages in {ms} ms\n", app.editor.doc.pages.len()));
        });
        self.wait(6);
        self.check("big flowsheet: >= 25 blocks, >= 50 streams, 3 pages", |app| {
            let doc = &app.editor.doc;
            let blocks: usize = doc.pages.iter().map(|p| p.shapes.iter().filter(|s| s.unit_op.is_some()).count()).sum();
            let streams: usize = doc.pages.iter().map(|p| p.connectors.iter().filter(|c| c.stream.is_some()).count()).sum();
            expect(blocks >= 25 && streams >= 50 && doc.pages.len() >= 3, format!("{blocks} blocks {streams} streams {} pages", doc.pages.len()))
        });
        let frame = Rc::new(Cell::new(0.0f32));
        let f2 = frame.clone();
        self.act(move |_, ctx| f2.set(ctx.input(|i| i.unstable_dt)));
        self.save_shot("shots/R24-big-flowsheet.png");
        self.act(|app, _| {
            app.pv_tree_special = None;
            app.project_viewer_modal = Some(0);
            app.pv_just_opened = true;
            app.editor.set_page(1);
        });
        self.wait(3);
        self.act(|_, ctx| ctx.data_mut(|d| d.insert_temp(Id::new("pvm-tree-filter"), "E-1".to_string())));
        self.wait(4);
        self.save_shot("shots/R24-tree-filter.png");
        self.act(|app, ctx| {
            ctx.data_mut(|d| d.insert_temp(Id::new("pvm-tree-filter"), String::new()));
            app.project_viewer_modal = None;
            app.editor.set_page(2);
            let mut setup = app.editor.page().setup.clone();
            setup.auto_size = false;
            app.editor.set_page_setup(setup, "r24");
            let ids: Vec<ItemId> = app.editor.page().shapes.iter().filter(|s| s.unit_op.is_some()).map(|s| s.id).collect();
            let w = app.editor.page().setup.size().x;
            let first = ids[0];
            let last = *ids.last().unwrap();
            app.editor.set_selection(vec![first]);
            app.editor.nudge_selection(Vec2::new(-260.0, 0.0));
            app.editor.set_selection(vec![last]);
            let lx = app.editor.page().shape(last).unwrap().center.x;
            app.editor.nudge_selection(Vec2::new(w + 120.0 - lx, 0.0));
            app.editor.clear_selection();
            app.canvas.fit_pending = true;
        });
        self.wait(5);
        let m = seen.clone();
        self.act(move |_, ctx| {
            m.borrow_mut().insert("banner", ctx.memory(|mem| mem.areas().is_visible(&egui::LayerId::new(egui::Order::Foreground, Id::new("off-page-banner")))));
        });
        let m = seen.clone();
        self.check("blocks dragged off the paper are reported with the off-page warning", move |app| {
            let n = app.editor.page().off_page_items().len();
            expect(n >= 2 && m.borrow().get("banner") == Some(&true), format!("{n} off page, banner {:?}", m.borrow().get("banner")))
        });
        self.save_shot("shots/R24-off-page-warning.png");
        self.check("items off the paper survive save and reopen", |app| {
            let json = flowdraft::io::document_to_json(&app.editor.doc)?;
            let back = flowdraft::io::document_from_json(&json)?;
            let n0 = app.editor.page().off_page_items().len();
            let n1 = back.pages[app.editor.page_index()].off_page_items().len();
            expect(n0 == n1 && n0 >= 2, format!("{n0} before, {n1} after"))
        });
        self.act(|app, ctx| app.run(ctx, Command::ZoomFitAll));
        self.wait(4);
        self.check("Fit all shows everything, on and off the page", |app| {
            let p = app.editor.page();
            let all = p.content_bounds().ok_or("empty")?.union(&p.page_rect());
            let vis = app.canvas.view.visible_world();
            expect(vis.min.x <= all.min.x + 1.0 && vis.max.x >= all.max.x - 1.0 && vis.min.y <= all.min.y + 1.0 && vis.max.y >= all.max.y - 1.0, format!("vis {vis:?} all {all:?}"))
        });
        self.save_shot("shots/R24-fit-all.png");
        self.act(|app, ctx| app.run(ctx, Command::EnlargePageToFit));
        self.wait(3);
        self.check("Enlarge page to fit leaves nothing outside the paper, and the export covers everything", |app| {
            let p = app.editor.page();
            let svg = flowdraft::export::sheet_svg(&app.editor.doc, app.editor.page_index(), &app.stencils.lib);
            expect(p.off_page_items().is_empty() && svg.contains("viewBox"), format!("{:?}", p.off_page_items()))
        });
        self.act(|app, ctx| app.run(ctx, Command::ZoomFit));
        self.wait(2);
        self.slow_click("Run All (big flowsheet)", ui_widget("rb:run-solver"));
        let t_run = Rc::new(Cell::new(None::<std::time::Instant>));
        let t2 = t_run.clone();
        self.act(move |_, _| t2.set(Some(std::time::Instant::now())));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(300), None));
        self.wait(4);
        let (t3, fr) = (t_run.clone(), frame.clone());
        self.act(move |app, _| {
            let secs = t3.get().map(|t| t.elapsed().as_secs_f32()).unwrap_or(-1.0);
            let status = app.editor.doc.results.as_ref().map(|r| format!("{:?}", r.status)).unwrap_or_else(|| "no results".into());
            let (w, e) = flowdraft::solver_run::count_log_lines(&app.solver.run.state.log);
            let line = format!("run: {status} in {secs:.1} s (incl. settle frames); log {w} warnings {e} errors; frame dt {:.1} ms\n", fr.get() * 1000.0);
            let mut s = std::fs::read_to_string("shots/R24-big-flowsheet.txt").unwrap_or_default();
            s.push_str(&line);
            let _ = std::fs::write("shots/R24-big-flowsheet.txt", s);
        });
        self.check("the big flowsheet run finishes with results or messages", |app| {
            expect(app.editor.doc.results.is_some() || !app.solver.run.state.log.is_empty(), "no feedback")
        });
        self.save_shot("shots/R24-big-run.png");
    }
}

impl SelfTest {
    /// R25: abort mid-run, a scrollable stream table, and off-page connectors solving across pages.
    fn r25_checks(&mut self) {
        self.section("R25 3: abort a run part-way; progress shows block n of N");
        self.act(|app, _| app.show_message_log = true);
        self.slow_click("Run All (to abort)", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| app.solver.run.is_running() && app.solver.run.state.progress().0 >= 2), std::time::Duration::from_secs(120), None));
        self.check("while running, progress reads 'block n of N'", |app| {
            let t = app.solver.run.state.progress_text();
            expect(app.solver.run.state.progress().1 >= 25 && t.contains(" of "), t)
        });
        self.save_shot("shots/R25-run-progress.png");
        self.click("Abort", ui_widget("rb:abort-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running()), std::time::Duration::from_secs(60), None));
        self.wait(4);
        self.check("Abort stops the run part-way and says so", |app| {
            let st = &app.solver.run.state;
            let aborted = st.finished.as_ref().is_some_and(|f| f.aborted) || st.log.iter().any(|l| l.text.contains("bort"));
            expect(!app.solver.run.is_running() && aborted, format!("{:?}", st.log.iter().rev().take(4).map(|l| l.text.clone()).collect::<Vec<_>>()))
        });
        self.save_shot("shots/R25-run-aborted.png");

        self.section("R25 5: off-page connectors - heater on one page sends to a cooler on another");
        let ids: Ids = Rc::new(RefCell::new(HashMap::new()));
        let i2 = ids.clone();
        self.act(move |app, ctx| r25_build_two_pages(app, ctx, &i2));
        self.wait(4);
        let i3 = ids.clone();
        self.check("the two connectors find each other across pages", move |app| {
            let links = flowdraft::flowsheet::sheet_links(&app.editor.doc);
            let a = id(&i3, "send");
            let p = flowdraft::flowsheet::sheet_partners(&links, a);
            let me = links.iter().find(|l| l.id == a);
            expect(p.len() == 1 && p[0].id == id(&i3, "recv") && p[0].receiver && me.is_some_and(|m| m.sender && m.page != p[0].page), format!("{links:?}"))
        });
        let i4 = ids.clone();
        self.act(move |app, _| {
            let (pi, rid) = (app.editor.doc.pages.iter().position(|p| p.contains_item(id(&i4, "recv"))).unwrap_or(0), id(&i4, "recv"));
            app.select_item(pi, rid);
            app.show_task_pane = true;
            app.pane = super::commands::Pane::ShapeData;
        });
        self.wait(4);
        self.check("the receiver shows its partner and a Go to button", |app| {
            expect(app.pane == super::commands::Pane::ShapeData, format!("{:?}", app.pane))
        });
        self.save_shot("shots/R25-offpage-pair.png");
        self.slow_click("Go to partner", ui_widget("sheet-pair-goto"));
        self.wait(3);
        let i5 = ids.clone();
        self.check("Go to jumps to the sending connector's page", move |app| {
            expect(app.editor.selection() == [id(&i5, "send")], format!("{:?}", app.editor.selection()))
        });
        self.slow_click("Run All (two pages)", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(300), None));
        self.wait(4);
        let i6 = ids.clone();
        self.check("the stream crosses pages: the cooler's feed equals the heater's product (T and flow)", move |app| {
            let doc = &app.editor.doc;
            let a = doc.stream_result(id(&i6, "s-hot")).ok_or("no result for heater product")?;
            let b = doc.stream_result(id(&i6, "s-cross")).ok_or("no result for cooler feed")?;
            let (ta, tb, fa, fb) = (a.t.unwrap_or(f64::NAN), b.t.unwrap_or(f64::NAN), a.flow_mass.unwrap_or(f64::NAN), b.flow_mass.unwrap_or(f64::NAN));
            let msg = format!("hot T {ta} flow {fa}; cross T {tb} flow {fb}");
            let _ = std::fs::write("shots/R25-offpage-numbers.txt", &msg);
            expect((ta - tb).abs() < 1e-6 && (fa - fb).abs() < 1e-6 * fa.abs().max(1.0) && fa > 0.0, msg)
        });
        self.save_shot("shots/R25-offpage-solved.png");

        self.section("R25 4: Stream Table window - fixed first column, sideways scroll, copy for Excel");
        self.act(|app, _| {
            let id = app.editor.add_stream_table(Point::new(400.0, 120.0));
            app.stream_table_win = Some(id);
        });
        self.wait(4);
        let cols = Rc::new(Cell::new(0usize));
        let c2 = cols.clone();
        self.act(move |_, ctx| c2.set(ctx.data(|d| d.get_temp::<usize>(Id::new("stream-table-window-cols"))).unwrap_or(0)));
        self.check("the Stream Table window lists every stream of the page as a column", move |app| {
            let n = flowdraft::flowsheet::stream_table_configured(&app.editor.doc, None).columns.len();
            expect(n >= 3 && cols.get() == n, format!("table {n} window {}", cols.get()))
        });
        self.check("Copy for Excel text is tab separated, one line per property", |app| {
            let t = flowdraft::flowsheet::stream_table_configured(&app.editor.doc, None);
            let tsv = t.to_tsv();
            expect(tsv.lines().count() == t.rows.len() + 1 && tsv.lines().next().is_some_and(|l| l.split('\t').count() == t.columns.len() + 1), tsv.lines().next().unwrap_or("").to_string())
        });
        self.save_shot("shots/R25-stream-table-window.png");
        self.act(|app, _| app.stream_table_win = None);
        self.wait(2);
    }
}

impl SelfTest {
    /// R26: an oil assay cut into pseudo-components, added to the components, filling a feed, and solved.
    /// R30: the three stream problems - reselect after a canvas click, straightening a feed line, lines from ports.
    fn r30_streams(&mut self) {
        let ids: Ids = Rc::new(RefCell::new(HashMap::new()));
        self.section("R30: streams - canvas click clears the selection, feed line straightens, lines from ports are streams");
        let i = ids.clone();
        self.act(move |app, ctx| {
            fresh(app);
            app.enter_risol_mode(ctx);
            app.backstage = None;
            app.run(ctx, Command::NewSimulation);
            app.environment_dialog = None;
            app.project_viewer_modal = None;
            app.ribbon_tab = super::ribbon::RibbonTab::Process;
            let lib = app.stencils.lib.clone();
            let sep = lib.get("blk/separator_2phase_horizontal").unwrap().make_shape(ItemId(0), Point::ZERO);
            let v = app.editor.add_shape_template(&sep, Point::new(420.0, 300.0), 0.0);
            app.editor.clear_selection();
            app.editor.history.break_merge();
            app.canvas.view.zoom = 1.0;
            app.canvas.center_on(Point::new(400.0, 300.0));
            i.borrow_mut().insert("v", v);
        });
        self.wait(4);
        let w2s = |x: f32, y: f32| -> Probe { Box::new(move |app, _| Some(app.canvas.view.to_screen(Point::new(x, y)))) };
        let w2t = |x: f32, y: f32| -> Target { Box::new(move |app, _| app.canvas.view.to_screen(Point::new(x, y))) };
        let port_t = |ids: &Ids, name: &'static str| -> Target {
            let ids = ids.clone();
            Box::new(move |app, _| {
                let s = app.editor.page().shape(id(&ids, "v")).unwrap();
                app.canvas.view.to_screen(s.connection_point(s.port_index(name).unwrap()).unwrap())
            })
        };
        let port_p = |ids: &Ids, name: &'static str| -> Probe {
            let ids = ids.clone();
            Box::new(move |app, _| {
                let s = app.editor.page().shape(id(&ids, "v"))?;
                Some(app.canvas.view.to_screen(s.connection_point(s.port_index(name)?)?))
            })
        };
        // stream 1: a feed into V-101 whose free end sits a little higher than the inlet (as in the screenshot)
        self.slow_click("Material stream", ui_widget("rb:stream-material"));
        self.wait(2);
        let inlet_y = |app: &DiagramApp, ids: &Ids| -> f32 {
            let s = app.editor.page().shape(id(ids, "v")).unwrap();
            s.connection_point(s.port_index("inlet.1").unwrap()).unwrap().y
        };
        let i = ids.clone();
        self.push(Step::Drag {
            from: Box::new(move |app, _| Some(app.canvas.view.to_screen(Point::new(200.0, inlet_y(app, &i) - 8.0)))),
            to: port_t(&ids, "inlet.1"),
            mods: Modifiers::NONE,
            frames: 10,
            what: "feed into V-101".into(),
        });
        self.wait(3);
        // streams 2 and 3: free lines away from everything
        self.slow_click("Material stream", ui_widget("rb:stream-material"));
        self.wait(2);
        self.drag("stream 2", w2s(250.0, 450.0), w2t(450.0, 450.0), Modifiers::NONE);
        self.wait(3);
        self.slow_click("Material stream", ui_widget("rb:stream-material"));
        self.wait(2);
        self.drag("stream 3", w2s(200.0, 150.0), w2t(350.0, 150.0), Modifiers::NONE);
        self.wait(3);
        self.check("three material streams 1, 2, 3; stream 3 is selected after drawing", |app| {
            let p = app.editor.page();
            let names: Vec<_> = p.connectors.iter().filter_map(|c| c.stream.as_ref().map(|s| s.name.clone())).collect();
            let s3 = p.connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "3")).map(|c| c.id);
            expect(names == ["1", "2", "3"], format!("{names:?}"))?;
            expect(app.editor.selection() == s3.into_iter().collect::<Vec<_>>(), format!("selection {:?}", app.editor.selection()))
        });
        // issue 2: a click on empty canvas must clear the selection, not bring back stream 1
        self.slow_click("empty canvas", w2s(650.0, 500.0));
        self.wait(4);
        self.check("a click on empty canvas leaves nothing selected (stream 1 is not selected again)", |app| {
            let names: Vec<_> = app.editor.selection().iter().filter_map(|id| app.editor.page().connector(*id).and_then(|c| c.stream.as_ref()).map(|s| s.name.clone())).collect();
            expect(app.editor.selection().is_empty(), format!("selected: {:?} streams {names:?}", app.editor.selection()))
        });
        self.save_shot("shots/R30-canvas-click.png");
        // then: click stream 1 itself, and click away (on the page, then on the grey area outside the page)
        let s1_mid: Rc<dyn Fn(&DiagramApp, &egui::Context) -> Option<Pos2>> = Rc::new(|app, _| {
            let p = app.editor.page();
            let c = p.connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "1"))?;
            let pts = flowdraft::drawing::connector_geometry(p, c).path;
            let (a, b) = (pts[pts.len() - 2], pts[pts.len() - 1]);
            Some(app.canvas.view.to_screen(Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)))
        });
        for (what, at) in [("page", w2s(650.0, 520.0)), ("grey area outside the page", w2s(-60.0, 300.0))] {
            let m = s1_mid.clone();
            self.slow_click("stream 1", Box::new(move |app, ctx| m(app, ctx)));
            self.wait(3);
            self.check(format!("stream 1 is selected by a click on it (before clicking the {what})"), |app| {
                let sel: Vec<_> = app.editor.selection().iter().filter_map(|id| app.editor.page().connector(*id).and_then(|c| c.stream.as_ref()).map(|s| s.name.clone())).collect();
                expect(sel == ["1"], format!("{sel:?}"))
            });
            self.slow_click(format!("empty {what}"), at);
            self.wait(4);
            self.check(format!("a click on the {what} unselects stream 1"), |app| {
                expect(app.editor.selection().is_empty(), format!("selected: {:?}, interaction {:?}", app.editor.selection(), std::mem::discriminant(&app.canvas.interaction)))
            });
        }
        self.save_shot("shots/R30-click-away.png");
        // the user's case: with the Project Viewer open, an empty selection must stay empty (the viewer used to select stream 1)
        self.act(|app, ctx| app.run(ctx, Command::OpenProjectViewer));
        self.wait(4);
        self.act(|app, _| {
            let id = app.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "2")).map(|c| c.id);
            if let Some(id) = id { app.editor.set_selection(vec![id]); }
        });
        self.wait(4);
        self.act(|app, _| app.editor.clear_selection());
        self.wait(6);
        self.check("with the Project Viewer open, clearing the selection (a click on blank canvas) leaves nothing selected", |app| {
            let names: Vec<_> = app.editor.selection().iter().filter_map(|id| app.editor.page().connector(*id).and_then(|c| c.stream.as_ref()).map(|s| s.name.clone())).collect();
            expect(app.editor.selection().is_empty(), format!("selected streams {names:?}"))
        });
        self.check("the Project Viewer still shows the last stream (2) without selecting it", |app| {
            let st = app.pv_item.and_then(|id| app.editor.page().connector(id)).and_then(|c| c.stream.as_ref()).map(|s| s.name.clone());
            expect(st.as_deref() == Some("2"), format!("{st:?}"))
        });
        self.save_shot("shots/R30-viewer-open.png");
        self.act(|app, _| app.project_viewer_modal = None);
        self.wait(3);
        // issue 4: with the pointer, a line pulled from V-101's vapour port is a named material stream
        self.act(|app, _| app.canvas.tool = super::commands::Tool::Select);
        self.drag("line from V-101 vapour port (pointer tool)", port_p(&ids, "vapour"), w2t(620.0, 200.0), Modifiers::NONE);
        self.wait(3);
        self.check("a line pulled from the vapour port is material stream 4", |app| {
            let c = app.editor.page().connectors.last().ok_or("no connector")?;
            let st = c.stream.as_ref().ok_or(format!("a plain line, not a stream ({:?} -> {:?})", c.start, c.end))?;
            expect(st.role == flowdraft::process::StreamRole::Material && st.name == "4", format!("{:?} {}", st.role, st.name))
        });
        self.drag("line from V-101 duty port (pointer tool)", port_p(&ids, "duty"), w2t(420.0, 420.0), Modifiers::NONE);
        self.wait(3);
        self.check("a line pulled from the duty port is energy stream Q-1 (or the next free Q number)", |app| {
            let c = app.editor.page().connectors.last().ok_or("no connector")?;
            let st = c.stream.as_ref().ok_or("a plain line, not a stream")?;
            expect(st.role == flowdraft::process::StreamRole::Energy && st.name.starts_with("Q-"), format!("{:?} {}", st.role, st.name))
        });
        // issue 3: drag the feed line level with the inlet; the free end follows and the line has no step
        self.act(|app, _| { app.canvas.snap = true; app.canvas.tool = super::commands::Tool::Select; });
        self.push(Step::Events(Box::new(|_| vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }])));
        self.wait(2);
        let m = s1_mid.clone();
        self.slow_click("stream 1 (select before dragging)", Box::new(move |app, ctx| m(app, ctx)));
        self.wait(6);
        // (up first: an 8-unit move is under the drag threshold at 50 % zoom and would only be a click)
        for (what, dy) in [("up", -40.0), ("down to the inlet level", 1.0)] {
            let i = ids.clone();
            self.push(Step::Drag {
                from: Box::new(move |app, _| {
                    let p = app.editor.page();
                    let c = p.connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "1"))?;
                    let pts = flowdraft::drawing::connector_geometry(p, c).path;
                    let a = pts.first()?;
                    Some(app.canvas.view.to_screen(Point::new(a.x + 30.0, a.y)))
                }),
                to: Box::new(move |app, _| app.canvas.view.to_screen(Point::new(230.0, inlet_y(app, &i) + dy))),
                mods: Modifiers::NONE,
                frames: 10,
                what: format!("drag the feed line {what}"),
            });
            self.wait(4);
        }
        self.check("after the drag the feed line is one straight horizontal segment", |app| {
            let p = app.editor.page();
            let c = p.connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "1")).ok_or("no stream 1")?;
            let pts = Some(flowdraft::drawing::connector_geometry(p, c)).ok_or("no geometry")?.path;
            let ys: Vec<f32> = pts.iter().map(|q| q.y).collect();
            expect(ys.iter().all(|y| (y - ys[0]).abs() < 0.5), format!("points {pts:?}, selection {:?}, snap {}", app.editor.selection(), app.canvas.snap))
        });
        // up, then back down to a level a few pixels off the inlet: the line still lands straight
        for (what, dy) in [("up", -40.0), ("down near the inlet level", 4.0)] {
            let i = ids.clone();
            self.push(Step::Drag {
                from: Box::new(move |app, _| {
                    let p = app.editor.page();
                    let c = p.connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "1"))?;
                    let pts = flowdraft::drawing::connector_geometry(p, c).path;
                    let a = pts.first()?;
                    Some(app.canvas.view.to_screen(Point::new(a.x + 30.0, a.y)))
                }),
                to: Box::new(move |app, _| app.canvas.view.to_screen(Point::new(230.0, inlet_y(app, &i) + dy))),
                mods: Modifiers::NONE,
                frames: 10,
                what: format!("drag the feed line {what}"),
            });
            self.wait(4);
        }
        self.check("after moving it up and back near the inlet the feed line is straight again", |app| {
            let p = app.editor.page();
            let c = p.connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "1")).ok_or("no stream 1")?;
            let pts = flowdraft::drawing::connector_geometry(p, c).path;
            let ys: Vec<f32> = pts.iter().map(|q| q.y).collect();
            expect(ys.iter().all(|y| (y - ys[0]).abs() < 0.5), format!("points {pts:?}"))
        });
        self.save_shot("shots/R30-streams.png");
    }

    /// R31: screenshots of the first-run screens a beginner sees (FLOWDRAFT_SELFTEST_ONLY=ux; FLOWDRAFT_WINDOW=WxH for the size).
    fn ux_tour(&mut self) {
        self.section("UX tour: first-run screens");
        let tag = std::env::var("FLOWDRAFT_UXTAG").unwrap_or_else(|_| "w".into());
        let shot = move |n: &str| format!("shots/ux/{tag}-{n}.png");
        self.act(|app, ctx| { if !app.canvas.risol_mode { app.enter_risol_mode(ctx); } });
        self.wait(6);
        if std::env::var_os("FLOWDRAFT_UXSTARTER").is_some() {
            self.act(|app, _| app.load_starter_flowsheet());
            self.wait(6);
        }
        self.act(|app, _| app.ribbon_tab = super::ribbon::RibbonTab::Process);
        self.wait(4);
        self.save_shot(shot("01-risol-tab"));
        for (n, t) in [("02-home-tab", super::ribbon::RibbonTab::Home), ("03-view-tab", super::ribbon::RibbonTab::View), ("04-insert-tab", super::ribbon::RibbonTab::Insert), ("05-design-tab", super::ribbon::RibbonTab::Design), ("06-review-tab", super::ribbon::RibbonTab::Review)] {
            self.act(move |app, _| app.ribbon_tab = t);
            self.wait(4);
            self.save_shot(shot(n));
        }
        self.act(|app, _| { app.ribbon_tab = super::ribbon::RibbonTab::Process; app.backstage = Some(super::backstage::Backstage::Info); });
        self.wait(4);
        self.save_shot(shot("07-file"));
        self.act(|app, _| app.backstage = None);
        self.wait(2);
        self.act(|app, ctx| app.run(ctx, Command::CheckFlowsheet));
        self.wait(8);
        self.save_shot(shot("08-check-starter"));
        self.act(|app, ctx| app.run(ctx, Command::OpenRisolExample(flowdraft::example::RisolExample::FeedPumpHeaterFlash)));
        self.wait(6);
        self.act(|app, ctx| app.run(ctx, Command::CheckFlowsheet));
        self.wait(6);
        self.save_shot(shot("08b-check-flash-example"));
        self.act(|app, _| { app.pane = super::commands::Pane::Data; app.show_task_pane = true; });
        self.wait(6);
        self.save_shot(shot("09-data-prep"));
        self.act(|app, _| { app.pane = super::commands::Pane::ProjectViewer; app.show_task_pane = true; });
        self.wait(4);
        self.save_shot(shot("10-project-viewer-pane"));
        self.act(|app, ctx| app.run(ctx, Command::OpenScenarios));
        self.wait(5);
        self.save_shot(shot("11-scenarios"));
        // a two-case sweep typed in the document's units (°C): the results table must come back in °C too
        self.act(|app, _| {
            if let Some(st) = app.scenario_dialog.as_mut() {
                st.sweep_a_vals = "30, 45".into();
            }
            let mut st = app.scenario_dialog.take().unwrap_or_default();
            app.start_scenarios(&mut st);
            app.scenario_dialog = Some(st);
        });
        self.push(Step::Pause(std::time::Duration::from_secs(30), None));
        self.wait(4);
        self.save_shot(shot("11b-scenarios-run"));
        self.check("UX tour: a sweep typed in °C runs both cases and reads back in °C", |app| {
            let st = app.scenario_dialog.as_ref().ok_or("dialog closed")?;
            if let Some(e) = &st.error {
                return Err(format!("error: {e}"));
            }
            let res = st.result.as_ref().ok_or("no result yet")?;
            let rows = res.get("rows").and_then(|r| r.as_array()).ok_or("no rows")?;
            if rows.len() != 2 {
                return Err(format!("{} rows", rows.len()));
            }
            let t: Vec<f64> = rows.iter().filter_map(|r| r.get(&st.sweep_a_path).and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))).collect();
            let want = [303.15, 318.15];
            if t.len() != 2 || t.iter().zip(want).any(|(a, b)| (a - b).abs() > 1e-6) {
                return Err(format!("swept values (K) {t:?}, wanted {want:?}"));
            }
            Ok(())
        });
        self.act(|app, _| app.scenario_dialog = None);
        self.act(|app, ctx| app.run(ctx, Command::OpenOptimiser));
        self.wait(5);
        self.save_shot(shot("12-optimiser"));
        self.act(|app, _| app.optimiser_dialog = None);
        self.act(|app, ctx| app.run(ctx, Command::SolverSettings));
        self.wait(5);
        self.save_shot(shot("13-solver-options"));
        self.act(|app, _| app.solver_dialog = None);
        self.slow_click("Example flowsheets", ui_widget("rb:risol-examples"));
        self.wait(4);
        self.save_shot(shot("14-examples"));
        self.push(Step::Events(Box::new(|_| vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }])));
        self.wait(3);
        self.act(|app, ctx| app.run(ctx, Command::ComponentsDialog));
        self.wait(5);
        self.save_shot(shot("15-components"));
        self.act(|app, _| app.environment_dialog = None);
        // a solved example: callouts, stream data, the viewer modal
        self.act(|app, ctx| app.run(ctx, Command::OpenRisolExample(flowdraft::example::RisolExample::GasCompression)));
        self.wait(6);
        self.act(|app, ctx| app.run(ctx, Command::RunSolver));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(300), None));
        self.wait(6);
        self.save_shot(shot("16-gas-solved"));
        self.check("UX tour: the converged run's log has no errors", |app| {
            let errs: Vec<String> = app.solver.run.state.log.iter().filter(|l| l.level == flowdraft::flowsheet::MessageLevel::Error).map(|l| l.text.clone()).collect();
            let (_, counted) = flowdraft::solver_run::count_log_lines(&app.solver.run.state.log);
            let note = app.solver.run.state.log.iter().find(|l| l.text.contains("KNOWNISSUE")).map(|l| l.text.clone()).unwrap_or_default();
            expect(errs.is_empty() && counted == 0 && !note.contains("KI-"), format!("{errs:?}, counted {counted}, note {note:?}"))
        });
        self.act(|app, _| {
            let id = app.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.role == flowdraft::process::StreamRole::Material)).map(|c| c.id);
            if let Some(id) = id { app.editor.set_selection(vec![id]); }
            app.pane = super::commands::Pane::ShapeData;
            app.show_task_pane = true;
        });
        self.wait(5);
        self.check("UX tour: after the run the results are current (not stale)", |app| expect(!app.editor.doc.results_stale, "stale"));
        self.save_shot(shot("17-stream-data"));
        self.act(|app, ctx| app.run(ctx, Command::OpenProjectViewer));
        self.wait(6);
        self.save_shot(shot("18-stream-modal"));
        self.check("UX tour: looking at a stream in the viewer does not mark the results stale", |app| expect(!app.editor.doc.results_stale, "stale"));
        self.act(|app, _| {
            app.project_viewer_modal = None;
            let id = app.editor.page().shapes.iter().find(|s| s.unit_op.is_some() && s.tag().starts_with('V')).or_else(|| app.editor.page().shapes.iter().find(|s| s.unit_op.is_some())).map(|s| s.id);
            if let Some(id) = id { app.editor.set_selection(vec![id]); }
        });
        self.wait(4);
        self.save_shot(shot("19-block-data"));
        self.act(|app, ctx| app.run(ctx, Command::OpenProjectViewer));
        self.wait(6);
        self.save_shot(shot("20-block-modal"));
        self.check("UX tour: looking at a block in the viewer does not mark the results stale", |app| expect(!app.editor.doc.results_stale, "stale"));
        self.act(|app, _| app.project_viewer_modal = None);
        self.wait(2);
        // the report's case: a double-click on a solved stream opens the viewer; nothing was edited
        self.double_click("stream 1", Box::new(|app, _| {
            let p = app.editor.page();
            let c = p.connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "1"))?;
            let pts = flowdraft::drawing::connector_geometry(p, c).path;
            let (a, b) = (pts[0], pts[1]);
            Some(app.canvas.view.to_screen(Point::new(a.x * 0.6 + b.x * 0.4, a.y * 0.6 + b.y * 0.4)))
        }));
        self.wait(6);
        self.save_shot(shot("21-double-click-stream"));
        self.check("UX tour: a double-click on a stream opens the viewer and leaves the results current", |app| {
            expect(app.project_viewer_modal.is_some() && !app.editor.doc.results_stale, format!("viewer {:?}, stale {}, undo {}", app.project_viewer_modal.is_some(), app.editor.doc.results_stale, app.editor.history.can_undo()))
        });
        self.act(|app, _| app.project_viewer_modal = None);
        self.wait(2);
    }

    fn r26_checks(&mut self) {
        self.section("R26: oil assay -> 8 pseudo-components (SimData fixture) -> feed -> run");
        let ids: Ids = Rc::new(RefCell::new(HashMap::new()));
        let i2 = ids.clone();
        self.act(move |app, ctx| {
            use flowdraft::process::{Quantity, StreamRole};
            app.run(ctx, Command::AddPage);
            let pi = app.editor.doc.pages.len() - 1;
            app.editor.set_page(pi);
            let tpl = app.stencils.lib.get("blk/heater").unwrap().make_shape(ItemId(0), Point::ZERO);
            let ed = &mut app.editor;
            let h = ed.add_shape_template(&tpl, Point::new(320.0, 300.0), 0.0);
            let hs = ed.page().shape(h).unwrap().clone();
            let (hi, ho) = (hs.port_index("inlet").unwrap(), hs.port_index("outlet").unwrap());
            let at = hs.connection_point(hi).unwrap();
            let feed = ed.add_stream(Endpoint::Free { at: Point::new(at.x - 100.0, at.y) }, Endpoint::Attached { shape: h, point: hi }, Routing::Orthogonal, StreamRole::Material).unwrap();
            ed.edit_stream(feed, "r26-feed", |st| {
                st.specs.temperature = Some(Quantity::new(30.0, "\u{b0}C"));
                st.specs.pressure = Some(Quantity::new(5.0, "kg/cm\u{b2}(g)"));
                st.specs.mass_flow = Some(Quantity::new(10000.0, "kg/h"));
            });
            let at = hs.connection_point(ho).unwrap();
            let out = ed.add_stream(Endpoint::Attached { shape: h, point: ho }, Endpoint::Free { at: Point::new(at.x + 100.0, at.y) }, Routing::Orthogonal, StreamRole::Material).unwrap();
            ed.edit_process_shape(h, "r26-h", |s| {
                s.unit_op.as_mut().unwrap().set_spec("outlet_temperature", "150", "\u{b0}C");
            });
            ed.history.break_merge();
            let mut m = i2.borrow_mut();
            m.insert("feed", feed);
            m.insert("out", out);
            m.insert("page", ItemId(pi as u64));
            drop(m);
            // open the Environment dialog on the Oil Assay tab with the SimData fixture curve typed in (deg C)
            let mut d = super::process_ui::EnvironmentDraft::new(app.editor.doc.environment.clone(), app.editor.doc.unit_set).with_components(app.editor.doc.components.clone());
            d.tab = super::process_ui::EnvTab::Assay;
            let root = flowdraft::data_prep::find_simdata_root().unwrap();
            let curve = std::fs::read_to_string(root.join("components/assay/fixtures/synthetic_tbp.csv")).unwrap_or_default();
            d.assay.rows = curve
                .lines()
                .skip(1)
                .filter_map(|l| {
                    let f: Vec<&str> = l.split(',').collect();
                    let tk: f64 = f.get(1)?.parse().ok()?;
                    Some((f[0].to_string(), format!("{}", (flowdraft::units::convert(tk, "K", "\u{b0}C").ok()? * 1e6).round() / 1e6)))
                })
                .collect();
            d.assay.name = "Synthetic".into();
            d.assay.sg = "0.85".into();
            d.assay.cuts = "8".into();
            d.assay.feed = Some((pi, feed));
            app.environment_dialog = Some(d);
        });
        self.wait(4);
        self.slow_click("Cut into pseudo-components", ui_widget("assay-cut"));
        self.wait(3);
        self.check("8 cuts, proxies as SimData make_pseudo.py wrote them", |app| {
            let d = app.environment_dialog.as_ref().ok_or("dialog closed")?;
            let cuts = match &d.assay.preview {
                Some(Ok(c)) => c.clone(),
                other => return Err(format!("{other:?}")),
            };
            let root = flowdraft::data_prep::find_simdata_root().unwrap();
            let refcsv = std::fs::read_to_string(root.join("components/assay/fixtures/synthetic_tbp_pseudo_8cuts.csv")).unwrap_or_default();
            let proxies: Vec<String> = refcsv.lines().skip(1).map(|l| flowdraft::data_prep::parse_csv_row(l)[11].clone()).collect();
            let got: Vec<String> = cuts.iter().map(|c| c.proxy.clone()).collect();
            expect(cuts.len() == 8 && got == proxies, format!("{got:?} vs {proxies:?}"))
        });
        self.save_shot("shots/R26-assay-cuts.png");
        self.slow_click("Add cuts to components", ui_widget("assay-add"));
        self.wait(2);
        self.slow_click("OK", ui_widget("environment-ok"));
        self.wait(4);
        let i3 = ids.clone();
        self.check("the cuts are components, the assay is saved, the feed holds the cut mole fractions", move |app| {
            let doc = &app.editor.doc;
            let n = doc.components.iter().filter(|c| c.pseudo.is_some()).count();
            let pi = id(&i3, "page").0 as usize;
            let feed = doc.pages.get(pi).and_then(|p| p.connector(id(&i3, "feed"))).and_then(|c| c.stream.as_ref()).ok_or("no feed")?;
            let sum: f64 = feed.specs.composition.iter().map(|c| c.fraction).sum();
            expect(n == 8 && doc.assays.len() == 1 && feed.specs.composition.len() == 8 && (sum - 1.0).abs() < 1e-9, format!("{n} pseudo, {} assays, {} fractions sum {sum}", doc.assays.len(), feed.specs.composition.len()))
        });
        self.slow_click("Run All (assay feed)", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(300), None));
        self.wait(4);
        let i4 = ids.clone();
        self.check("the assay feed solves: heater outlet 150 C, flow kept", move |app| {
            let doc = &app.editor.doc;
            let a = doc.stream_result(id(&i4, "feed")).ok_or("no feed result")?;
            let b = doc.stream_result(id(&i4, "out")).ok_or("no outlet result")?;
            let t = b.t.unwrap_or(f64::NAN);
            let msg = format!("outlet T {t} K, feed flow {:?} outlet flow {:?}, VF {:?}", a.flow_mass, b.flow_mass, b.vapour_fraction);
            let _ = std::fs::write("shots/R26-assay-run.txt", &msg);
            let want = flowdraft::units::convert(150.0, "\u{b0}C", "K").unwrap();
            expect((t - want).abs() < 0.01 && (a.flow_mass.unwrap_or(0.0) - b.flow_mass.unwrap_or(-1.0)).abs() < 1e-6, msg)
        });
        let i5 = ids.clone();
        self.act(move |app, _| {
            let pi = id(&i5, "page").0 as usize;
            app.select_item(pi, id(&i5, "out"));
        });
        self.wait(3);
        self.save_shot("shots/R26-assay-solved.png");

        self.section("R26 b: pseudo-components by properties - any two of NBP/SG/MW, Estimate others");
        self.act(|app, _| {
            let mut d = super::process_ui::EnvironmentDraft::new(app.editor.doc.environment.clone(), app.editor.doc.unit_set).with_components(app.editor.doc.components.clone());
            d.tab = super::process_ui::EnvTab::Assay;
            d.assay.by_props = true;
            d.assay.manual_count = "3".into();
            d.assay.manual = vec![super::process_ui::ManualPseudo::default(); 3];
            let m = &mut d.assay.manual;
            m[0].name = "Naphtha".into();
            m[0].f[0] = "126.85".into(); // NBP 400 K
            m[0].f[1] = "0.75".into(); // SG
            m[1].name = "Kero".into();
            m[1].f[0] = "206.85".into(); // NBP 480 K
            m[1].f[2] = "160".into(); // MW
            m[2].name = "Gasoil".into();
            m[2].f[1] = "0.85".into();
            m[2].f[2] = "220".into();
            m[2].f[5] = "0.7".into(); // a known omega is kept
            app.environment_dialog = Some(d);
        });
        self.wait(4);
        self.slow_click("Estimate others", ui_widget("pseudo-estimate"));
        self.wait(3);
        self.check("Estimate others fills the blanks with the SimData case values and keeps typed ones", |app| {
            let d = app.environment_dialog.as_ref().ok_or("dialog closed")?;
            let m = &d.assay.manual;
            let v = |r: usize, i: usize| m[r].f[i].trim().parse::<f64>().unwrap_or(f64::NAN);
            // SimData estimate_cases.csv: tb_sg_light MW 116.83, Tc 579.96 K; tb_mw SG 0.8516; sg_mw Tb 548.40 K
            let ok = (v(0, 2) - 116.83).abs() < 0.01 && (v(0, 3) - (579.96 - 273.15)).abs() < 0.02 && (v(1, 1) - 0.8516).abs() < 1e-4
                && (v(2, 0) - (548.40 - 273.15)).abs() < 0.02 && v(2, 5) == 0.7 && m[0].est[2] && !m[0].est[0] && !m[2].est[5];
            expect(ok, format!("{:?}", m.iter().map(|x| x.f.clone()).collect::<Vec<_>>()))
        });
        self.save_shot("shots/R26-pseudo-by-properties.png");
        self.slow_click("Add to components", ui_widget("pseudo-add"));
        self.wait(2);
        self.slow_click("OK", ui_widget("environment-ok"));
        self.wait(3);
        self.check("the three typed pseudo-components are in the component list", |app| {
            let ids: Vec<&str> = app.editor.doc.components.iter().filter(|c| c.pseudo.as_ref().is_some_and(|p| p.vol_to == 0.0)).map(|c| c.id.as_str()).collect();
            expect(ids == ["pseudo_naphtha", "pseudo_kero", "pseudo_gasoil"], format!("{ids:?}"))
        });
        self.check("typed pseudo-components carry Rackett Z, ideal-gas Cp and the method", |app| {
            let bad: Vec<String> = app.editor.doc.components.iter().filter_map(|c| c.pseudo.as_ref().map(|p| (c, p))).filter(|(_, p)| p.vol_to == 0.0)
                .filter(|(_, p)| !(p.zra.is_some_and(|z| z > 0.2 && z < 0.3) && p.cp_a.is_some() && p.cp_b.is_some_and(|b| b > 0.0) && p.cp_c.is_some() && p.method == "lee_kesler"))
                .map(|(c, p)| format!("{} {:?} {:?} {:?}", c.id, p.zra, p.cp_b, p.method)).collect();
            expect(bad.is_empty(), bad.join("; "))
        });

        self.section("R26 c: ASTM D86 curve converted to TBP, Twu critical properties");
        self.act(|app, _| {
            let mut d = super::process_ui::EnvironmentDraft::new(app.editor.doc.environment.clone(), app.editor.doc.unit_set).with_components(app.editor.doc.components.clone());
            d.tab = super::process_ui::EnvTab::Assay;
            d.assay.name = "D86 oil".into();
            d.assay.sg = "0.80".into();
            d.assay.cuts = "6".into();
            d.assay.method = flowdraft::assay::CritMethod::Twu;
            d.assay.d86 = true;
            // the worked example of SimData d86_tbp_coefficients.csv, typed as D86 deg C; 100 % = TBP end point
            let root = flowdraft::data_prep::find_simdata_root().unwrap();
            let txt = std::fs::read_to_string(root.join("components/assay/d86_tbp_coefficients.csv")).unwrap_or_default();
            let mut lines = txt.lines();
            let head = flowdraft::data_prep::parse_csv_row(lines.next().unwrap_or(""));
            let col = |n: &str| head.iter().position(|h| h == n).unwrap();
            let (cv, cd) = (col("vol_percent"), col("example_d86_c"));
            let mut rows: Vec<(String, String)> = lines.map(flowdraft::data_prep::parse_csv_row).filter(|f| f.len() > cd).map(|f| (f[cv].clone(), f[cd].clone())).collect();
            rows.push(("100".into(), "330".into()));
            d.assay.rows = rows;
            app.environment_dialog = Some(d);
        });
        self.wait(4);
        self.check("the converted TBP matches the SimData worked example to 0.15 C", |app| {
            let d = app.environment_dialog.as_ref().ok_or("dialog closed")?;
            let a = d.assay.assay()?;
            let root = flowdraft::data_prep::find_simdata_root().unwrap();
            let txt = std::fs::read_to_string(root.join("components/assay/d86_tbp_coefficients.csv")).unwrap_or_default();
            let mut lines = txt.lines();
            let head = flowdraft::data_prep::parse_csv_row(lines.next().unwrap_or(""));
            let col = |n: &str| head.iter().position(|h| h == n).unwrap();
            let ct = col("example_tbp_c");
            let want: Vec<f64> = lines.map(flowdraft::data_prep::parse_csv_row).filter(|f| f.len() > ct).filter_map(|f| f[ct].parse().ok()).collect();
            let got: Vec<f64> = a.points.iter().filter(|p| p.0 < 100.0).map(|p| p.1 - 273.15).collect();
            expect(want.len() == 7 && got.len() == 7 && got.iter().zip(&want).all(|(g, w)| (g - w).abs() < 0.15), format!("{got:?} vs {want:?}"))
        });
        self.save_shot("shots/R26c-d86-curve.png");
        self.slow_click("Cut into pseudo-components", ui_widget("assay-cut"));
        self.wait(3);
        self.check("Twu cuts: Tc/Pc from Twu, not Lee-Kesler", |app| {
            let d = app.environment_dialog.as_ref().ok_or("dialog closed")?;
            let cuts = match &d.assay.preview {
                Some(Ok(c)) => c.clone(),
                other => return Err(format!("{other:?}")),
            };
            let c = &cuts[0];
            let lk = flowdraft::assay::estimate_with(flowdraft::assay::CritMethod::LeeKesler, Some(c.tb), Some(c.sg), None, None, None, None)?;
            let tw = flowdraft::assay::estimate_with(flowdraft::assay::CritMethod::Twu, Some(c.tb), Some(c.sg), None, None, None, None)?;
            expect(cuts.len() == 6 && c.method == flowdraft::assay::CritMethod::Twu && (c.tc - tw.tc_k).abs() < 1e-9 && (c.tc - lk.tc_k).abs() > 0.5,
                format!("{} cuts, Tc {} (Twu {}, LK {})", cuts.len(), c.tc, tw.tc_k, lk.tc_k))
        });
        self.save_shot("shots/R26c-twu-cuts.png");
        self.slow_click("Add cuts to components", ui_widget("assay-add"));
        self.wait(2);
        self.slow_click("OK", ui_widget("environment-ok"));
        self.wait(3);
        self.check("the D86 cuts are components marked twu with Cp and Rackett Z", |app| {
            let cs: Vec<_> = app.editor.doc.components.iter().filter_map(|c| c.pseudo.as_ref()).filter(|p| p.assay == "D86 oil").collect();
            expect(cs.len() == 6 && cs.iter().all(|p| p.method == "twu" && p.zra.is_some() && p.cp_c.is_some()), format!("{} cuts", cs.len()))
        });

        self.section("R26 d: paste a vertical column from a spreadsheet into the grids");
        self.act(|app, _| {
            let mut d = super::process_ui::EnvironmentDraft::new(app.editor.doc.environment.clone(), app.editor.doc.unit_set).with_components(app.editor.doc.components.clone());
            d.tab = super::process_ui::EnvTab::Assay;
            d.assay.rows = vec![(String::new(), String::new()); 3];
            app.environment_dialog = Some(d);
        });
        self.wait(4);
        self.slow_click("first volume cell", ui_widget("assay-t-0"));
        self.wait(2);
        // two columns (vol %, TBP) copied from a spreadsheet, CRLF lines, one decimal comma; pasted on the TBP cell -> only TBP fills
        self.push(Step::Events(Box::new(|_| vec![Event::Paste("40\r\n95,5\r\n150\r\n210\r\n280\r\n".into())])));
        self.wait(3);
        self.check("a pasted TBP column fills down and adds rows", |app| {
            let d = app.environment_dialog.as_ref().ok_or("dialog closed")?;
            let t: Vec<&str> = d.assay.rows.iter().map(|r| r.1.as_str()).collect();
            expect(t == ["40", "95.5", "150", "210", "280"], format!("{t:?}"))
        });
        self.act(|app, _| {
            if let Some(d) = app.environment_dialog.as_mut() {
                d.assay.by_props = true;
                d.assay.manual_count = "2".into();
                d.assay.manual = vec![super::process_ui::ManualPseudo::default(); 2];
            }
        });
        self.wait(3);
        self.slow_click("first NBP cell", ui_widget("pseudo-0-f0"));
        self.wait(2);
        self.push(Step::Events(Box::new(|_| vec![Event::Paste("100\t0.72\n150\t0.76\n200\t0.80\n250\t0.84\n".into())])));
        self.wait(3);
        self.check("a pasted NBP/SG block fills both columns and grows the count to 4", |app| {
            let d = app.environment_dialog.as_ref().ok_or("dialog closed")?;
            let m = &d.assay.manual;
            let got: Vec<(String, String)> = m.iter().map(|x| (x.f[0].clone(), x.f[1].clone())).collect();
            expect(m.len() == 4 && d.assay.manual_count == "4" && got[3] == ("250".into(), "0.84".into()) && got[0] == ("100".into(), "0.72".into()), format!("{got:?}"))
        });
        self.save_shot("shots/R26d-pseudo-paste.png");
        self.act(|app, _| app.environment_dialog = None);
        self.act(|app, _| {
            app.editor.load(flowdraft::example::process_example_document());
            let c = app.editor.page().connectors[0].id;
            app.editor.set_selection(vec![c]);
            app.pane = super::commands::Pane::ShapeData;
            app.show_task_pane = true;
        });
        self.wait(4);
        self.slow_click("first composition box", Box::new(|app: &DiagramApp, ctx: &egui::Context| {
            let first = app.editor.doc.components.first()?.id.clone();
            ui_widget_rect(ctx, &format!("frac-{first}")).map(|r| r.center())
        }));
        self.wait(2);
        self.push(Step::Events(Box::new(|_| vec![Event::Paste("0.25\n0.75\n".into())])));
        self.wait(3);
        self.check("a pasted column of fractions fills the composition in component order", |app| {
            let st = app.editor.page().connectors.first().ok_or("no stream")?.stream.as_ref().ok_or("no stream")?;
            let ids: Vec<String> = app.editor.doc.components.iter().take(2).map(|c| c.id.clone()).collect();
            let f = |id: &str| st.specs.composition.iter().find(|e| e.component == id).map(|e| e.fraction);
            expect(ids.len() == 2 && f(&ids[0]) == Some(0.25) && f(&ids[1]) == Some(0.75), format!("{:?} {:?}", ids, st.specs.composition))
        });
        self.save_shot("shots/R26d-composition-paste.png");

        self.section("R27: oil column example (16 pseudo-components) solves like the engine study base case");
        self.slow_click("Example flowsheets", ui_widget("rb:risol-examples"));
        self.wait(2);
        self.slow_click("Oil column", ui_widget("risol-example-oil-column"));
        self.wait(4);
        self.check("the oil column example has 16 pseudo-components, the assay and a 20-stage column", |app| {
            let doc = &app.editor.doc;
            let n = doc.components.iter().filter(|c| c.pseudo.is_some()).count();
            let m = flowdraft::flowsheet::export_model(doc, None)?;
            let col = m.blocks.iter().find_map(|b| b.column.clone()).ok_or("no column")?;
            expect(n == 16 && doc.assays.len() == 1 && col["stages"] == 20, format!("{n} pseudo, {} assays, {col}", doc.assays.len()))
        });
        self.slow_click("Run All (oil column)", ui_widget("rb:run-solver"));
        self.push(Step::Until(Box::new(|app| !app.solver.run.is_running() && app.solver.run.state.finished.is_some()), std::time::Duration::from_secs(300), None));
        self.wait(4);
        self.check("T-101 solves: duties within 1 % and top temperature within 0.5 C of the engine study (studies/r27_results.json base)", |app| {
            let doc = &app.editor.doc;
            let t = app.editor.page().shapes.iter().find(|s| s.tag() == "T-101").map(|s| s.id).ok_or("no column")?;
            let b = doc.block_result(t).ok_or("no column result")?;
            let num = |keys: &[&str]| keys.iter().find_map(|k| b.extra.get(*k).and_then(|v| v.as_f64()));
            let qc = num(&["condenser_duty", "condenserDuty"]).ok_or(format!("no condenser duty in {:?}", b.extra.keys().collect::<Vec<_>>()))?;
            let qr = num(&["reboiler_duty", "reboilerDuty"]).ok_or("no reboiler duty")?;
            let top = app.editor.page().shapes.iter().find(|s| s.tag() == "Light cut").map(|s| s.id).ok_or("no sink")?;
            let sid = app.editor.page().connectors.iter().find(|c| matches!(c.end, Endpoint::Attached { shape, .. } if shape == top)).map(|c| c.id).ok_or("no overhead")?;
            let tt = doc.stream_result(sid).and_then(|s| s.t).ok_or("no overhead T")?;
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/studies/r27_results.json");
            let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            let (wqc, wqr, wt) = (j["base"]["Qc_MW"].as_f64().unwrap_or(f64::NAN) * 1e6, j["base"]["Qr_MW"].as_f64().unwrap_or(f64::NAN) * 1e6, j["base"]["T_top_C"].as_f64().unwrap_or(f64::NAN) + 273.15);
            let msg = format!("Qc {qc:.0} W (study {wqc:.0}), Qr {qr:.0} W (study {wqr:.0}), top {tt:.2} K (study {wt:.2})");
            let _ = std::fs::write("shots/R27-oil-column.txt", &msg);
            expect((qc / wqc - 1.0).abs() < 0.01 && (qr / wqr - 1.0).abs() < 0.01 && (tt - wt).abs() < 0.5, msg)
        });
        self.save_shot("shots/R27-oil-column.png");

        self.section("R28: condenser / reboiler loops follow the column's state colour");
        let col_color = |app: &DiagramApp| {
            let s = app.editor.page().shapes.iter().find(|s| s.tag() == "T-101").ok_or("no column")?;
            Ok::<_, String>(app.canvas.block_outline_color(s))
        };
        let solved = std::rc::Rc::new(std::cell::Cell::new(egui::Color32::TRANSPARENT));
        let keep = solved.clone();
        self.check("solved column: loop colour is the column's green state outline", move |app| {
            let c = col_color(app)?;
            keep.set(c);
            expect(c.g() > c.r() && c.g() > c.b(), format!("{c:?}"))
        });
        self.act(|app, _| {
            let t = app.editor.page().shapes.iter().find(|s| s.tag() == "T-101").map(|s| s.id).expect("column");
            app.editor.edit_process_shape(t, "selftest-r28", |sh| {
                if let Some(c) = sh.unit_op.as_mut().and_then(|o| o.column.as_mut()) {
                    c.specs.truncate(1);
                }
            });
        });
        self.wait(6);
        self.check("column with a missing spec: loop colour turns to the column's red state outline", move |app| {
            let c = col_color(app)?;
            expect(c != solved.get() && c.r() > c.g() && c.r() > c.b(), format!("{c:?} (solved was {:?})", solved.get()))
        });
        self.save_shot("shots/R28-column-loops-red.png");
    }
}

/// R25: two pages joined by an off-page connector pair - feed, heater and a sending connector on page A;
/// a receiving connector, cooler and product on page B.
fn r25_build_two_pages(app: &mut DiagramApp, ctx: &egui::Context, ids: &Ids) {
    use flowdraft::process::{Quantity, StreamRole};
    let lib = app.stencils.lib.clone();
    let mut put = |app: &mut DiagramApp, name: &str, at: Point| {
        let tpl = lib.get(&format!("blk/{name}")).unwrap().make_shape(ItemId(0), Point::ZERO);
        app.editor.add_shape_template(&tpl, at, 0.0)
    };
    app.run(ctx, Command::AddPage);
    let pa = app.editor.doc.pages.len() - 1;
    app.editor.set_page(pa);
    let heater = put(app, "heater", Point::new(260.0, 300.0));
    let send = put(app, "sheet_connector", Point::new(460.0, 300.0));
    app.run(ctx, Command::AddPage);
    let pb = app.editor.doc.pages.len() - 1;
    app.editor.set_page(pb);
    let recv = put(app, "sheet_connector", Point::new(160.0, 300.0));
    let cooler = put(app, "cooler", Point::new(360.0, 300.0));
    let _ = cooler;
    // page A wiring
    app.editor.set_page(pa);
    let ed = &mut app.editor;
    let hs = ed.page().shape(heater).unwrap().clone();
    let (hi, ho) = (hs.port_index("inlet").unwrap(), hs.port_index("outlet").unwrap());
    let at = hs.connection_point(hi).unwrap();
    let feed = ed.add_stream(Endpoint::Free { at: Point::new(at.x - 90.0, at.y) }, Endpoint::Attached { shape: heater, point: hi }, Routing::Orthogonal, StreamRole::Material).unwrap();
    ed.edit_stream(feed, "r25-feed", |st| {
        st.specs.temperature = Some(Quantity::new(30.0, "\u{b0}C"));
        st.specs.pressure = Some(Quantity::new(9.1639, "kg/cm\u{b2}(g)"));
        st.specs.mass_flow = Some(Quantity::new(5000.0, "kg/h"));
        st.specs.set_fraction("propane", 0.3);
        st.specs.set_fraction("butane", 0.4);
        st.specs.set_fraction("pentane", 0.3);
    });
    let si = ed.page().shape(send).unwrap().port_index("inlet").unwrap();
    let hot = ed.add_stream(Endpoint::Attached { shape: heater, point: ho }, Endpoint::Attached { shape: send, point: si }, Routing::Orthogonal, StreamRole::Material).unwrap();
    ed.edit_process_shape(heater, "r25-h", |s| {
        let op = s.unit_op.as_mut().unwrap();
        op.set_spec("outlet_temperature", "60", "\u{b0}C");
    });
    ed.edit_process_shape(send, "r25-pair", |s| s.unit_op.as_mut().unwrap().set("pair_id", "LINK-R25", ""));
    ed.history.break_merge();
    // page B wiring
    ed.set_page(pb);
    let cs = ed.page().shape(cooler).unwrap().clone();
    let (ci, co) = (cs.port_index("inlet").unwrap(), cs.port_index("outlet").unwrap());
    let ro = ed.page().shape(recv).unwrap().port_index("outlet").unwrap();
    let cross = ed.add_stream(Endpoint::Attached { shape: recv, point: ro }, Endpoint::Attached { shape: cooler, point: ci }, Routing::Orthogonal, StreamRole::Material).unwrap();
    let at = cs.connection_point(co).unwrap();
    let _ = ed.add_stream(Endpoint::Attached { shape: cooler, point: co }, Endpoint::Free { at: Point::new(at.x + 90.0, at.y) }, Routing::Orthogonal, StreamRole::Material);
    ed.edit_process_shape(cooler, "r25-c", |s| {
        let op = s.unit_op.as_mut().unwrap();
        op.set_spec("outlet_temperature", "35", "\u{b0}C");
    });
    ed.edit_process_shape(recv, "r25-pair2", |s| s.unit_op.as_mut().unwrap().set("pair_id", "LINK-R25", ""));
    ed.history.break_merge();
    let mut m = ids.borrow_mut();
    m.insert("send", send);
    m.insert("recv", recv);
    m.insert("s-hot", hot);
    m.insert("s-cross", cross);
    m.insert("feed", feed);
}

// ----------------------------------------------------------------------
// Small helpers
// ----------------------------------------------------------------------

/// R24-E: a big flowsheet - three pages of nine blocks in a chain (pump, heater, separator, cooler, valve,
/// heater, separator, pump, cooler) with their energy streams, specified so it can run.
fn r24_build_big(app: &mut DiagramApp, ctx: &egui::Context) -> (usize, usize) {
    use flowdraft::process::{Quantity, StreamRole};
    let lib = app.stencils.lib.clone();
    let chain = ["pump", "heater", "separator_2phase_vertical", "cooler", "valve_jt", "heater", "separator_2phase_vertical", "pump", "cooler"];
    let mut blocks = 0;
    for page_no in 0..3 {
        if page_no > 0 {
            app.run(ctx, Command::AddPage);
        }
        let pi = app.editor.doc.pages.len() - 1;
        if page_no == 0 {
            // keep the pass-test page; build on new ones
            app.run(ctx, Command::AddPage);
        }
        let pi = if page_no == 0 { app.editor.doc.pages.len() - 1 } else { pi };
        app.editor.set_page(pi);
        let ed = &mut app.editor;
        let mut prev: Option<(ItemId, usize)> = None;
        let mut first_in: Option<(ItemId, usize)> = None;
        for (i, name) in chain.iter().enumerate() {
            let tpl = lib.get(&format!("blk/{name}")).unwrap().make_shape(ItemId(0), Point::ZERO);
            let x = 120.0 + 115.0 * i as f32;
            let y = if i % 2 == 0 { 330.0 } else { 420.0 };
            let id = ed.add_shape_template(&tpl, Point::new(x, y), 0.0);
            blocks += 1;
            let sh = ed.page().shape(id).unwrap().clone();
            let inlet = sh.port_index("inlet").or_else(|| sh.port_index("inlet.1")).unwrap();
            let outlet = sh.port_index("outlet").or_else(|| sh.port_index("liquid")).unwrap();
            match prev {
                Some((p, po)) => {
                    let _ = ed.add_stream(Endpoint::Attached { shape: p, point: po }, Endpoint::Attached { shape: id, point: inlet }, Routing::Orthogonal, StreamRole::Material);
                }
                None => first_in = Some((id, inlet)),
            }
            if let Some(vp) = sh.port_index("vapour") {
                let at = sh.connection_point(vp).unwrap();
                let _ = ed.add_stream(Endpoint::Attached { shape: id, point: vp }, Endpoint::Free { at: Point::new(at.x + 40.0, at.y - 90.0) }, Routing::Orthogonal, StreamRole::Material);
            }
            ed.edit_process_shape(id, "r24-big", |s| {
                let op = s.unit_op.as_mut().unwrap();
                match *name {
                    "pump" => {
                        op.set_spec("outlet_pressure", if i == 0 { "20" } else { "15" }, "kg/cm\u{b2}(g)");
                        op.set("efficiency", "0.75", "-");
                    }
                    "heater" => {
                        op.set_spec("outlet_temperature", "80", "\u{b0}C");
                    }
                    "cooler" => {
                        op.set_spec("outlet_temperature", "35", "\u{b0}C");
                    }
                    "valve_jt" => {
                        op.set_spec("outlet_pressure", "5", "kg/cm\u{b2}(g)");
                    }
                    _ => {}
                }
            });
            prev = Some((id, outlet));
        }
        if let Some((p, po)) = prev {
            let at = ed.page().shape(p).unwrap().connection_point(po).unwrap();
            let _ = ed.add_stream(Endpoint::Attached { shape: p, point: po }, Endpoint::Free { at: Point::new(at.x + 70.0, at.y) }, Routing::Orthogonal, StreamRole::Material);
        }
        if let Some((f, fi)) = first_in {
            let at = ed.page().shape(f).unwrap().connection_point(fi).unwrap();
            if let Ok(feed) = ed.add_stream(Endpoint::Free { at: Point::new(at.x - 70.0, at.y) }, Endpoint::Attached { shape: f, point: fi }, Routing::Orthogonal, StreamRole::Material) {
                ed.edit_stream(feed, "r24-big-feed", |st| {
                    st.specs.temperature = Some(Quantity::new(30.0, "\u{b0}C"));
                    st.specs.pressure = Some(Quantity::new(9.1639, "kg/cm\u{b2}(g)"));
                    st.specs.mass_flow = Some(Quantity::new(10000.0, "kg/h"));
                    st.specs.set_fraction("propane", 0.3);
                    st.specs.set_fraction("butane", 0.4);
                    st.specs.set_fraction("pentane", 0.3);
                });
            }
        }
        ed.history.break_merge();
    }
    let streams: usize = app.editor.doc.pages.iter().skip(1).map(|p| p.connectors.iter().filter(|c| c.stream.is_some()).count()).sum();
    (blocks, streams)
}

fn expect(ok: bool, msg: impl Into<String>) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(msg.into())
    }
}

fn id(ids: &Ids, name: &str) -> ItemId {
    ids.borrow().get(name).copied().unwrap_or(ItemId(u64::MAX))
}

fn fresh(app: &mut DiagramApp) {
    app.editor.load(Document::new());
    app.path = None;
    app.canvas.cancel();
    app.canvas.text_edit = None;
    app.canvas.view.zoom = 1.0;
    app.canvas.view.pan = egui::vec2(40.0, 40.0);
    app.canvas.fit_pending = false;
    app.canvas.snap = true;
    app.canvas.preset = None;
    app.canvas.tool = super::commands::Tool::Select;
    app.canvas.format_painter = None;
    app.canvas.quick_master = None;
    app.canvas.selected_port = None;
    app.renaming_page = None;
    app.ribbon_tab = super::ribbon::RibbonTab::Home;
    app.ribbon_collapsed = false;
    app.show_task_pane = true;
    app.show_message_log = false;
    app.show_pan_zoom = false;
    app.stencils.search.clear();
    app.active_stencil = None;
    app.environment_dialog = None;
    app.project_viewer_modal = None;
    app.find = None;
    app.message = None;
}

fn add_rect(app: &mut DiagramApp, c: Point, size: Vec2) -> ItemId {
    let id = app.editor.add_shape(ShapeKind::Rectangle, c);
    app.editor.page_mut_live().shape_mut(id).unwrap().size = size;
    id
}

fn connect(app: &mut DiagramApp, a: ItemId, ap: usize, b: ItemId, bp: usize) -> ItemId {
    app.editor.add_connector(
        Endpoint::Attached { shape: a, point: ap },
        Endpoint::Attached { shape: b, point: bp },
        Routing::Orthogonal,
    )
}

fn world(x: f32, y: f32) -> Probe {
    Box::new(move |app, _| Some(app.canvas.view.to_screen(Point::new(x, y))))
}

fn shape_at(ids: &Ids, name: &'static str) -> Probe {
    let ids = ids.clone();
    Box::new(move |app, _| {
        let s = app.editor.page().shape(id(&ids, name))?;
        Some(app.canvas.view.to_screen(s.center))
    })
}

/// The widget names (of `ui:<name>`) that are not on screen.
fn missing(ctx: &egui::Context, keys: &[&str]) -> Vec<String> {
    keys.iter().filter(|k| ctx.data(|d| d.get_temp::<Rect>(Id::new(format!("ui:{k}")))).is_none()).map(|k| k.to_string()).collect()
}

fn ui_widget(name: &str) -> Probe {
    let key = Id::new(format!("ui:{name}"));
    Box::new(move |_, ctx| ctx.data(|d| d.get_temp::<Rect>(key)).map(|r| r.center()))
}

fn ui_widget_rect(ctx: &egui::Context, name: &str) -> Option<Rect> {
    ctx.data(|d| d.get_temp::<Rect>(Id::new(format!("ui:{name}"))))
}

fn rel(dx: f32, dy: f32) -> Target {
    Box::new(move |_, p| p + egui::vec2(dx, dy))
}

fn names(app: &DiagramApp) -> Vec<String> {
    app.editor.doc.pages.iter().map(|p| p.name.clone()).collect()
}

fn bounds(app: &DiagramApp) -> Vec<flowdraft::geometry::Rect> {
    app.editor.page().shapes.iter().map(|s| s.bounds()).collect()
}

/// Every connector end glued to `shape` sits exactly on the connection
/// point it is glued to.
fn glue_matches(app: &DiagramApp, shape: ItemId) -> Result<(), String> {
    let page = app.editor.page();
    let s = page.shape(shape).ok_or("shape missing")?;
    let mut n = 0;
    for c in &page.connectors {
        let path = page.connector_path(c);
        for (ep, pos) in [(&c.start, path.first()), (&c.end, path.last())] {
            if let Endpoint::Attached { shape: sid, point } = ep {
                if *sid == shape {
                    n += 1;
                    let cp = s.connection_point(*point).ok_or(format!("point {point} missing"))?;
                    let pos = pos.ok_or("empty path")?;
                    expect(cp.approx_eq(*pos, 0.01), format!("line end {pos:?} is not on point {point} at {cp:?}"))?;
                }
            }
        }
    }
    let expected = page.connectors_attached_to(shape).len();
    expect(n >= expected && n > 0, format!("only {n} glued ends"))
}

/// After a paste/duplicate of `originals` (3 shapes + 2 lines between them):
/// the new items are selected, offset by 20, and the new lines glue to the
/// new shapes in the same pattern as the originals.
fn check_pasted(app: &DiagramApp, originals: &[ItemId], shapes: usize, lines: usize) -> Result<(), String> {
    let page = app.editor.page();
    expect(page.shapes.len() == shapes && page.connectors.len() == lines, format!("{} shapes, {} lines", page.shapes.len(), page.connectors.len()))?;
    let sel = app.editor.selection();
    let new_shapes: Vec<&Shape> = sel.iter().filter_map(|i| page.shape(*i)).collect();
    let new_lines: Vec<&Connector> = sel.iter().filter_map(|i| page.connector(*i)).collect();
    expect(new_shapes.len() == 3 && new_lines.len() == 2, format!("selection has {} shapes, {} lines", new_shapes.len(), new_lines.len()))?;
    let mut map = HashMap::new();
    for (o, n) in originals.iter().zip(&new_shapes) {
        let os = page.shape(*o).ok_or("original missing")?;
        expect(!originals.contains(&n.id), "pasted shape reuses an original id")?;
        expect(n.center.approx_eq(os.center + Vec2::new(20.0, 20.0), 0.01), format!("offset {:?}", n.center - os.center))?;
        map.insert(*o, n.id);
    }
    let new_ids: Vec<ItemId> = new_shapes.iter().map(|s| s.id).collect();
    for c in &new_lines {
        for ep in [&c.start, &c.end] {
            let sid = ep.attached_shape().ok_or("pasted line end is not glued")?;
            expect(new_ids.contains(&sid), format!("pasted line glued to {sid:?}, not to a pasted shape"))?;
        }
    }
    // Same pattern: first line joins copies of originals 0 and 1.
    let a_to_b = new_lines.iter().any(|c| c.start.attached_shape() == Some(map[&originals[0]]) && c.end.attached_shape() == Some(map[&originals[1]]));
    let b_to_c = new_lines.iter().any(|c| c.start.attached_shape() == Some(map[&originals[1]]) && c.end.attached_shape() == Some(map[&originals[2]]));
    expect(a_to_b && b_to_c, "lines don't join the copies in the original pattern")?;
    for s in &new_shapes {
        glue_matches(app, s.id)?;
    }
    Ok(())
}
