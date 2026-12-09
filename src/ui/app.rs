//! The application window: title strip, ribbon, panes, status bar,
//! shortcuts and file handling.

use super::backstage::Backstage;
use super::canvas::{Canvas, Interaction};
use super::icons::{self, Icon, INK};
use super::looks::{target_of, StylePreview, Target};
use super::commands::{Command, Pane, Tool};
use super::panes::{FindState, PrintState};
use super::panels;
use super::ribbon::RibbonTab;
use super::rulers;
use super::selftest::{self, SelfTest};
use super::stencils::Stencils;
use flowdraft::stencil::StencilLibrary;
use super::theme::{self, ACCENT, CAPTION, HAIRLINE};
use eframe::egui::{self, Color32, Event, Key, KeyboardShortcut, Modifiers, RichText, ViewportCommand};
use flowdraft::editor::{Align, Axis, Clipboard};
use flowdraft::geometry::Vec2;
use flowdraft::model::{ItemId, LineJumps, PageSetup, Routing, ShapeKind};
use flowdraft::{example, export, io, Document, Editor};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pending {
    New,
    Open,
    OpenRecent(usize),
    OpenExample,
    OpenRisolExample(example::RisolExample),
    Exit,
}

#[derive(Default)]
pub(super) struct DataPrepUiState {
    pub(super) report: Option<flowdraft::data_prep::DataPrepReport>,
    pub(super) error: Option<String>,
    /// (method_id, method_name, source_csv, validation_result) awaiting user confirmation.
    pub(super) pending_import: Option<(String, String, PathBuf, flowdraft::data_prep::ValidateResult)>,
    pub(super) import_errors: Vec<String>,
}

struct Screenshot {
    path: PathBuf,
    frames: u32,
    requested: bool,
}

pub struct DiagramApp {
    pub(super) editor: Editor,
    pub(super) canvas: Canvas,
    pub(super) stencils: Stencils,
    pub(super) path: Option<PathBuf>,
    pub(super) status: String,
    pending: Option<Pending>,
    pub(super) message: Option<(String, String)>,
    pub(super) renaming_page: Option<(usize, String)>,
    /// Which ribbon tab is open, and whether the ribbon is collapsed.
    pub(super) ribbon_tab: RibbonTab,
    pub(super) ribbon_collapsed: bool,
    /// RiSol mode (`--risol`): the RiSol name, icon and Process tab first.
    pub(super) risol: bool,
    /// RiSol colour logo for the title strip (RiSol mode only).
    pub(super) risol_logo: Option<egui::TextureHandle>,
    /// SimData data-prep pane state (D1).
    pub(super) data_prep: DataPrepUiState,
    /// A collapsed ribbon shown temporarily after clicking a tab.
    pub(super) ribbon_peek: bool,
    /// KeyTip badges shown (Alt pressed and released).
    pub(super) keytips: bool,
    alt_armed: bool,
    alt_prev: bool,
    /// Design tab: chosen theme and variant (for the galleries).
    pub(super) theme_index: usize,
    pub(super) theme_variant: usize,
    /// View > Presentation Mode: only the page.
    pub(super) presentation: bool,
    /// Touch/Mouse mode (Quick Access Toolbar).
    pub(super) touch: bool,
    /// Quick Access Toolbar items shown: Save, Undo, Redo, Touch.
    pub(super) qat_items: [bool; 4],
    /// Tell Me box text, and whether the pointer is over its results.
    pub(super) tell_me: String,
    pub(super) tell_me_hover: bool,
    /// FILE backstage page, when open.
    pub(super) backstage: Option<Backstage>,
    /// Shapes window minimised to its icon rail; active stencil (None =
    /// Quick Shapes); height of the stencil title bar stack.
    pub(super) shapes_minimised: bool,
    pub(super) active_stencil: Option<String>,
    pub(super) stencil_split: f32,
    /// Right pane pinned open (unpinned = a thin strip at the edge).
    pub(super) pane_pinned: bool,
    /// Ruler & Grid dialog open.
    pub(super) ruler_grid_dialog: bool,
    /// Status text shown as a toast, and when it changed.
    toast: Option<(String, std::time::Instant)>,
    last_status: String,
    /// Rulers along the top and left of the page.
    pub(super) show_rulers: bool,
    /// Page Setup dialog: a working copy applied with OK.
    pub(super) setup_dialog: Option<PageSetup>,
    /// Docked task pane on the right and which tab it shows.
    pub(super) pane: Pane,
    pub(super) show_task_pane: bool,
    /// Bottom-docked Message Log panel (moved below canvas).
    pub(super) show_message_log: bool,
    /// Shapes window (left): shown, and list view (icon + full name).
    pub(super) show_shapes: bool,
    pub(super) shapes_list: bool,
    pub(super) show_pan_zoom: bool,
    /// R25: Stream Table shown in its own scrollable window.
    pub(super) stream_table_win: Option<flowdraft::model::ItemId>,
    pub(super) find: Option<FindState>,
    pub(super) print: Option<PrintState>,
    /// Pin position chosen in the Size & Position pane.
    pub(super) pin: usize,
    /// New Shape Data property name being typed.
    pub(super) new_field: String,
    allow_close: bool,
    pub(super) last_title: String,
    /// Text we last put on the system clipboard (to cascade repeated pastes).
    pub(super) last_clip_text: Option<String>,
    /// Width, height and angle shown in the status bar (for the self-test).
    pub(super) status_wh: Option<(f32, f32, f32)>,
    /// Tool calls arriving on the control channel (`--control PORT`), and the
    /// folder those calls may read and write below.
    control_rx: Option<std::sync::mpsc::Receiver<(String, std::sync::mpsc::Sender<String>)>>,
    control_allow: Option<PathBuf>,
    /// The port the control channel is listening on, once started.
    pub(super) control_port: Option<u16>,
    /// Flowsheet check: the issues of the last check, and whether one ran.
    pub(super) issues: Vec<flowdraft::check::Issue>,
    pub(super) checked: bool,
    /// Shell command that runs the external solver (Process > Solver settings).
    /// The solver command and the engine run (its message log, the running block).
    pub(super) solver: flowdraft::solver_run::SolverSetup,
    pub(super) solver_dialog: Option<super::process_ui::SolverDraft>,
    pub(super) environment_dialog: Option<super::process_ui::EnvironmentDraft>,
    pub(super) column_specs_dialog: Option<ItemId>,
    pub(super) column_plots_dialog: Option<(ItemId, u8)>,
    pub(super) reaction_editor_dialog: Option<super::process_ui::ReactionEditorState>,
    pub(super) reactor_profile_dialog: Option<(ItemId, u8)>,
    pub(super) stream_analysis_dialog: Option<super::process_ui::StreamAnalysisState>,
    pub(super) scenario_dialog: Option<super::process_ui::ScenarioState>,
    pub(super) optimiser_dialog: Option<super::process_ui::OptimiserState>,
    pub(super) report_dialog: Option<super::process_ui::ReportState>,
    pub(super) project_options_dialog: Option<super::process_ui::ProjectOptionsDraft>,
    pub(super) project_viewer_modal: Option<u8>,
    pub(super) pv_rect: Option<[f32; 4]>,
    /// R25: the Project Viewer's own OS window (desktop position and size), and whether it is docked inside instead.
    pub(super) pv_window: Option<[f32; 4]>,
    pub(super) pv_docked: bool,
    pub(super) pv_just_opened: bool,
    /// R30: the item the Project Viewer shows when nothing on the canvas is selected (it never selects on the canvas by itself).
    pub(super) pv_item: Option<ItemId>,
    pub(super) pv_show_all_phases: bool,
    pub(super) pv_tree_special: Option<u8>,
    pub(super) help_dialog: Option<(String, String)>,
    pub(super) pending_shot: Option<(PathBuf, bool)>,
    pub(super) recent_files: Vec<PathBuf>,
    prev_selection: Vec<ItemId>,
    pub(super) report_header: flowdraft::reports::ReportHeader,
    pub(super) color_scheme: flowdraft::blocklook::ColorScheme,
    pub(super) show_moniker_bar: bool,
    pub(super) moniker_input: String,
    /// A `run_solver` tool call from the control channel waits here for the run to end: (reply channel, request id).
    /// The connection test of the Solver dialog: the answer being waited for, and the last answer.
    pub(super) connection_rx: Option<std::sync::mpsc::Receiver<flowdraft::solver_run::ConnectionInfo>>,
    pub(super) connection: Option<flowdraft::solver_run::ConnectionInfo>,
    pub(super) pending_run_reply: Option<(std::sync::mpsc::Sender<String>, serde_json::Value)>,
    pub(super) new_param: String,
    /// The gallery preview shown during the last frame (for the self-test).
    pub(super) last_preview: Option<StylePreview>,
    screenshot: Option<Screenshot>,
    selftest: Option<SelfTest>,
}

const APP_NAME: &str = "FlowDraft";

impl DiagramApp {
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>, open: Option<PathBuf>, control: Option<(u16, Option<PathBuf>)>) -> Self {
        theme::apply(&cc.egui_ctx);
        let stencils = Stencils::load(StencilLibrary::find_default_dir());
        let mut app = Self {
            editor: Editor::new(example::example_document_with(&stencils.lib)),
            stencils,
            canvas: Canvas::default(),
            path: None,
            status: "Ready. Drag shapes from the left onto the page.".into(),
            pending: None,
            message: None,
            renaming_page: None,
            ribbon_tab: RibbonTab::Home,
            ribbon_collapsed: false,
            risol: false,
            risol_logo: None,
            data_prep: DataPrepUiState::default(),
            ribbon_peek: false,
            keytips: false,
            alt_armed: false,
            alt_prev: false,
            theme_index: 0,
            theme_variant: 0,
            presentation: false,
            touch: false,
            qat_items: [true; 4],
            tell_me: String::new(),
            tell_me_hover: false,
            backstage: None,
            shapes_minimised: false,
            active_stencil: None,
            stencil_split: 140.0,
            pane_pinned: true,
            ruler_grid_dialog: false,
            toast: None,
            last_status: String::new(),
            show_rulers: true,
            setup_dialog: None,
            pane: Pane::Format,
            show_task_pane: true,
            show_message_log: false,
            show_shapes: true,
            shapes_list: true,
            show_pan_zoom: false,
            stream_table_win: None,
            find: None,
            print: None,
            pin: 0,
            new_field: String::new(),
            allow_close: false,
            last_title: String::new(),
            last_clip_text: None,
            status_wh: None,
            last_preview: None,
            control_rx: None,
            control_allow: None,
            control_port: None,
            issues: Vec::new(),
            checked: false,
            solver: Default::default(),
            solver_dialog: None,
            environment_dialog: None,
            column_specs_dialog: None,
            column_plots_dialog: None,
            reaction_editor_dialog: None,
            reactor_profile_dialog: None,
            stream_analysis_dialog: None,
            scenario_dialog: None,
            optimiser_dialog: None,
            report_dialog: None,
            project_options_dialog: None,
            project_viewer_modal: None,
            pv_rect: None,
            pv_window: None,
            pv_docked: false,
            pv_just_opened: false,
            pv_item: None,
            pv_show_all_phases: false,
            pv_tree_special: None,
            help_dialog: None,
            pending_shot: None,
            recent_files: Vec::new(),
            prev_selection: Vec::new(),
            report_header: flowdraft::reports::ReportHeader::default(),
            color_scheme: flowdraft::blocklook::ColorScheme::Standard,
            show_moniker_bar: false,
            moniker_input: String::new(),
            pending_run_reply: None,
            connection_rx: None,
            connection: None,
            new_param: String::new(),
            selftest: screenshot.as_ref().filter(|_| selftest::enabled()).map(|p| SelfTest::new(p)),
            screenshot: screenshot.map(|path| Screenshot { path, frames: 0, requested: false }),
        };
        if let Some(p) = open {
            app.open_path(p);
        }
        if let Some((port, allow)) = control {
            app.start_control(&cc.egui_ctx, port, allow);
        }
        app.last_status = app.status.clone();
        if !selftest::enabled() {
            app.load_settings();
            // RiSol is the default engine: its launcher, found next to the program or in the folders above it.
            if app.solver.command.trim().is_empty() {
                app.solver.command = flowdraft::solver_run::default_command();
            }
        }
        if let Ok(which) = std::env::var("FLOWDRAFT_RISOL") {
            app.risol_demo(&which);
        }
        if std::env::var("FLOWDRAFT_PFD").is_ok_and(|v| v == "1") {
            app.pfd_demo();
        }
        if std::env::var("FLOWDRAFT_LOOK").is_ok_and(|v| v == "1") {
            app.look_demo();
        }
        app
    }

    /// The state used for the look screenshot (`FLOWDRAFT_LOOK=1`): the
    /// example at 100 % zoom with one shape selected, one guide and two
    /// stencils open. Nothing is saved.
    fn look_demo(&mut self) {
        self.canvas.fit_pending = false;
        self.canvas.view.zoom = 1.0;
        self.canvas.view.pan = egui::vec2(30.0, 24.0);
        let page = self.editor.page();
        if let Some(s) = page.shapes.iter().find(|s| matches!(s.kind, ShapeKind::Rectangle | ShapeKind::RoundedRectangle)) {
            let id = s.id;
            let x = s.center.x + s.size.x * 0.5 + 40.0;
            self.editor.set_selection(vec![id]);
            self.editor.page_mut_live().guides.push(flowdraft::model::Guide { vertical: true, pos: x.round() });
        }
        self.editor.dirty = false;
        self.active_stencil = self.stencils.lib.categories().first().map(|c| c.to_string());
    }

    /// Listen for tool calls on 127.0.0.1:`port`; they run on the window's own
    /// document (so every call is an undo step) during `update`.
    pub(super) fn start_control(&mut self, ctx: &egui::Context, port: u16, allow: Option<PathBuf>) {
        use std::sync::{mpsc, Arc, Mutex};
        let listener = match flowdraft::control::bind(port) {
            Ok(l) => l,
            Err(e) => {
                self.status = format!("Could not listen on port {port}: {e}");
                eprintln!("{}", self.status);
                return;
            }
        };
        let (tx, rx) = mpsc::channel::<(String, mpsc::Sender<String>)>();
        let tx = Mutex::new(tx);
        let ctx = ctx.clone();
        let handler: Arc<dyn Fn(String) -> String + Send + Sync> = Arc::new(move |line| {
            let fail = |m: &str| serde_json::json!({ "id": null, "ok": false, "error": m }).to_string();
            let (reply_tx, reply_rx) = mpsc::channel();
            let sent = tx.lock().map(|t| t.send((line, reply_tx)).is_ok()).unwrap_or(false);
            if !sent {
                return fail("The FlowDraft window has closed.");
            }
            ctx.request_repaint();
            reply_rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap_or_else(|_| fail("The FlowDraft window did not answer in time."))
        });
        self.control_port = listener.local_addr().ok().map(|a| a.port());
        flowdraft::control::serve_tcp(listener, handler);
        self.control_rx = Some(rx);
        self.control_allow = allow;
        self.status = format!("Listening for tool calls on 127.0.0.1:{}.", self.control_port.unwrap_or(port));
    }

    /// Run the tool calls that arrived since the last frame.
    fn poll_control(&mut self) {
        let Some(rx) = &self.control_rx else { return };
        let jobs: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        for (line, reply) in jobs {
            // `run_solver` takes as long as the engine does: the window keeps drawing and the reply is sent when the run ends
            let req: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
            if req.get("tool").and_then(|t| t.as_str()) == Some("run_solver") {
                let id = req.get("id").cloned().unwrap_or(serde_json::Value::Null);
                let args = req.get("arguments").cloned().unwrap_or_else(|| serde_json::json!({}));
                let mut replaced = false;
                let started = if self.pending_run_reply.is_some() || self.solver.run.is_running() {
                    Err("A solver run is already in progress.".to_string())
                } else {
                    let mut cx = flowdraft::tools::ToolContext {
                        editor: &mut self.editor,
                        lib: &self.stencils.lib,
                        path: &mut self.path,
                        allow: self.control_allow.as_deref(),
                        replaced: &mut replaced,
                        solver: &mut self.solver,
                    };
                    flowdraft::tools::start_run(&mut cx, &args)
                };
                match started {
                    Ok(()) => {
                        self.show_message_log = true;
                        self.status = "Agent: run_solver".into();
                        self.pending_run_reply = Some((reply, id));
                    }
                    Err(e) => {
                        let _ = reply.send(serde_json::json!({ "id": id, "ok": false, "error": e }).to_string());
                    }
                }
                continue;
            }
            let mut replaced = false;
            let mut tool = String::new();
            let out = {
                let mut cx = flowdraft::tools::ToolContext {
                    editor: &mut self.editor,
                    lib: &self.stencils.lib,
                    path: &mut self.path,
                    allow: self.control_allow.as_deref(),
                    replaced: &mut replaced,
                    solver: &mut self.solver,
                };
                flowdraft::control::handle_line(
                    &mut |t, a| {
                        tool = t.to_string();
                        flowdraft::tools::call_tool(&mut cx, t, &a)
                    },
                    &line,
                )
            };
            if replaced {
                self.reset_view_state();
            }
            if !tool.is_empty() {
                self.status = format!("Agent: {tool}");
            }
            let _ = reply.send(out);
        }
    }

    fn settings_path() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("FlowDraft").join("settings.json"))
    }

    /// Settings kept between sessions: the solver command, recent files, and viewer layout.
    fn load_settings(&mut self) {
        let Some(text) = Self::settings_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return };
        if let Some(c) = v.get("solver_command").and_then(|c| c.as_str()) {
            self.solver.command = c.to_string();
        }
        if let Some(arr) = v.get("recent_files").and_then(|r| r.as_array()) {
            self.recent_files = arr
                .iter()
                .filter_map(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .take(8)
                .collect();
        }
        if let Some(arr) = v.get("project_viewer_rect").and_then(|r| r.as_array()) {
            if arr.len() == 4 {
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    arr[0].as_f64(),
                    arr[1].as_f64(),
                    arr[2].as_f64(),
                    arr[3].as_f64(),
                ) {
                    if w >= 400.0 && h >= 280.0 {
                        self.pv_rect = Some([x as f32, y as f32, w as f32, h as f32]);
                    }
                }
            }
        }
        if let Some(arr) = v.get("project_viewer_window").and_then(|r| r.as_array()) {
            let f: Vec<f32> = arr.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect();
            if f.len() == 4 && f[2] >= 400.0 && f[3] >= 200.0 {
                self.pv_window = Some([f[0], f[1], f[2], f[3]]);
            }
        }
        if let Some(b) = v.get("project_viewer_docked").and_then(|x| x.as_bool()) {
            self.pv_docked = b;
        }
        if let Some(b) = v.get("pv_show_all_phases").and_then(|x| x.as_bool()) {
            self.pv_show_all_phases = b;
        }
    }

    pub(super) fn save_settings(&self) {
        if selftest::enabled() {
            return;
        }
        if let Some(p) = Self::settings_path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let recent: Vec<String> = self.recent_files.iter().map(|r| r.display().to_string()).collect();
            let mut v = serde_json::json!({
                "solver_command": self.solver.command,
                "recent_files": recent,
                "pv_show_all_phases": self.pv_show_all_phases,
            });
            if let Some([x, y, w, h]) = self.pv_rect {
                v["project_viewer_rect"] = serde_json::json!([x, y, w, h]);
            }
            if let Some([x, y, w, h]) = self.pv_window {
                v["project_viewer_window"] = serde_json::json!([x, y, w, h]);
            }
            v["project_viewer_docked"] = serde_json::json!(self.pv_docked);
            let _ = std::fs::write(p, serde_json::to_string_pretty(&v).unwrap_or_default());
        }
    }

    fn record_recent(&mut self, p: &std::path::Path) {
        self.recent_files.retain(|existing| existing != p);
        self.recent_files.insert(0, p.to_path_buf());
        self.recent_files.truncate(8);
        self.save_settings();
    }

    /// The state used for the PFD screenshot (`FLOWDRAFT_PFD=1`): the worked
    /// process example with a made-up set of simulator results, a stream
    /// table, one block selected and the Flowsheet pane open.
    fn pfd_demo(&mut self) {
        use flowdraft::flowsheet::{id_text, BlockResult, ResultsFile, StreamResult};
        self.editor.load(example::example_document_with(&self.stencils.lib));
        self.editor.set_page(2);
        self.path = None;
        let ids: Vec<ItemId> = self.editor.page().connectors.iter().map(|c| c.id).collect();
        let heater = self.editor.page().shapes.iter().find(|s| s.tag() == "E-101").map(|s| s.id);
        let pump = self.editor.page().shapes.iter().find(|s| s.tag() == "P-101").map(|s| s.id);
        let mut r = ResultsFile::new(flowdraft::flowsheet::ResultStatus::Converged);
        let rows = [(298.15, 101_325.0, 0.2778, 10.51, 0.0), (298.2, 601_325.0, 0.2778, 10.51, 0.0), (353.15, 581_325.0, 0.2778, 10.51, 0.0), (351.0, 150_000.0, 0.08, 2.6, 1.0), (351.0, 150_000.0, 0.1978, 7.91, 0.0)];
        for (id, (t, p, m, n, vf)) in ids.iter().zip(rows) {
            let mut sr = StreamResult { t: Some(t), p: Some(p), flow_mass: Some(m), flow_molar: Some(n), vapour_fraction: Some(vf), ..Default::default() };
            sr.composition.insert("water".into(), 0.7);
            sr.composition.insert("ethanol".into(), 0.3);
            r.streams.insert(id_text(*id), sr);
        }
        if let Some(h) = heater {
            r.blocks.insert(id_text(h), BlockResult { duty: Some(57_400.0), status: Some("ok".into()), ..Default::default() });
        }
        if let Some(p) = pump {
            r.blocks.insert(id_text(p), BlockResult { power: Some(220.0), status: Some("warning: low flow".into()), ..Default::default() });
        }
        self.editor.apply_results(&r);
        self.editor.add_stream_table(flowdraft::geometry::Point::new(400.0, 400.0));
        if let Some(t) = self.editor.page().shapes.iter().find(|s| s.kind == ShapeKind::StreamTable).map(|s| s.id) {
            let table = flowdraft::flowsheet::stream_table(&self.editor.doc);
            let size = flowdraft::geometry::Vec2::new(120.0 + 64.0 * table.columns.len() as f32, 18.0 * (table.rows.len() + 1) as f32);
            let c = flowdraft::geometry::Point::new(330.0, 570.0);
            self.editor.set_geometry_live(t, c, size, 0.0);
        }
        self.editor.history.clear();
        self.editor.dirty = false;
        if let Some(h) = heater {
            self.editor.set_selection(vec![h]);
        }
        self.pane = Pane::ShapeData;
        self.show_task_pane = true;
        self.canvas.fit_pending = true;
    }

    /// The state used for the RiSol screenshots (`FLOWDRAFT_RISOL=flash` or `column`): the example flowsheet solved by the real RiSol
    /// (run to its end before the first frame), results on the PFD, the Message Log or the column settings open.
    fn risol_demo(&mut self, which: &str) {
        if which == "blocks" {
            // not an example flowsheet: the symbol sheet
        }
        let preview_modal = matches!(which, "components" | "env");
        let col_which = matches!(which, "column" | "p4_column" | "p5_column_dlg");
        let Some(ex) = (if which == "blocks" || preview_modal { Some(example::RisolExample::GasCompression) } else { example::RisolExample::parse(match which { "column" | "p4_column" | "p5_column_dlg" => "depropanizer", "absorber_stripper" => "absorber-stripper", "r16b" => "r16b-equipment", "compressor" => "gas-compression", "twocolumns" => "two-columns", "gassite" => "gas-processing-site", _ => "feed-pump-heater-flash" }) }) else { return };
        let drawing = matches!(which, "twocolumns" | "gassite") || preview_modal;
        if which == "blocks" {
            self.editor.load(example::blocks_grid_document(&self.stencils.lib));
            self.path = None;
            self.ribbon_tab = super::ribbon::RibbonTab::Process;
            self.editor.history.clear();
            self.editor.dirty = false;
            self.show_task_pane = false;
            self.canvas.fit_pending = true;
            return;
        }
        let Some(doc) = ex.document(&self.stencils.lib) else {
            eprintln!("risol demo: the example needs stencils that are missing");
            return;
        };
        self.editor.load(doc);
        self.path = None;
        self.ribbon_tab = super::ribbon::RibbonTab::Process;
        self.solver.command = flowdraft::solver_run::default_command();
        let command = self.solver.command.clone();
        let options = self.editor.doc.solver_options.clone();
        let outcome = if drawing { Err("a drawing".to_string()) } else { self.solver.run.run_blocking(&command, &self.editor.doc, &options, flowdraft::solver_run::Scope::default(), &flowdraft::solver_run::run_dir()) };
        match outcome {
            Ok(mut outcome) => {
                if let Some(mut r) = outcome.results.take() {
                    flowdraft::flowsheet::attach_targets(&self.editor.doc, &mut r);
                    self.editor.apply_results(&r);
                }
            }
            Err(e) if !drawing => eprintln!("risol demo: {e}"),
            Err(_) => {}
        }
        self.editor.history.clear();
        self.editor.dirty = false;
        let tag = if col_which { "T-101" } else { "" };
        if let Some(id) = self.editor.page().shapes.iter().find(|s| !tag.is_empty() && s.tag() == tag).map(|s| s.id) {
            self.editor.set_selection(vec![id]);
        }
        if which == "p2_viewer" || which == "p4_viewer" {
            let sid = self.editor.page().connectors.iter()
                .find(|c| {
                    self.editor.doc.stream_result(c.id)
                        .and_then(|r| r.vapour_fraction)
                        .is_some_and(|vf| vf > 0.01 && vf < 0.99)
                })
                .or_else(|| self.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|st| st.name == "4")))
                .or_else(|| self.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|st| st.role == flowdraft::process::StreamRole::Material)))
                .map(|c| c.id);
            if let Some(cid) = sid {
                self.editor.set_selection(vec![cid]);
            }
            self.prev_selection = self.editor.selection().to_vec();
            self.pane = Pane::ProjectViewer;
            self.show_task_pane = true;
            self.pane_pinned = true;
            self.show_message_log = false;
            if which == "p4_viewer" {
                self.project_viewer_modal = Some(0);
            }
        } else if which == "p4_column" {
            if let Some(tid) = self.editor.selection().first().copied() {
                self.column_plots_dialog = Some((tid, 6));
            }
            self.pane = Pane::ShapeData;
            self.show_task_pane = false;
            self.show_message_log = false;
        } else if which == "p5_column_dlg" {
            if let Some(tid) = self.editor.selection().first().copied() {
                self.column_specs_dialog = Some(tid);
            }
            self.pane = Pane::ShapeData;
            self.show_task_pane = false;
            self.show_message_log = false;
        } else if which == "components" {
            self.show_task_pane = false;
            self.show_message_log = false;
            let mut draft = super::process_ui::EnvironmentDraft::new(self.editor.doc.environment.clone(), self.editor.doc.unit_set)
                .with_components(self.editor.doc.components.clone());
            draft.tab = super::process_ui::EnvTab::Components;
            draft.comp_search = "CO2".into();
            self.environment_dialog = Some(draft);
        } else if which == "env" {
            self.show_task_pane = false;
            self.show_message_log = false;
            let mut draft = super::process_ui::EnvironmentDraft::new(self.editor.doc.environment.clone(), self.editor.doc.unit_set);
            draft.env.property_package = "Sour Water (NH3-H2S-H2O)".into();
            draft.tab = super::process_ui::EnvTab::Components;
            draft.comp_search = "CH4".into();
            draft.components = self.editor.doc.components.clone();
            self.environment_dialog = Some(draft);
        } else if which == "column" {
            self.pane = Pane::ShapeData;
            self.show_task_pane = true;
            self.pane_pinned = true;
            self.show_message_log = false;
        } else {
            self.show_task_pane = false;
            self.show_message_log = true;
        }
        self.canvas.fit_pending = true;
    }

    pub(super) fn set_touch(&mut self, ctx: &egui::Context, touch: bool) {
        self.touch = touch;
        theme::set_density(ctx, touch);
    }

    // ------------------------------------------------------------------
    // Files
    // ------------------------------------------------------------------

    /// The product name in the window title: RiSol in RiSol mode, FlowDraft otherwise.
    pub(super) fn app_name(&self) -> &'static str {
        if self.risol {
            flowdraft::brand::NAME
        } else {
            APP_NAME
        }
    }

    /// `--risol`: RiSol's own identity (name, colour logo), Process tab, Process Blocks palette, result tags open, badges dropped.
    pub fn enter_risol_mode(&mut self, ctx: &egui::Context) {
        self.risol = true;
        self.canvas.risol_mode = true;
        self.canvas.show_result_tags = true;
        self.canvas.show_badges = false;
        self.ribbon_tab = super::ribbon::RibbonTab::Process;
        self.stencil_split = 200.0;
        self.shapes_list = false;
        if self.pane == Pane::Format {
            self.pane = Pane::ShapeData;
        }
        self.stencils.lib.risol_view = true;
        self.active_stencil = self.stencils.lib.categories().first().map(|c| c.to_string());
        if let Ok(rgba) = flowdraft::brand::render_rgba(48) {
            let image = egui::ColorImage::from_rgba_unmultiplied([48, 48], &rgba);
            self.risol_logo = Some(ctx.load_texture("risol-logo", image, egui::TextureOptions::LINEAR));
        }
        if self.path.is_none() && self.selftest.is_none() && self.screenshot.is_none() && std::env::var_os("FLOWDRAFT_RISOL").is_none() {
            // R31: behind the start page sits a small flowsheet that checks clean and solves with one click,
            // not the drawing sample (whose P&ID and PFD pages are not a simulation)
            self.load_starter_flowsheet();
            self.backstage = Some(Backstage::New);
        }
        self.last_title.clear();
    }

    pub(super) fn doc_title(&self) -> String {
        self.doc_name()
    }

    fn doc_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Drawing1".into())
    }

    /// R31: the RiSol start document: the Feed -> Pump -> Heater -> Flash example, unsaved and unmodified.
    pub(super) fn load_starter_flowsheet(&mut self) {
        if let Some(doc) = example::RisolExample::FeedPumpHeaterFlash.document(&self.stencils.lib) {
            self.editor.load(doc);
            self.editor.history.clear();
            self.editor.dirty = false;
            self.path = None;
            self.reset_view_state();
        }
    }

    fn reset_view_state(&mut self) {
        // R31: the check results and the viewer's item belong to the document that was open before
        self.issues.clear();
        self.checked = false;
        self.pv_item = None;
        self.canvas.cancel();
        self.canvas.text_edit = None;
        self.canvas.fit_pending = true;
        self.renaming_page = None;
    }

    pub(super) fn new_document(&mut self) {
        self.editor.load(Document::new());
        self.path = None;
        self.reset_view_state();
        self.canvas.view.zoom = 1.0;
        self.status = "New diagram.".into();
    }

    fn open_example(&mut self) {
        self.editor.load(example::example_document_with(&self.stencils.lib));
        self.path = None;
        self.reset_view_state();
        self.status = "Opened the example diagram.".into();
    }

    fn open_risol_example(&mut self, ex: example::RisolExample) {
        match ex.document(&self.stencils.lib) {
            Some(doc) => {
                self.editor.load(doc);
                self.path = None;
                self.reset_view_state();
                self.canvas.view.zoom = 1.0;
                self.status = format!("Opened the example: {}. RiSol tab > Run All solves it.", ex.label());
            }
            None => self.error("Example flowsheet", format!("The example \"{}\" needs stencils (process/feed, pid/centrifugal-pump, blk/column ...) that are not in the loaded stencil folder.", ex.label())),
        }
    }

    fn open_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Open diagram")
            .add_filter("Diagram (JSON)", &["json"])
            .add_filter("All files", &["*"])
            .pick_file();
        if let Some(p) = picked {
            self.open_path(p);
        }
    }

    pub(super) fn open_path(&mut self, p: PathBuf) {
        match io::load_document(&p) {
            Ok(doc) => {
                self.editor.load(doc);
                self.status = format!("Opened {}", p.display());
                self.record_recent(&p);
                self.path = Some(p);
                self.reset_view_state();
            }
            Err(e) => self.error("Could not open the file", e),
        }
    }

    /// Save to the current file, asking for a name the first time.
    fn save(&mut self) -> bool {
        match self.path.clone() {
            Some(p) => self.save_to(p),
            None => self.save_as(),
        }
    }

    fn save_as(&mut self) -> bool {
        let picked = rfd::FileDialog::new()
            .set_title("Save diagram as")
            .add_filter("Diagram (JSON)", &["json"])
            .set_file_name(format!("{}.json", self.doc_name()))
            .save_file();
        match picked {
            Some(mut p) => {
                if p.extension().is_none() {
                    p.set_extension("json");
                }
                self.save_to(p)
            }
            None => false,
        }
    }

    pub(super) fn save_to(&mut self, p: PathBuf) -> bool {
        match io::save_document(&self.editor.doc, &p) {
            Ok(()) => {
                self.editor.dirty = false;
                self.status = format!("Saved {}", p.display());
                self.record_recent(&p);
                self.path = Some(p);
                true
            }
            Err(e) => {
                self.error("Could not save", e);
                false
            }
        }
    }

    fn export_name(&self, ext: &str) -> String {
        let page = &self.editor.page().name;
        format!("{} - {}.{ext}", self.doc_name(), page)
    }

    fn export_svg(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Export page as SVG")
            .add_filter("SVG image", &["svg"])
            .set_file_name(self.export_name("svg"))
            .save_file();
        if let Some(mut p) = picked {
            if p.extension().is_none() {
                p.set_extension("svg");
            }
            match export::export_sheet_svg(&self.editor.doc, self.editor.page_index(), &self.stencils.lib, &p) {
                Ok(()) => self.status = format!("Exported {}", p.display()),
                Err(e) => self.error("Export failed", e),
            }
        }
    }

    fn export_png(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Export page as PNG")
            .add_filter("PNG image", &["png"])
            .set_file_name(self.export_name("png"))
            .save_file();
        if let Some(mut p) = picked {
            if p.extension().is_none() {
                p.set_extension("png");
            }
            match export::export_sheet_png(&self.editor.doc, self.editor.page_index(), &self.stencils.lib, &p, 2.0) {
                Ok(()) => self.status = format!("Exported {} (2× resolution)", p.display()),
                Err(e) => self.error("Export failed", e),
            }
        }
    }

    fn error(&mut self, title: &str, body: String) {
        self.status = body.clone();
        self.message = Some((title.to_string(), body));
    }

    /// Run `action`, first asking to save unsaved changes.
    fn guarded(&mut self, ctx: &egui::Context, action: Pending) {
        if self.editor.dirty && self.screenshot.is_none() {
            self.pending = Some(action);
        } else {
            self.perform(ctx, action);
        }
    }

    fn perform(&mut self, ctx: &egui::Context, action: Pending) {
        match action {
            Pending::New => self.new_document(),
            Pending::Open => self.open_dialog(),
            Pending::OpenRecent(idx) => {
                if let Some(p) = self.recent_files.get(idx).cloned() {
                    self.open_path(p);
                }
            }
            Pending::OpenExample => self.open_example(),
            Pending::OpenRisolExample(e) => self.open_risol_example(e),
            Pending::Exit => {
                self.allow_close = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    // ------------------------------------------------------------------
    // Commands
    // ------------------------------------------------------------------

    pub(super) fn run(&mut self, ctx: &egui::Context, cmd: Command) {
        match cmd {
            Command::New => return self.guarded(ctx, Pending::New),
            Command::Open => return self.guarded(ctx, Pending::Open),
            Command::OpenRecent(idx) => return self.guarded(ctx, Pending::OpenRecent(idx)),
            Command::OpenExample => return self.guarded(ctx, Pending::OpenExample),
            Command::OpenRisolExample(e) => return self.guarded(ctx, Pending::OpenRisolExample(e)),
            Command::Save => {
                self.save();
                return;
            }
            Command::SaveAs => {
                self.save_as();
                return;
            }
            Command::ExportSvg => return self.export_svg(),
            Command::InsertPicture | Command::AddShape(ShapeKind::Picture) => return self.insert_picture(),
            Command::ExportPdf => {
                let pages: Vec<usize> = (0..self.editor.doc.pages.len()).filter(|i| !self.editor.doc.pages[*i].is_background).collect();
                if let Some(path) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(format!("{}.pdf", self.doc_name())).save_file() {
                    match export::export_pdf(&self.editor.doc, &self.stencils.lib, &pages, None, &path) {
                        Ok(()) => self.status = format!("Exported {}", path.display()),
                        Err(e) => self.error("Export failed", e),
                    }
                }
                return;
            }
            Command::Print => {
                self.print.get_or_insert_with(PrintState::default);
                self.backstage = Some(Backstage::Print);
                return;
            }
            Command::OpenBackstage(page) => {
                if page == Backstage::Print {
                    self.print.get_or_insert_with(PrintState::default);
                }
                self.canvas.cancel();
                self.backstage = Some(page);
                return;
            }
            Command::CloseBackstage => {
                self.backstage = None;
                return;
            }
            Command::ChangePicture => return self.change_picture(),
            Command::ShapeReport => return self.shape_report(),
            Command::OpenFind => {
                if self.find.is_none() {
                    self.find = Some(FindState::default());
                }
                return;
            }
            Command::CheckFlowsheet => return self.check_flowsheet(),
            Command::ExportModel => return self.export_model_dialog(),
            Command::ImportResults => return self.import_results_dialog(),
            Command::RunSolver => return self.run_solver(),
            Command::RunSolverFlowsheet => {
                let pi = self.editor.page_index();
                return self.run_solver_with_scope(flowdraft::solver_run::Scope { kind: "flowsheet".into(), target: Some(pi.to_string()) });
            }
            Command::RunSolverSelection => return self.run_solver_selection(),
            Command::RunSolverTarget(id) => {
                return self.run_solver_with_scope(flowdraft::solver_run::Scope {
                    kind: "block".into(),
                    target: Some(flowdraft::flowsheet::id_text(ItemId(id))),
                });
            }
            Command::RunSolverBlock => return self.run_solver_block(),
            Command::AbortSolver => return self.abort_solver(),
            Command::ComponentsDialog => {
                let mut draft = super::process_ui::EnvironmentDraft::new(self.editor.doc.environment.clone(), self.editor.doc.unit_set)
                    .with_components(self.editor.doc.components.clone());
                draft.tab = super::process_ui::EnvTab::Components;
                draft.focus_comp_search = true;
                self.environment_dialog = Some(draft);
                return;
            }
            Command::SolverSettings => {
                self.solver_dialog = Some(super::process_ui::SolverDraft::new(self.solver.command.clone(), self.editor.doc.solver_options.clone()));
                return;
            }
            Command::OpenScenarios => {
                let cat = self.path_catalog();
                self.scenario_dialog.get_or_insert_with(|| super::process_ui::ScenarioState::from_catalog(&cat));
                return;
            }
            Command::OpenOptimiser => {
                let cat = self.path_catalog();
                self.optimiser_dialog.get_or_insert_with(|| super::process_ui::OptimiserState::from_catalog(&cat));
                return;
            }
            Command::OpenReports => {
                self.report_dialog.get_or_insert_with(Default::default);
                return;
            }
            Command::OpenProjectOptions => {
                let doc = &self.editor.doc;
                self.project_options_dialog = Some(super::process_ui::ProjectOptionsDraft {
                    ref_t_k: doc.ref_conditions.std_vap_temp_k.to_string(),
                    ref_p_pa: doc.ref_conditions.std_vap_pressure_pa.to_string(),
                    sig_figs: doc.sig_figs.unwrap_or(4).to_string(),
                    phase_tolerance_pct: doc.environment.options.phase_tolerance_pct.to_string(),
                    check_freeze_out: doc.environment.options.check_freeze_out,
                    header: self.report_header.clone(),
                });
                return;
            }
            Command::SetColorScheme(scheme) => {
                self.color_scheme = scheme;
                self.canvas.color_scheme = scheme;
                self.status = format!("State colour scheme: {}.", scheme.label());
                return;
            }
            Command::ToggleMonikerBar => {
                self.show_moniker_bar = !self.show_moniker_bar;
                return;
            }
            Command::NewSimulation => {
                self.new_document();
                // R24-A: a new simulation starts in the plant set (°C, kg/cm²(g), kg/h, kW); SI and the rest stay selectable.
                self.editor.doc.unit_set = flowdraft::contract::UnitSetName::NEW_SIMULATION;
                self.ribbon_tab = super::ribbon::RibbonTab::Process;
                self.environment_dialog = Some(
                    super::process_ui::EnvironmentDraft::new(self.editor.doc.environment.clone(), self.editor.doc.unit_set)
                        .with_components(self.editor.doc.components.clone()),
                );
                return;
            }
            Command::OpenProjectViewer => {
                self.project_viewer_modal.get_or_insert(0);
                self.pv_tree_special = None;
                self.pv_just_opened = true;
                return;
            }
            Command::EnvironmentDialog => {
                self.environment_dialog = Some(
                    super::process_ui::EnvironmentDraft::new(self.editor.doc.environment.clone(), self.editor.doc.unit_set)
                        .with_components(self.editor.doc.components.clone()),
                );
                return;
            }
            Command::SetUnitSet(u) => {
                self.editor.set_unit_set(u);
                self.status = format!("Unit set: {}.", u.as_str());
                return;
            }
            Command::AutoConnect(id, dir) => return self.autoconnect(id, dir),
            Command::ExportPng => return self.export_png(),
            Command::Exit => return self.guarded(ctx, Pending::Exit),
            _ => {}
        }
        let ed = &mut self.editor;
        match cmd {
            Command::New
            | Command::Open
            | Command::OpenRecent(_)
            | Command::OpenExample
            | Command::OpenRisolExample(_)
            | Command::Save
            | Command::SaveAs
            | Command::ExportSvg
            | Command::ExportPng
            | Command::InsertPicture
            | Command::ExportPdf
            | Command::Print
            | Command::OpenBackstage(_)
            | Command::CloseBackstage
            | Command::ChangePicture
            | Command::CheckFlowsheet
            | Command::ExportModel
            | Command::ImportResults
            | Command::RunSolver
            | Command::RunSolverFlowsheet
            | Command::RunSolverSelection
            | Command::RunSolverTarget(_)
            | Command::RunSolverBlock
            | Command::AbortSolver
            | Command::ComponentsDialog
            | Command::EnvironmentDialog
            | Command::SetUnitSet(_)
            | Command::SolverSettings
            | Command::OpenScenarios
            | Command::OpenOptimiser
            | Command::OpenReports
            | Command::OpenProjectOptions
            | Command::SetColorScheme(_)
            | Command::ToggleMonikerBar
            | Command::NewSimulation
            | Command::OpenProjectViewer
            | Command::ShapeReport
            | Command::OpenFind
            | Command::AutoConnect(..)
            | Command::Exit => {}
            Command::Undo => {
                self.canvas.cancel();
                self.status = if ed.undo() { "Undone.".into() } else { "Nothing to undo.".into() };
            }
            Command::Redo => {
                self.canvas.cancel();
                self.status = if ed.redo() { "Redone.".into() } else { "Nothing to redo.".into() };
            }
            Command::Copy => {
                if let Some(clip) = ed.copy() {
                    let text = clip.to_text();
                    if self.selftest.is_none() {
                        ctx.copy_text(text.clone());
                    }
                    self.last_clip_text = Some(text);
                    self.status = format!("Copied {} item(s).", clip.shapes.len() + clip.connectors.len());
                }
            }
            Command::Cut => {
                if let Some(clip) = ed.cut() {
                    let text = clip.to_text();
                    if self.selftest.is_none() {
                        ctx.copy_text(text.clone());
                    }
                    self.last_clip_text = Some(text);
                    self.status = format!("Cut {} item(s).", clip.shapes.len() + clip.connectors.len());
                }
            }
            Command::Paste => {
                ed.paste();
            }
            Command::Duplicate => {
                ed.duplicate();
            }
            Command::Delete if self.canvas.selected_guide.is_some() && ed.selection().is_empty() => {
                if let Some(g) = self.canvas.selected_guide.take() {
                    ed.remove_guide(g);
                }
            }
            Command::Delete => {
                match (self.canvas.tool, self.canvas.selected_port.take()) {
                    (Tool::ConnectionPoint, Some((sid, i))) => {
                        ed.remove_port(sid, i);
                    }
                    _ => {
                        ed.delete_selection();
                    }
                }
            }
            Command::SelectAll => ed.select_all(),
            Command::EditText => {
                if let Some(id) = ed.selection().first().copied() {
                    self.canvas.begin_text_edit(ed, id);
                }
            }
            Command::AddShape(ShapeKind::Container) => {
                let c = self.canvas.visible_center();
                ed.add_container(c);
            }
            Command::AddShape(ShapeKind::Callout) => {
                let c = self.canvas.visible_center();
                ed.add_callout(c);
            }
            Command::AddShape(ShapeKind::TitleBlock) | Command::BordersAndTitles => {
                let (bg, _) = ed.insert_title_block();
                self.status = format!(
                    "Border and title block are on the background page \"{}\"; open it and select the title block to fill in its Shape Data.",
                    ed.doc.pages[bg].name
                );
            }
            Command::AddShape(kind) => {
                let c = self.canvas.visible_center();
                let grid = self.canvas.grid();
                ed.add_shape_snapped(kind, c, grid);
                self.canvas.tool = Tool::Select;
            }
            Command::Group => {
                if ed.group_selection().is_none() {
                    self.status = "Select two or more items to group.".into();
                }
            }
            Command::Ungroup => {
                ed.ungroup_selection();
            }
            Command::FlipHorizontal => {
                ed.flip_selection(true);
            }
            Command::FlipVertical => {
                ed.flip_selection(false);
            }
            Command::AutoAlignSpace => {
                if !ed.auto_align_space() {
                    self.status = "Select two or more shapes to auto align & space.".into();
                }
            }
            Command::FormatPainter => {
                let style = ed.selection().first().and_then(|id| match ed.page().item(*id)? {
                    flowdraft::model::ItemRef::Shape(s) => Some(s.style.clone()),
                    flowdraft::model::ItemRef::Connector(c) => Some(c.style.clone()),
                });
                match style {
                    Some(st) => {
                        self.canvas.format_painter = Some(st);
                        self.status = "Format Painter: click a shape to apply the format (Esc cancels).".into();
                    }
                    None => self.status = "Select a shape whose format you want to copy.".into(),
                }
            }
            Command::ShowPane(p) => {
                if p == Pane::MessageLog {
                    self.show_message_log = true;
                } else {
                    self.pane = p;
                    self.show_task_pane = true;
                    self.pane_pinned = true;
                }
            }
            Command::TogglePane(p) => {
                if p == Pane::MessageLog {
                    self.show_message_log = !self.show_message_log;
                } else if self.show_task_pane && self.pane == p {
                    self.show_task_pane = false;
                } else {
                    self.pane = p;
                    self.show_task_pane = true;
                    self.pane_pinned = true;
                }
            }
            Command::ApplyQuickStyle(i) => {
                let ids = ed.selection().to_vec();
                if !ids.is_empty() {
                    ed.history.break_merge();
                    ed.checkpoint();
                    let pv = StylePreview::Quick(i);
                    let page = ed.page_mut_live();
                    for s in page.shapes.iter_mut().filter(|s| ids.contains(&s.id)) {
                        let t = target_of(s);
                        pv.apply(&mut s.style, t);
                    }
                    for c in page.connectors.iter_mut().filter(|c| ids.contains(&c.id)) {
                        pv.apply(&mut c.style, Target::Connector);
                    }
                }
            }
            Command::ApplyTheme(t, v) => {
                self.theme_index = t;
                self.theme_variant = v;
                ed.history.break_merge();
                ed.checkpoint();
                let pv = StylePreview::Theme(t, v);
                let page = ed.page_mut_live();
                for s in page.shapes.iter_mut() {
                    let target = target_of(s);
                    pv.apply(&mut s.style, target);
                }
                for c in page.connectors.iter_mut() {
                    pv.apply(&mut c.style, Target::Connector);
                }
            }
            Command::FitContainer => {
                let page = ed.page();
                let target = ed.selection().iter().copied().find(|id| page.shape(*id).is_some_and(|s| s.kind == ShapeKind::Container));
                if let Some(cid) = target {
                    let members = page.container_members(cid);
                    let b = members.iter().filter_map(|m| page.shape(*m)).map(|s| s.bounds()).reduce(|a, b| a.union(&b));
                    match b {
                        Some(b) => {
                            let min = b.min - Vec2::new(15.0, 39.0);
                            let max = b.max + Vec2::new(15.0, 15.0);
                            let size = max - min;
                            let rot = page.shape(cid).map(|s| s.rotation).unwrap_or(0.0);
                            ed.set_geometry("fit-container", cid, min + size * 0.5, size, rot);
                            ed.history.break_merge();
                        }
                        None => self.status = "The container has no shapes in it.".into(),
                    }
                }
            }
            Command::SelectContainerContents => {
                let page = ed.page();
                let mut ids: Vec<ItemId> = Vec::new();
                for id in ed.selection() {
                    if page.shape(*id).is_some_and(|s| s.kind == ShapeKind::Container) {
                        ids.push(*id);
                        ids.extend(page.container_members(*id));
                    }
                }
                ed.set_selection(ids);
            }
            Command::TogglePresentation => {
                self.presentation = !self.presentation;
                self.canvas.fit_pending = true;
            }
            Command::RulerGrid => self.ruler_grid_dialog = true,
            Command::SetStreamRole(role) => {
                self.canvas.stream_role = role;
                if let Some(r) = role {
                    self.canvas.preset = None;
                    self.canvas.tool = Tool::Connector(Routing::Orthogonal);
                    self.canvas.default_routing = Routing::Orthogonal;
                    self.status = format!("Drawing {}s: drag from an outlet port to an inlet port. Esc for Select.", r.label().to_lowercase());
                }
            }
            Command::ClearResults => {
                self.status = if ed.clear_results() { "Results cleared.".into() } else { "There are no results to clear.".into() };
            }
            Command::InsertStreamTable => {
                let c = self.canvas.visible_center();
                let id = ed.add_stream_table(c);
                let table = flowdraft::flowsheet::stream_table(&ed.doc);
                if !table.columns.is_empty() {
                    let size = flowdraft::geometry::Vec2::new(120.0 + 64.0 * table.columns.len() as f32, 18.0 * (table.rows.len() + 1) as f32);
                    ed.set_geometry_live(id, c, size, 0.0);
                } else {
                    self.status = "Stream table added; it fills in when results are imported.".into();
                }
            }
            Command::ToggleStreamCallout(id) => {
                ed.toggle_data_table(flowdraft::model::ItemId(id));
            }
            Command::ToggleStreamCalloutPlain(id) => {
                if let Some(c) = ed.page_mut_live().connector_mut(flowdraft::model::ItemId(id)) {
                    c.callout_plain = !c.callout_plain;
                    if c.callout_plain {
                        c.show_callout = true;
                    }
                }
            }
            Command::ZoomTo(z) => self.canvas.view.set_zoom_centered(z),
            Command::TogglePanZoom => self.show_pan_zoom = !self.show_pan_zoom,
            Command::ToggleShapesWindow => self.show_shapes = !self.show_shapes,
            Command::ToggleTaskPane => self.show_task_pane = !self.show_task_pane,
            Command::ToggleGrid => self.canvas.show_grid = !self.canvas.show_grid,
            Command::ToggleGuides => self.canvas.show_guides = !self.canvas.show_guides,
            Command::TogglePageBreaks => self.canvas.show_page_breaks = !self.canvas.show_page_breaks,
            Command::AddTemplate(template) => {
                let c = self.canvas.visible_center();
                let grid = self.canvas.grid();
                ed.add_shape_template(&template, c, grid);
                self.canvas.tool = Tool::Select;
            }
            Command::SetPreset(p) => {
                self.canvas.preset = p;
                if let Some(p) = p {
                    self.canvas.stream_role = None;
                    if !matches!(self.canvas.tool, Tool::Connector(_)) {
                        self.canvas.tool = Tool::Connector(Routing::Orthogonal);
                        self.canvas.default_routing = Routing::Orthogonal;
                    }
                    if !ed.selected_connector_ids().is_empty() {
                        ed.apply_preset_to_selection(p);
                    }
                    self.status = format!("Drawing {}s. Drag from shape to shape; Esc for Select.", p.label().to_lowercase());
                }
            }
            Command::ApplyPreset(p) => ed.apply_preset_to_selection(p),
            Command::ReloadStencils => {
                self.stencils.reload();
                self.status = self.stencils.status();
                if !self.stencils.warnings.is_empty() {
                    self.message = Some(("Some stencil files were skipped".into(), self.stencils.warnings.join("\n")));
                }
            }
            Command::ChooseStencilFolder => {
                if let Some(dir) = rfd::FileDialog::new().set_title("Choose stencil folder").pick_folder() {
                    self.stencils.dir = Some(dir);
                    self.stencils.reload();
                    self.status = self.stencils.status();
                }
            }
            Command::BringToFront => ed.bring_to_front(),
            Command::SendToBack => ed.send_to_back(),
            Command::Rotate(d) => ed.rotate_selection(d),
            Command::Align(a) => {
                if !ed.align(a) {
                    self.status = "Select two or more shapes to align.".into();
                }
            }
            Command::Distribute(axis) => {
                if !ed.distribute(axis) {
                    self.status = "Select three or more shapes to distribute.".into();
                }
            }
            Command::ZoomIn => self.canvas.view.set_zoom_centered(self.canvas.view.zoom * 1.25),
            Command::ZoomOut => self.canvas.view.set_zoom_centered(self.canvas.view.zoom / 1.25),
            Command::ZoomReset => self.canvas.view.set_zoom_centered(1.0),
            Command::ZoomFit => self.canvas.fit(ed),
            Command::ZoomFitAll => self.canvas.fit_all(ed),
            Command::EnlargePageToFit => {
                if ed.enlarge_page_to_fit() {
                    self.status = "Page enlarged - everything is on the paper now.".into();
                } else {
                    self.status = "Everything is already on the page.".into();
                }
            }
            Command::AddPage => {
                ed.add_page();
                self.canvas.fit_pending = true;
            }
            Command::DuplicatePage(i) => ed.duplicate_page(i),
            Command::DeletePage(i) => {
                ed.remove_page(i);
                self.canvas.fit_pending = true;
            }
            Command::MovePage(i, step) => ed.move_page(i, step),
            Command::PageSetup => {
                self.setup_dialog = Some(ed.page().setup.clone());
            }
            Command::ToggleRulers => self.show_rulers = !self.show_rulers,
            Command::SetLineJumps(style) => ed.set_line_jumps(style),
            Command::SetBackground(uid) => ed.set_page_background(uid),
            Command::AddBackgroundPage => {
                let i = ed.add_background_page();
                ed.set_page(i);
                self.canvas.fit_pending = true;
                self.status = "Background page added: draw the title block or border here, then show it under a page (Design > Background).".into();
            }
            Command::AddGuide(mut guide) => {
                guide.pos = guide.pos.round();
                ed.add_guide(guide);
            }
            Command::MoveGuide(index, pos) => {
                let index = if index == usize::MAX { ed.page().guides.len().saturating_sub(1) } else { index };
                ed.move_guide(index, pos.round());
            }
            Command::RemoveGuide(index) => {
                ed.remove_guide(index);
                self.canvas.selected_guide = None;
            }
            Command::SetTool(t) => {
                self.canvas.tool = t;
                if let Tool::Connector(r) = t {
                    self.canvas.default_routing = r;
                }
            }
        }
    }

    fn paste_text(&mut self, text: &str) {
        if self.last_clip_text.as_deref() == Some(text) && self.editor.clipboard().is_some() {
            self.editor.paste();
        } else if let Some(clip) = Clipboard::from_text(text) {
            self.editor.paste_clipboard(clip);
            self.last_clip_text = Some(text.to_string());
        } else if !text.trim().is_empty() {
            // Plain text from another program becomes a text box.
            let c = self.canvas.cursor_world.unwrap_or_else(|| self.canvas.visible_center());
            let id = self.editor.add_shape_snapped(ShapeKind::TextBox, c, self.canvas.grid());
            self.editor.page_mut_live().shape_mut(id).unwrap().text = text.trim().to_string();
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, cmds: &mut Vec<Command>) {
        self.keytips_input(ctx, cmds);
        if ctx.wants_keyboard_input() {
            return;
        }
        // Escape leaves the backstage and presentation mode first.
        if self.backstage.is_some() || self.presentation {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.backstage = None;
                if self.presentation {
                    self.presentation = false;
                    self.canvas.fit_pending = true;
                }
            }
            if self.backstage.is_some() {
                return;
            }
        }
        let cmd = Modifiers::COMMAND;
        let cmd_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let mut pastes = Vec::new();
        ctx.input_mut(|i| {
            let mut sc = |m: Modifiers, k: Key| i.consume_shortcut(&KeyboardShortcut::new(m, k));
            for (m, k, c) in [
                (cmd_shift, Key::Z, Command::Redo),
                (cmd_shift, Key::S, Command::SaveAs),
                (cmd, Key::Z, Command::Undo),
                (cmd, Key::Y, Command::Redo),
                (cmd, Key::N, Command::New),
                (cmd, Key::O, Command::Open),
                (cmd, Key::S, Command::Save),
                (cmd, Key::A, Command::SelectAll),
                (cmd, Key::D, Command::Duplicate),
                (cmd, Key::Equals, Command::ZoomIn),
                (cmd, Key::Plus, Command::ZoomIn),
                (cmd, Key::Minus, Command::ZoomOut),
                (cmd_shift, Key::U, Command::Ungroup),
                (cmd_shift, Key::W, Command::ZoomFit),
                (cmd_shift, Key::Num1, Command::SetTool(Tool::ConnectionPoint)),
                (cmd_shift, Key::Num0, Command::ZoomFitAll),
                (cmd, Key::Num0, Command::ZoomFit),
                (cmd, Key::Num1, Command::SetTool(Tool::Select)),
                (cmd, Key::Num2, Command::SetTool(Tool::Text)),
                (cmd, Key::Num3, Command::SetTool(Tool::Connector(Routing::Dynamic))),
                (cmd, Key::G, Command::Group),
                (cmd, Key::H, Command::FlipHorizontal),
                (cmd, Key::J, Command::FlipVertical),
                (cmd, Key::F, Command::OpenFind),
                (cmd, Key::P, Command::OpenBackstage(Backstage::Print)),
                (Modifiers::NONE, Key::F3, Command::TogglePane(super::commands::Pane::Format)),
                (Modifiers::NONE, Key::F5, Command::TogglePresentation),
                (Modifiers::NONE, Key::Delete, Command::Delete),
                (Modifiers::NONE, Key::Backspace, Command::Delete),
                (Modifiers::NONE, Key::F2, Command::EditText),
                (cmd | Modifiers::SHIFT, Key::M, Command::SetStreamRole(Some(flowdraft::process::StreamRole::Material))),
                (cmd | Modifiers::SHIFT, Key::E, Command::SetStreamRole(Some(flowdraft::process::StreamRole::Energy))),
            ] {
                if sc(m, k) {
                    cmds.push(c);
                }
            }
            for e in &i.events {
                match e {
                    Event::Copy => cmds.push(Command::Copy),
                    Event::Cut => cmds.push(Command::Cut),
                    Event::Paste(t) => pastes.push(t.clone()),
                    _ => {}
                }
            }
        });
        for t in pastes {
            self.paste_text(&t);
        }

        // Ctrl+F1 collapses / pins the ribbon; F1 opens contextual engineering help (`D13`).
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::F1))) {
            self.ribbon_collapsed = !self.ribbon_collapsed;
            self.ribbon_peek = false;
        } else if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::NONE, Key::F1))) {
            self.open_context_help();
        }

        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::F5))) {
            self.run_solver_block();
        } else if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::NONE, Key::F5))) {
            self.run_solver();
        }

        // Escape: abort running solver, or cancel the current drag, then the tool, then the selection.
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.solver.run.is_running() {
                self.abort_solver();
            } else if self.keytips || self.ribbon_peek {
                self.keytips = false;
                self.ribbon_peek = false;
            } else if self.canvas.format_painter.is_some() {
                self.canvas.format_painter = None;
            } else if !matches!(self.canvas.interaction, Interaction::Idle) || self.canvas.lib_drag.is_some() {
                self.canvas.cancel();
            } else if self.canvas.tool != Tool::Select {
                self.canvas.tool = Tool::Select;
            } else {
                self.editor.clear_selection();
                self.canvas.selected_guide = None;
            }
        }

        // Arrow keys nudge the selection (Shift = 1 unit, otherwise 1 grid step).
        let (shift, dx, dy) = ctx.input(|i| {
            let mut d = (0.0f32, 0.0f32);
            if i.key_pressed(Key::ArrowLeft) {
                d.0 -= 1.0;
            }
            if i.key_pressed(Key::ArrowRight) {
                d.0 += 1.0;
            }
            if i.key_pressed(Key::ArrowUp) {
                d.1 -= 1.0;
            }
            if i.key_pressed(Key::ArrowDown) {
                d.1 += 1.0;
            }
            (i.modifiers.shift, d.0, d.1)
        });
        if dx != 0.0 || dy != 0.0 {
            let step = if shift { 1.0 } else { super::canvas::GRID };
            self.editor.nudge_selection(Vec2::new(dx * step, dy * step));
        }
    }

    // ------------------------------------------------------------------
    // Panels
    // ------------------------------------------------------------------

    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Command>) {
        let ed = &self.editor;
        let has_sel = !ed.selection().is_empty();
        let n_shapes = ed.selected_shape_ids().len();
        let _file = ui.menu_button(RichText::new("File").strong().color(Color32::WHITE), |ui| {
            let mut item = |ui: &mut egui::Ui, enabled: bool, label: &str, sc: &str, c: Command| {
                if ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(sc)).clicked() {
                    cmds.push(c);
                    ui.close_menu();
                }
            };
            {
                ui.set_min_width(220.0);
                item(ui, true, "New", "Ctrl+N", Command::New);
                item(ui, true, "Open…", "Ctrl+O", Command::Open);
                item(ui, true, "Open example", "", Command::OpenExample);
                for ex in example::RisolExample::ALL {
                    item(ui, true, &format!("RiSol example: {}", ex.label()), "", Command::OpenRisolExample(ex));
                }
                ui.separator();
                item(ui, true, "Save", "Ctrl+S", Command::Save);
                item(ui, true, "Save As…", "Ctrl+Shift+S", Command::SaveAs);
                ui.separator();
                item(ui, true, "Export page as SVG…", "", Command::ExportSvg);
                item(ui, true, "Export page as PNG…", "", Command::ExportPng);
                item(ui, true, "Export as PDF…", "", Command::ExportPdf);
                item(ui, true, "Print…", "Ctrl+P", Command::Print);
                ui.separator();
                item(ui, true, "Exit", "", Command::Exit);
            }
            ui.separator();
            ui.label(RichText::new("Classic menus").small().color(Color32::from_gray(110)));
            ui.menu_button("Edit", |ui| {
                ui.set_min_width(200.0);
                item(ui, ed.history.can_undo(), "Undo", "Ctrl+Z", Command::Undo);
                item(ui, ed.history.can_redo(), "Redo", "Ctrl+Y", Command::Redo);
                ui.separator();
                item(ui, has_sel, "Cut", "Ctrl+X", Command::Cut);
                item(ui, has_sel, "Copy", "Ctrl+C", Command::Copy);
                item(ui, ed.clipboard().is_some(), "Paste", "Ctrl+V", Command::Paste);
                item(ui, has_sel, "Duplicate", "Ctrl+D", Command::Duplicate);
                item(ui, has_sel, "Delete", "Del", Command::Delete);
                ui.separator();
                item(ui, true, "Select all", "Ctrl+A", Command::SelectAll);
                item(ui, has_sel, "Edit text", "F2", Command::EditText);
            });
            ui.menu_button("View", |ui| {
                ui.set_min_width(200.0);
                if ui.checkbox(&mut self.canvas.snap, "Snap to grid").clicked() {
                    ui.close_menu();
                }
                if ui.checkbox(&mut self.canvas.show_grid, "Show grid").clicked() {
                    ui.close_menu();
                }
                ui.separator();
                item(ui, true, "Zoom in", "Ctrl++", Command::ZoomIn);
                item(ui, true, "Zoom out", "Ctrl+-", Command::ZoomOut);
                item(ui, true, "Actual size (100%)", "", Command::ZoomReset);
                item(ui, true, "Fit page in window", "Ctrl+0", Command::ZoomFit);
                item(ui, true, "Fit all (drawing and page)", "Ctrl+Shift+0", Command::ZoomFitAll);
            });
            ui.menu_button("Arrange", |ui| {
                ui.set_min_width(200.0);
                for a in Align::ALL {
                    item(ui, n_shapes >= 2, a.label(), "", Command::Align(a));
                }
                ui.separator();
                item(ui, n_shapes >= 3, "Distribute horizontally", "", Command::Distribute(Axis::Horizontal));
                item(ui, n_shapes >= 3, "Distribute vertically", "", Command::Distribute(Axis::Vertical));
                ui.separator();
                item(ui, n_shapes >= 1, "Bring to front", "", Command::BringToFront);
                item(ui, n_shapes >= 1, "Send to back", "", Command::SendToBack);
                item(ui, n_shapes >= 1, "Rotate 90° right", "", Command::Rotate(90.0));
                item(ui, n_shapes >= 1, "Rotate 90° left", "", Command::Rotate(-90.0));
            });
            ui.menu_button("Stencils", |ui| {
                ui.set_min_width(220.0);
                item(ui, true, "Reload stencil folder", "", Command::ReloadStencils);
                item(ui, true, "Choose stencil folder…", "", Command::ChooseStencilFolder);
                ui.separator();
                ui.label(RichText::new(self.stencils.status()).small().color(Color32::from_gray(100)));
            });
            ui.menu_button("Page", |ui| {
                ui.set_min_width(180.0);
                let i = ed.page_index();
                item(ui, true, "New page", "", Command::AddPage);
                item(ui, true, "Duplicate page", "", Command::DuplicatePage(i));
                if ui.button("Rename page…").clicked() {
                    self.renaming_page = Some((i, ed.page().name.clone()));
                    ui.close_menu();
                }
                item(ui, ed.doc.pages.len() > 1, "Delete page", "", Command::DeletePage(i));
            });
        });
    }

    /// KeyTips: pressing and releasing Alt shows letter badges; a letter
    /// then opens that tab (F opens the backstage). Esc or a click hides them.
    fn keytips_input(&mut self, ctx: &egui::Context, cmds: &mut Vec<Command>) {
        let (alt, other_key, clicked) = ctx.input(|i| {
            let other = i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. } | Event::Text(_)));
            (i.modifiers.alt && !i.modifiers.ctrl && !i.modifiers.shift, other, i.pointer.any_pressed())
        });
        if alt {
            if !self.alt_prev {
                self.alt_armed = true;
            }
            if other_key || clicked {
                self.alt_armed = false;
            }
            self.alt_prev = true;
        } else if self.alt_prev {
            self.alt_prev = false;
            if std::mem::take(&mut self.alt_armed) {
                self.keytips = !self.keytips;
                return;
            }
        }
        if clicked {
            self.keytips = false;
        }
        if !self.keytips {
            return;
        }
        let mut chosen: Option<Key> = None;
        ctx.input(|i| {
            for e in &i.events {
                if let Event::Key { key, pressed: true, .. } = e {
                    chosen = chosen.or(Some(*key));
                }
            }
        });
        let Some(key) = chosen else { return };
        if key == Key::Escape {
            return;
        }
        self.keytips = false;
        let tab = match key {
            Key::H => Some(RibbonTab::Home),
            Key::N => Some(RibbonTab::Insert),
            Key::G => Some(RibbonTab::Design),
            Key::P => Some(RibbonTab::Process),
            Key::R => Some(RibbonTab::Review),
            Key::W => Some(RibbonTab::View),
            Key::F => {
                cmds.push(Command::OpenBackstage(Backstage::Info));
                None
            }
            _ => None,
        };
        if let Some(t) = tab {
            self.ribbon_tab = t;
            if self.ribbon_collapsed {
                self.ribbon_peek = true;
            }
        }
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_))));
    }

    /// Status bar: page, language, the selection's size and angle (editable),
    /// presentation mode; on the right Fit page, zoom out, slider, zoom in, %.
    fn status_bar(&mut self, ui: &mut egui::Ui, cmds: &mut Vec<Command>) {
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, theme::STRIP);
        ui.painter().line_segment([full.left_top(), full.right_top()], egui::Stroke::new(1.0, HAIRLINE));
        let small = |t: String| RichText::new(t).size(11.5).color(Color32::from_rgb(68, 68, 68));
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_space(6.0);
            let r = ui.add(egui::Label::new(small(format!("Page {} of {}", self.editor.page_index() + 1, self.editor.doc.pages.len()))).sense(egui::Sense::click()));
            panels::remember(ui.ctx(), "status-page", r.rect);
            if r.on_hover_text("All pages").clicked() {
                self.message = None;
            }
            sep(ui);
            // R25: run progress for long runs (which block, n of N) with a thin bar
            if self.solver.run.is_running() {
                let st = &self.solver.run.state;
                let (done, total, _) = st.progress();
                let r = ui.label(RichText::new(st.progress_text()).size(11.5).color(super::theme::ACCENT));
                panels::remember(ui.ctx(), "status-run-progress", r.rect);
                if total > 0 {
                    ui.add(egui::ProgressBar::new(done as f32 / total as f32).desired_width(90.0).desired_height(8.0));
                }
                sep(ui);
            }
            // the proofing language belongs to the drawing app; RiSol shows the unit set instead, which a simulation reads by
            if self.canvas.risol_mode {
                let set = self.editor.doc.unit_set.as_str();
                let r = ui.label(small(format!("Units: {set}")));
                panels::remember(ui.ctx(), "status-units", r.rect);
            } else {
                ui.label(small("English (United States)".into()));
            }
            sep(ui);
            // Width × Height · Angle of a single selected shape.
            let setup = self.editor.page().setup.clone();
            let unit = setup.units.label();
            let single = match self.editor.selection() {
                [id] => self.editor.page().shape(*id).cloned(),
                _ => None,
            };
            match single {
                Some(s) => {
                    let mut angle = s.rotation;
                    let mut w = setup.to_real(s.size.x);
                    let mut h = setup.to_real(s.size.y);
                    let mut changed = false;
                    ui.label(small("Width:".into()));
                    let r = ui.add(egui::DragValue::new(&mut w).speed(0.5).range(0.1..=100000.0).max_decimals(1));
                    panels::remember(ui.ctx(), "status-width", r.rect);
                    changed |= r.changed();
                    ui.label(small("×".into()));
                    let r = ui.add(egui::DragValue::new(&mut h).speed(0.5).range(0.1..=100000.0).max_decimals(1).suffix(format!(" {unit}")));
                    panels::remember(ui.ctx(), "status-height", r.rect);
                    changed |= r.changed();
                    ui.label(small("·".into()));
                    ui.label(small("Angle:".into()));
                    let r = ui.add(egui::DragValue::new(&mut angle).speed(1.0).suffix("°").range(-360.0..=360.0).max_decimals(1));
                    panels::remember(ui.ctx(), "status-angle", r.rect);
                    changed |= r.changed();
                    if changed {
                        let size = flowdraft::geometry::Vec2::new(setup.from_real(w), setup.from_real(h));
                        self.editor.set_geometry("size", s.id, s.center, size, angle);
                    }
                    self.status_wh = Some((w, h, angle));
                }
                None => {
                    self.status_wh = None;
                    let hint = match (&self.canvas.tool, &self.canvas.interaction) {
                        (_, Interaction::NewConnector { .. }) => "Release over a shape to glue the line to it.",
                        (Tool::Connector(_), _) => "Drag from one shape to another to connect them. Esc for Select.",
                        (Tool::Text, _) => "Click to type a text box.",
                        _ => "",
                    };
                    ui.label(RichText::new(hint).size(11.5).color(CAPTION));
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.add_space(8.0);
                let pct = ui.add(egui::Label::new(small(format!("{:.0} %", self.canvas.view.zoom * 100.0))).sense(egui::Sense::click()));
                panels::remember(ui.ctx(), "status-zoom-pct", pct.rect);
                if pct.on_hover_text("Zoom: click for 100 %").clicked() {
                    cmds.push(Command::ZoomReset);
                }
                if status_icon(ui, "status-zoom-in", Icon::ZoomIn, "Zoom in") {
                    cmds.push(Command::ZoomIn);
                }
                // Slider, ~90 px.
                let mut zoom = self.canvas.view.zoom * 100.0;
                ui.spacing_mut().slider_width = 90.0;
                let r = ui.add(egui::Slider::new(&mut zoom, 10.0..=800.0).logarithmic(true).show_value(false));
                panels::remember(ui.ctx(), "status-zoom-slider", r.rect);
                if r.changed() {
                    self.canvas.view.set_zoom_centered(zoom / 100.0);
                }
                if status_icon(ui, "status-zoom-out", Icon::ZoomOut, "Zoom out") {
                    cmds.push(Command::ZoomOut);
                }
                if status_icon(ui, "status-fit-all", Icon::ZoomOut, "Fit all: the whole drawing, including anything off the page (Ctrl+Shift+0)") {
                    cmds.push(Command::ZoomFitAll);
                }
                if status_icon(ui, "status-fit", Icon::FitPage, "Fit page to current window") {
                    cmds.push(Command::ZoomFit);
                }
                sep(ui);
                if status_icon(ui, "status-presentation", Icon::Presentation, "Presentation mode (F5)") {
                    cmds.push(Command::TogglePresentation);
                }
            });
        });
    }

    /// Status messages float briefly above the status bar.
    fn toast(&mut self, ctx: &egui::Context) {
        if self.status != self.last_status {
            self.last_status = self.status.clone();
            if !self.status.is_empty() {
                self.toast = Some((self.status.clone(), std::time::Instant::now()));
            }
        }
        let Some((text, since)) = &self.toast else { return };
        // R31: not on top of the Project Viewer window (it covers the drawing area the toast sits in)
        if self.project_viewer_modal.is_some() && (self.pv_docked || super::selftest::enabled()) {
            return;
        }
        let age = since.elapsed().as_secs_f32();
        if age > 4.0 {
            self.toast = None;
            return;
        }
        // R31: inside the bottom-left of the drawing area, so it never covers the Message Log, the Shapes window or a pane
        let screen = ctx.screen_rect();
        let area = self.canvas.view.rect;
        let at = if area.width() > 200.0 && area.height() > 100.0 { egui::pos2(area.left() + 10.0, area.bottom() - 26.0) } else { egui::pos2(screen.left() + 12.0, screen.bottom() - 56.0) };
        egui::Area::new(egui::Id::new("status-toast"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(at)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(50, 50, 50, 225))
                    .corner_radius(3.0)
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.set_max_width(520.0_f32.min((area.width() - 40.0).max(200.0)));
                        ui.label(RichText::new(text.as_str()).size(11.5).color(Color32::WHITE));
                    });
            });
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }

    /// View > Ruler & Grid: ruler subdivisions, grid spacing and the ruler
    /// zero point (display settings; snapping keeps its fixed step).
    fn ruler_grid(&mut self, ctx: &egui::Context) {
        if !self.ruler_grid_dialog {
            return;
        }
        let mut close = false;
        egui::Modal::new(egui::Id::new("ruler-grid")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading("Ruler & Grid");
            ui.add_space(6.0);
            egui::Grid::new("ruler-grid-grid").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("");
                ui.label(RichText::new("Horizontal").strong());
                ui.label(RichText::new("Vertical").strong());
                ui.end_row();
                ui.label("Ruler subdivisions");
                for axis in 0..2 {
                    let d = &mut self.canvas.ruler_density[axis];
                    egui::ComboBox::from_id_salt(("ruler-sub", axis)).selected_text(["Fine", "Normal", "Coarse"][(*d).min(2) as usize]).show_ui(ui, |ui| {
                        for (i, n) in ["Fine", "Normal", "Coarse"].iter().enumerate() {
                            ui.selectable_value(d, i as u8, *n);
                        }
                    });
                }
                ui.end_row();
                ui.label("Grid spacing");
                for axis in 0..2 {
                    let d = &mut self.canvas.grid_density[axis];
                    let r = egui::ComboBox::from_id_salt(("grid-sp", axis)).selected_text(["Fine", "Normal", "Coarse", "Fixed"][(*d).min(3) as usize]).show_ui(ui, |ui| {
                        for (i, n) in ["Fine", "Normal", "Coarse", "Fixed"].iter().enumerate() {
                            ui.selectable_value(d, i as u8, *n);
                        }
                    });
                    panels::remember(ui.ctx(), &format!("grid-spacing-{axis}"), r.response.rect);
                }
                ui.end_row();
                ui.label("Minimum spacing (Fixed)");
                ui.add(egui::DragValue::new(&mut self.canvas.grid_fixed).range(1.0..=500.0).speed(0.5));
                ui.label("");
                ui.end_row();
                ui.label("Ruler zero");
                ui.add(egui::DragValue::new(&mut self.canvas.ruler_origin.x).speed(1.0).prefix("x "));
                ui.add(egui::DragValue::new(&mut self.canvas.ruler_origin.y).speed(1.0).prefix("y "));
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Snapping still uses the fixed snap step.").small().color(CAPTION));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let r = ui.button("OK");
                panels::remember(ui.ctx(), "ruler-grid-ok", r.rect);
                if r.clicked() || ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape)) {
                    close = true;
                }
                if ui.button("Show grid").clicked() {
                    self.canvas.show_grid = true;
                }
            });
        });
        if close {
            self.ruler_grid_dialog = false;
        }
    }

    /// Picture Tools > Change Picture: swap the image of the selected picture.
    fn change_picture(&mut self) {
        let page = self.editor.page();
        let Some(id) = self.editor.selection().iter().copied().find(|id| page.shape(*id).is_some_and(|s| s.kind == ShapeKind::Picture)) else {
            return;
        };
        let Some(path) = rfd::FileDialog::new().set_title("Change picture").add_filter("PNG picture", &["png"]).pick_file() else { return };
        match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| resvg::tiny_skia::Pixmap::decode_png(&b).map(|_| b).map_err(|e| e.to_string())) {
            Ok(bytes) => {
                use base64::Engine;
                let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                self.editor.checkpoint();
                if let Some(s) = self.editor.page_mut_live().shape_mut(id) {
                    s.image = Some(b64);
                }
                self.status = format!("Picture changed to {}", path.display());
            }
            Err(e) => self.error("Could not change the picture", format!("Only PNG pictures are supported: {e}")),
        }
    }

    /// Review > Shape Reports: every shape's Shape Data on every page as CSV.
    fn shape_report(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("CSV table", &["csv"]).set_file_name(format!("{} - shape report.csv", self.doc_name())).save_file() else {
            return;
        };
        match std::fs::write(&path, shape_report_csv(&self.editor.doc)) {
            Ok(()) => self.status = format!("Shape report saved to {}", path.display()),
            Err(e) => self.error("Could not save the report", e.to_string()),
        }
    }

    fn insert_picture(&mut self) {
        let Some(path) = rfd::FileDialog::new().set_title("Insert picture").add_filter("PNG picture", &["png"]).pick_file() else {
            return;
        };
        let loaded = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| resvg::tiny_skia::Pixmap::decode_png(&bytes).map(|pm| (bytes, pm.width(), pm.height())).map_err(|e| e.to_string()));
        match loaded {
            Ok((bytes, w, h)) => {
                use base64::Engine;
                let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                let c = self.canvas.visible_center();
                self.editor.add_picture(b64, (w, h), c);
                self.status = format!("Inserted {}", path.display());
            }
            Err(e) => self.error("Could not insert the picture", format!("Only PNG pictures are supported: {e}")),
        }
    }

    fn page_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.setup_dialog.clone() else { return };
        let mut apply = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::new("page-setup")).show(ctx, |ui| {
            ui.set_width(360.0);
            ui.heading("Page Setup");
            ui.add_space(6.0);
            egui::Grid::new("page-setup-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Paper size");
                let mut paper = s.paper.clone();
                egui::ComboBox::from_id_salt("ps-paper").selected_text(paper.clone()).show_ui(ui, |ui| {
                    for (name, _, _) in flowdraft::model::PAPER_SIZES {
                        ui.selectable_value(&mut paper, name.to_string(), name);
                    }
                    ui.selectable_value(&mut paper, "Custom".to_string(), "Custom");
                });
                if paper != s.paper {
                    if paper == "Custom" {
                        s.set_custom_size(s.width_mm, s.height_mm);
                    } else {
                        s.set_paper(&paper);
                    }
                }
                ui.end_row();

                ui.label("Orientation");
                ui.horizontal(|ui| {
                    let mut o = s.orientation;
                    ui.selectable_value(&mut o, flowdraft::model::Orientation::Portrait, "Portrait");
                    ui.selectable_value(&mut o, flowdraft::model::Orientation::Landscape, "Landscape");
                    if o != s.orientation {
                        s.set_orientation(o);
                    }
                });
                ui.end_row();

                ui.label("Width (mm)");
                let mut w = s.width_mm;
                if ui.add(egui::DragValue::new(&mut w).speed(1.0).range(10.0..=5000.0)).changed() {
                    s.set_custom_size(w, s.height_mm);
                }
                ui.end_row();
                ui.label("Height (mm)");
                let mut h = s.height_mm;
                if ui.add(egui::DragValue::new(&mut h).speed(1.0).range(10.0..=5000.0)).changed() {
                    s.set_custom_size(s.width_mm, h);
                }
                ui.end_row();

                ui.label("Drawing scale");
                ui.horizontal(|ui| {
                    for (p, r) in [(1.0, 1.0), (1.0, 10.0), (1.0, 50.0), (1.0, 100.0)] {
                        let sel = (s.scale_page - p).abs() < 1e-6 && (s.scale_real - r).abs() < 1e-6;
                        if ui.selectable_label(sel, format!("{}:{}", p as i64, r as i64)).clicked() {
                            s.scale_page = p;
                            s.scale_real = r;
                        }
                    }
                });
                ui.end_row();

                ui.label("Units");
                ui.horizontal(|ui| {
                    let mut u = s.units;
                    ui.selectable_value(&mut u, flowdraft::model::Units::Mm, "mm");
                    ui.selectable_value(&mut u, flowdraft::model::Units::Inch, "inch");
                    s.units = u;
                });
                ui.end_row();

                ui.label("Auto-size");
                ui.checkbox(&mut s.auto_size, "Grow the page when shapes pass its edge");
                ui.end_row();

                ui.label("Line jumps");
                let mut jumps = s.line_jumps;
                egui::ComboBox::from_id_salt("ps-jumps").selected_text(jumps.label()).show_ui(ui, |ui| {
                    for j in LineJumps::ALL {
                        ui.selectable_value(&mut jumps, j, j.label());
                    }
                });
                s.line_jumps = jumps;
                ui.end_row();
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    apply = true;
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    cancel = true;
                }
                ui.label(RichText::new(s.scale_label()).small().color(Color32::from_gray(110)));
            });
        });
        if apply {
            self.editor.set_page_setup(s, "page setup");
            self.canvas.fit_pending = true;
            self.setup_dialog = None;
        } else if cancel {
            self.setup_dialog = None;
        } else {
            self.setup_dialog = Some(s);
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.page_setup_dialog(ctx);
        if let Some(action) = self.pending {
            let mut choice: Option<u8> = None;
            let name = self.doc_name();
            egui::Modal::new(egui::Id::new("unsaved-changes")).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.heading("Save changes?");
                ui.add_space(4.0);
                ui.label(format!("\"{name}\" has changes that are not saved."));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        choice = Some(0);
                    }
                    if ui.button("Don't save").clicked() {
                        choice = Some(1);
                    }
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        choice = Some(2);
                    }
                });
            });
            match choice {
                Some(0) => {
                    self.pending = None;
                    if self.save() {
                        self.perform(ctx, action);
                    }
                }
                Some(1) => {
                    self.pending = None;
                    self.perform(ctx, action);
                }
                Some(_) => self.pending = None,
                None => {}
            }
        }
        if let Some((title, body)) = self.message.clone() {
            let mut close = false;
            egui::Modal::new(egui::Id::new("message")).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.heading(title);
                ui.add_space(4.0);
                ui.label(body);
                ui.add_space(10.0);
                if ui.button("OK").clicked() || ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape)) {
                    close = true;
                }
            });
            if close {
                self.message = None;
            }
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        if let Some((path, requested)) = self.pending_shot.as_mut() {
            ctx.request_repaint();
            if !*requested {
                *requested = true;
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            } else {
                let image = ctx.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        Event::Screenshot { image, .. } => Some(image.clone()),
                        _ => None,
                    })
                });
                if let Some(image) = image {
                    let [w, h] = image.size;
                    let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                    match export::save_rgba_png(path, w as u32, h as u32, rgba) {
                        Ok(()) => println!("Saved screenshot to {}", path.display()),
                        Err(e) => eprintln!("Screenshot failed: {e}"),
                    }
                    self.pending_shot = None;
                }
            }
            return;
        }
        let Some(shot) = &mut self.screenshot else { return };
        shot.frames += 1;
        ctx.request_repaint();
        let script_done = self.selftest.as_ref().is_none_or(|t| t.done());
        if shot.frames >= 120 && script_done && !shot.requested {
            shot.requested = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let [w, h] = image.size;
            let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
            match export::save_rgba_png(&shot.path, w as u32, h as u32, rgba) {
                Ok(()) => println!("Saved screenshot to {}", shot.path.display()),
                Err(e) => eprintln!("Screenshot failed: {e}"),
            }
            self.allow_close = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if shot.frames > if self.selftest.is_some() { 200_000 } else { 20_000 } {
            eprintln!("Screenshot timed out");
            self.allow_close = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let title = format!("{}{} — {}", self.doc_name(), if self.editor.dirty { "*" } else { "" }, self.app_name());
        if title != self.last_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }
}

impl DiagramApp {
    /// Ribbon, panes, page tabs, status bar and the canvas with its rulers.
    fn workspace(&mut self, ctx: &egui::Context, cmds: &mut Vec<Command>) {
        let no_frame = egui::Frame::NONE;
        let ribbon_h = super::ribbon::TAB_H + if self.ribbon_open() { super::ribbon::BODY_H } else { 0.0 };
        let ribbon = egui::TopBottomPanel::top("ribbon").exact_height(ribbon_h).frame(no_frame).show(ctx, |ui| self.ribbon(ui, cmds));
        // floating windows (Project Viewer) stay below the ribbon so Run is never covered
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("ribbon-bottom"), ribbon.response.rect.bottom()));
        if self.show_moniker_bar {
            egui::TopBottomPanel::top("moniker-bar")
                .exact_height(26.0)
                .frame(egui::Frame::new().fill(theme::PANEL_BG).stroke(egui::Stroke::new(1.0, HAIRLINE)).inner_margin(egui::Margin::symmetric(8, 3)))
                .show(ctx, |ui| {
                    let page_name = self.editor.page().name.clone();
                    let cur_moniker = if let Some(sid) = self.editor.selection().iter().next().copied() {
                        if let Some(s) = self.editor.page().shape(sid) {
                            let obj = if s.tag().is_empty() { format!("B-{}", s.id.0) } else { s.tag() };
                            flowdraft::contract::moniker(&page_name, &obj, "params", "")
                        } else if let Some(c) = self.editor.page().connector(sid) {
                            let obj = c.stream.as_ref().map(|st| st.name.clone()).unwrap_or_else(|| format!("S-{}", c.id.0));
                            flowdraft::contract::moniker(&page_name, &obj, "specs", "")
                        } else {
                            flowdraft::contract::moniker(&page_name, "", "", "")
                        }
                    } else {
                        flowdraft::contract::moniker(&page_name, "", "", "")
                    };
                    if self.moniker_input.is_empty() {
                        self.moniker_input = cur_moniker.clone();
                    }
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Moniker:").small().strong());
                        let r = ui.add(egui::TextEdit::singleline(&mut self.moniker_input).desired_width(360.0));
                        if ui.small_button("Current").clicked() {
                            self.moniker_input = cur_moniker.clone();
                        }
                        if ui.small_button("Copy").clicked() {
                            ui.ctx().copy_text(cur_moniker.clone());
                            self.status = format!("Copied {cur_moniker}");
                        }
                        if (ui.small_button("Go").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                            && self.moniker_input.starts_with("risol://")
                        {
                            let parts: Vec<&str> = self.moniker_input.trim_start_matches("risol://").split('/').collect();
                            if let Some(obj) = parts.get(1).filter(|s| !s.is_empty()) {
                                let target = self.editor.page().shapes.iter().find(|s| s.tag() == *obj || format!("B-{}", s.id.0) == *obj).map(|s| s.id)
                                    .or_else(|| self.editor.page().connectors.iter().find(|c| c.stream.as_ref().is_some_and(|st| st.name == *obj)).map(|c| c.id));
                                if let Some(id) = target {
                                    self.editor.select(id, false);
                                    self.status = format!("Selected {obj}");
                                }
                            }
                        }
                    });
                });
        }
        egui::TopBottomPanel::bottom("status").exact_height(22.0).frame(no_frame).show(ctx, |ui| self.status_bar(ui, cmds));
        egui::TopBottomPanel::bottom("pages")
            .frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(8, 3)))
            .show(ctx, |ui| panels::page_tabs(ui, &mut self.editor, &mut self.renaming_page, cmds));
        let pane_frame = egui::Frame::new().fill(theme::PANEL_BG).stroke(egui::Stroke::new(1.0, HAIRLINE));
        if self.show_message_log {
            egui::TopBottomPanel::bottom("message-log-bottom")
                .resizable(true)
                .default_height(210.0)
                .height_range(120.0..=400.0)
                .frame(pane_frame)
                .show(ctx, |ui| {
                    egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Message Log").strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("\u{d7}").on_hover_text("Close Message Log").clicked() {
                                    self.show_message_log = false;
                                }
                            });
                        });
                        ui.separator();
                        egui::ScrollArea::vertical().id_salt("bottom-message-log-scroll").show(ui, |ui| {
                            self.message_log_pane(ui, cmds, false);
                        });
                    });
                });
        }
        if self.show_shapes && !self.shapes_minimised {
            egui::SidePanel::left("shapes-window")
                .resizable(true)
                .default_width(240.0)
                .width_range(180.0..=420.0)
                .frame(pane_frame)
                .show(ctx, |ui| self.shapes_window(ui, cmds));
        } else if self.show_shapes {
            egui::SidePanel::left("shapes-rail").resizable(false).exact_width(32.0).frame(pane_frame).show(ctx, |ui| {
                ui.vertical_centered(|ui| self.shapes_rail(ui, cmds));
            });
        }
        if self.show_task_pane {
            if self.pane_pinned {
                egui::SidePanel::right("task-pane")
                    .resizable(true)
                    .default_width(280.0)
                    .width_range(220.0..=360.0)
                    .frame(pane_frame)
                    .show(ctx, |ui| self.task_panes(ui, cmds));
            } else {
                egui::SidePanel::right("task-pane-strip").resizable(false).exact_width(24.0).frame(pane_frame).show(ctx, |ui| self.pane_strip(ui));
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::default().fill(theme::CANVAS_BG)).show(ctx, |ui| {
            if self.show_rulers {
                let w = rulers::WIDTH;
                egui::TopBottomPanel::top("ruler-top")
                    .exact_height(w)
                    .frame(egui::Frame::NONE)
                    .show_inside(ui, |ui| rulers::top(ui, &mut self.canvas, &self.editor, cmds));
                egui::SidePanel::left("ruler-left")
                    .exact_width(w)
                    .resizable(false)
                    .frame(egui::Frame::NONE)
                    .show_inside(ui, |ui| rulers::left(ui, &mut self.canvas, &self.editor, cmds));
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show_inside(ui, |ui| self.canvas.show(ui, &mut self.editor, cmds, &mut self.stencils));
            } else {
                self.canvas.show(ui, &mut self.editor, cmds, &mut self.stencils);
            }
            self.off_page_banner(ui.ctx(), cmds);
            let cur_sel = self.editor.selection().to_vec();
            if cur_sel != self.prev_selection {
                self.prev_selection = cur_sel;
                if !self.risol && !self.editor.selected_connector_ids().is_empty() && self.editor.selected_shape_ids().is_empty() {
                    self.pane = Pane::ShapeData;
                    self.show_task_pane = true;
                    self.pane_pinned = true;
                }
            }
        });
    }
}

impl DiagramApp {
    /// R24-E: a warning over the canvas while anything is outside the paper,
    /// with the ways to fix it (enlarge the page, let it grow, or look).
    fn off_page_banner(&mut self, ctx: &egui::Context, cmds: &mut Vec<Command>) {
        if self.backstage.is_some() {
            return;
        }
        // R25: count what the person moved - shapes, and streams not glued to an off-page shape
        let page = self.editor.page();
        let all_off = page.off_page_items();
        let off_shapes: Vec<ItemId> = all_off.iter().map(|(id, _)| *id).filter(|id| page.shape(*id).is_some()).collect();
        let off: Vec<ItemId> = all_off
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| match page.connector(*id) {
                Some(c) => ![&c.start, &c.end].iter().any(|ep| ep.attached_shape().is_some_and(|s| off_shapes.contains(&s))),
                None => true,
            })
            .collect();
        if off.is_empty() {
            return;
        }
        let rect = self.canvas.view.rect;
        let at = egui::pos2(rect.center().x, rect.top() + 8.0);
        egui::Area::new(egui::Id::new("off-page-banner"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .pivot(egui::Align2::CENTER_TOP)
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(Color32::from_rgb(255, 244, 214))
                    .stroke(egui::Stroke::new(1.0, Color32::from_rgb(214, 160, 40)))
                    .corner_radius(4.0)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let n = off.len();
                            ui.label(egui::RichText::new(format!(
                                "⚠ {n} item{} outside the page - {} not print.",
                                if n == 1 { " is" } else { "s are" },
                                if n == 1 { "it will" } else { "they will" }
                            )).color(Color32::from_rgb(120, 80, 0)));
                            if ui.button("Enlarge page to fit").on_hover_text("Grow the page and move drawing that is left of or above it onto the paper").clicked() {
                                cmds.push(Command::EnlargePageToFit);
                            }
                            if ui.button("Fit all").on_hover_text("Zoom out to see everything, on and off the page").clicked() {
                                cmds.push(Command::ZoomFitAll);
                            }
                            if ui.button("Select them").on_hover_text("Select the items outside the page and show them").clicked() {
                                self.editor.set_selection(off.clone());
                                cmds.push(Command::ZoomFitAll);
                            }
                            let mut auto = self.editor.page().setup.auto_size;
                            if ui.checkbox(&mut auto, "Grow page automatically").on_hover_text("Add whole sheets to the right and below as the drawing grows").changed() {
                                let mut setup = self.editor.page().setup.clone();
                                setup.auto_size = auto;
                                self.editor.set_page_setup(setup, "auto-size");
                            }
                        });
                    });
            });
    }
}

fn sep(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(9.0, 14.0), egui::Sense::hover());
    ui.painter().line_segment([r.center_top(), r.center_bottom()], egui::Stroke::new(1.0, Color32::from_gray(200)));
}

fn status_icon(ui: &mut egui::Ui, key: &str, icon: Icon, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(20.0, 18.0), egui::Sense::click());
    panels::remember(ui.ctx(), key, r);
    if resp.hovered() {
        ui.painter().rect_filled(r, 2.0, Color32::from_rgb(225, 236, 249));
    }
    icons::draw(ui.painter(), icon, egui::Rect::from_center_size(r.center(), egui::vec2(14.0, 14.0)), INK);
    resp.on_hover_text(tip).clicked()
}

/// Shape Data of every shape on every page as CSV: page, shape, text, then
/// one column per field label.
pub fn shape_report_csv(doc: &Document) -> String {
    let mut labels: Vec<String> = Vec::new();
    for p in &doc.pages {
        for s in &p.shapes {
            for d in &s.data {
                if !labels.contains(&d.label) {
                    labels.push(d.label.clone());
                }
            }
        }
    }
    let q = |t: &str| format!("\"{}\"", t.replace('"', "\"\""));
    let mut out = String::new();
    let mut head = vec![q("Page"), q("Shape"), q("Text")];
    head.extend(labels.iter().map(|l| q(l)));
    out.push_str(&head.join(","));
    out.push('\n');
    for p in &doc.pages {
        for s in &p.shapes {
            let mut row = vec![q(&p.name), q(&s.kind.label()), q(s.text.trim())];
            for l in &labels {
                row.push(q(s.data.iter().find(|d| &d.label == l).map(|d| d.value.as_str()).unwrap_or("")));
            }
            out.push_str(&row.join(","));
            out.push('\n');
        }
    }
    out
}

impl eframe::App for DiagramApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(mut t) = self.selftest.take() {
            t.tick(self, ctx, raw_input);
            self.selftest = Some(t);
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_control();
        self.handle_screenshot(ctx);

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.editor.dirty {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending = Some(Pending::Exit);
        }

        let mut cmds = Vec::new();
        if self.pending.is_none() && self.message.is_none() {
            self.shortcuts(ctx, &mut cmds);
        }

        let no_frame = egui::Frame::NONE;
        if self.presentation {
            egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::from_gray(40))).show(ctx, |ui| {
                self.canvas.show(ui, &mut self.editor, &mut cmds, &mut self.stencils);
            });
        } else {
            egui::TopBottomPanel::top("title-strip")
                .exact_height(super::titlebar::TITLE_H)
                .frame(no_frame)
                .show(ctx, |ui| self.title_strip(ui, &mut cmds));
            if let Some(page) = self.backstage {
                egui::CentralPanel::default().frame(no_frame).show(ctx, |ui| self.backstage(ui, page, &mut cmds));
            } else {
                self.workspace(ctx, &mut cmds);
            }
        }
        self.canvas.show_text_editor(ctx, &mut self.editor);

        // Switching pages loses in-progress edits on the old page.
        if let Some(te) = &self.canvas.text_edit {
            if !self.editor.page().contains_item(te.id) {
                self.canvas.text_edit = None;
            }
        }

        for c in cmds {
            self.run(ctx, c);
        }
        self.find_window(ctx);
        self.pan_zoom_window(ctx);
        self.stream_table_window(ctx);
        self.ruler_grid(ctx);
        self.process_dialogs(ctx);
        self.poll_solver(ctx);
        self.dialogs(ctx);
        self.toast(ctx);
        // Gallery previews last one frame: hovering sets them again.
        if let Some(msg) = self.canvas.glue_refused.take() {
            self.status = msg;
        }
        self.last_preview = self.canvas.preview.take();
        if self.last_preview.is_some() {
            ctx.request_repaint();
        }

        if ctx.input(|i| i.pointer.any_released()) {
            self.editor.history.break_merge();
        }
        self.update_title(ctx);
    }
}
