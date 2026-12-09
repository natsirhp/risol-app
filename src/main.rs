// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ui;

use eframe::egui;
use std::path::PathBuf;

#[derive(Default)]
struct Args {
    screenshot: Option<PathBuf>,
    open: Option<PathBuf>,
    export_svg: Option<PathBuf>,
    export_png: Option<PathBuf>,
    page: usize,
    /// `--page` was given (the flowsheet commands use every page otherwise).
    page_given: bool,
    export_model: Option<(PathBuf, PathBuf)>,
    apply_results: Option<(PathBuf, PathBuf, PathBuf)>,
    check: Option<PathBuf>,
    /// `--mcp`: serve the tools as an MCP server on stdin/stdout.
    mcp: bool,
    /// `--allow-path DIR`: where the tools may read and write files.
    allow_path: Option<PathBuf>,
    /// `--connect PORT` (with --mcp): forward the tools to a window.
    connect: Option<u16>,
    /// `--control PORT`: the window listens for tool calls on 127.0.0.1:PORT.
    control: Option<u16>,
    /// `--risol`: RiSol mode (own icon, title, Process tab, Windows application id).
    risol: bool,
    /// `--make-risol-icons DIR [SHEET.png]`: write the RiSol icon files.
    make_icons: Option<(PathBuf, Option<PathBuf>)>,
    /// A flowsheet option that is missing arguments.
    usage_error: Option<String>,
}

fn parse_args() -> Args {
    let mut args = Args { page: 1, ..Default::default() };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--screenshot" => args.screenshot = it.next().map(PathBuf::from),
            "--export-svg" => args.export_svg = it.next().map(PathBuf::from),
            "--export-png" => args.export_png = it.next().map(PathBuf::from),
            "--page" => {
                args.page = it.next().and_then(|n| n.parse().ok()).unwrap_or(1);
                args.page_given = true;
            }
            "--export-model" => match (it.next(), it.next()) {
                (Some(a), Some(b)) => args.export_model = Some((PathBuf::from(a), PathBuf::from(b))),
                _ => args.usage_error = Some("--export-model needs IN.json and OUT.model.json".into()),
            },
            "--apply-results" => match (it.next(), it.next(), it.next()) {
                (Some(a), Some(b), Some(c)) => args.apply_results = Some((PathBuf::from(a), PathBuf::from(b), PathBuf::from(c))),
                _ => args.usage_error = Some("--apply-results needs IN.json, RESULTS.json and OUT.json".into()),
            },
            "--mcp" => args.mcp = true,
            "--risol" => args.risol = true,
            "--make-risol-icons" => match it.next() {
                Some(d) => {
                    let sheet = it.next().filter(|n| !n.starts_with("--")).map(PathBuf::from);
                    args.make_icons = Some((PathBuf::from(d), sheet));
                }
                None => args.usage_error = Some("--make-risol-icons needs a folder".into()),
            },
            "--allow-path" => match it.next() {
                Some(a) => args.allow_path = Some(PathBuf::from(a)),
                None => args.usage_error = Some("--allow-path needs a folder".into()),
            },
            "--connect" => match it.next().and_then(|p| p.parse::<u16>().ok()) {
                Some(p) => args.connect = Some(p),
                None => args.usage_error = Some("--connect needs a port number".into()),
            },
            "--control" => match it.next().and_then(|p| p.parse::<u16>().ok()) {
                Some(p) => args.control = Some(p),
                None => args.usage_error = Some("--control needs a port number".into()),
            },
            "--check" => match it.next() {
                Some(a) => args.check = Some(PathBuf::from(a)),
                None => args.usage_error = Some("--check needs IN.json".into()),
            },
            "--help" | "-h" => {
                println!(
                    "FlowDraft - diagrams for process and control engineers\n\n\
                     Usage: flowdraft [FILE.json] [options]\n\n\
                     --export-svg OUT.svg   export a page without opening a window\n\
                     --export-png OUT.png   export a page as PNG (2x) without a window\n\
                     --page N               page to export (default 1)\n\
                     --export-model IN.json OUT.model.json\n\
                     \x20                      write the flowsheet model for a simulator\n\
                     --apply-results IN.json RESULTS.json OUT.json\n\
                     \x20                      store simulator results in a copy of the diagram\n\
                     --check IN.json        list flowsheet problems (exit 1 if there are any)\n\
                     --mcp [--allow-path DIR] [--connect PORT]\n\
                     \x20                      MCP server on stdin/stdout for AI agents; files only below DIR;\n\
                     \x20                      --connect forwards the tools to a window started with --control\n\
                     --control PORT [--allow-path DIR]\n\
                     \x20                      open the window and accept tool calls on 127.0.0.1:PORT\n\
                     --risol                open in RiSol mode: RiSol icon and title, Process tab first
                     --make-risol-icons DIR [SHEET.png]
                                            write the RiSol icon (SVG, PNG sizes, risol.ico) into DIR
                     --screenshot OUT.png   open, draw ~120 frames, save the window, exit"
                );
                std::process::exit(0);
            }
            _ => {
                if let Some(p) = a.strip_prefix("--screenshot=") {
                    args.screenshot = Some(PathBuf::from(p));
                } else if !a.starts_with("--") {
                    args.open = Some(PathBuf::from(a));
                }
            }
        }
    }
    args
}

/// Headless export from the command line. Uses the example diagram when no
/// file is given.
fn export_cli(args: &Args) -> Result<(), String> {
    let lib = flowdraft::stencil::StencilLibrary::find_default_dir()
        .map(|d| {
            let report = flowdraft::stencil::StencilLibrary::load_dir(&d);
            for w in &report.warnings {
                eprintln!("stencils: {w}");
            }
            report.library
        })
        .unwrap_or_default();
    let doc = match &args.open {
        Some(p) => flowdraft::io::load_document(p)?,
        None => flowdraft::example::example_document_with(&lib),
    };
    let index = args.page.saturating_sub(1);
    let _page = doc
        .pages
        .get(args.page.saturating_sub(1))
        .ok_or_else(|| format!("The diagram has {} page(s); there is no page {}", doc.pages.len(), args.page))?;
    if let Some(out) = &args.export_svg {
        flowdraft::export::export_sheet_svg(&doc, index, &lib, out)?;
        println!("Wrote {}", out.display());
    }
    if let Some(out) = &args.export_png {
        flowdraft::export::export_sheet_png(&doc, index, &lib, out, 2.0)?;
        println!("Wrote {}", out.display());
    }
    Ok(())
}

/// The flowsheet commands: print the outcome and exit (0 = fine, 1 = the
/// check found problems, 2 = a file or usage error).
fn flowsheet_cli(args: &Args) -> Option<i32> {
    let page = args.page_given.then(|| args.page.saturating_sub(1));
    if let Some(msg) = &args.usage_error {
        eprintln!("{msg}");
        return Some(2);
    }
    if let Some((input, output)) = &args.export_model {
        return Some(match flowdraft::cli::export_model(input, output, page) {
            Ok(text) => {
                print!("{text}");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                2
            }
        });
    }
    if let Some((input, results, output)) = &args.apply_results {
        return Some(match flowdraft::cli::apply_results(input, results, output) {
            Ok(text) => {
                print!("{text}");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                2
            }
        });
    }
    if let Some(input) = &args.check {
        return Some(match flowdraft::cli::check(input, page) {
            Ok((text, issues)) => {
                print!("{text}");
                i32::from(issues > 0)
            }
            Err(e) => {
                eprintln!("{e}");
                2
            }
        });
    }
    None
}

/// `--mcp`: the MCP server on standard input and output. Returns the exit code.
fn run_mcp(args: &Args) -> i32 {
    if let Some(msg) = &args.usage_error {
        eprintln!("{msg}");
        return 2;
    }
    let allow = match &args.allow_path {
        Some(d) if d.is_dir() => Some(d.clone()),
        Some(d) => {
            eprintln!("--allow-path: {} is not a folder", d.display());
            return 2;
        }
        None => None,
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let result = match args.connect {
        Some(port) => match flowdraft::control::Client::connect(port) {
            Ok(mut client) => flowdraft::mcp::serve(stdin.lock(), stdout.lock(), &mut client),
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        },
        None => {
            let mut session = flowdraft::tools::Session::new(allow);
            flowdraft::mcp::serve(stdin.lock(), stdout.lock(), &mut session)
        }
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

static SINGLE_INSTANCE_LOCK: std::sync::OnceLock<std::net::TcpListener> = std::sync::OnceLock::new();

fn try_acquire_single_instance(port: u16) -> Result<std::net::TcpListener, std::io::Error> {
    std::net::TcpListener::bind(("127.0.0.1", port))
}

fn should_guard_instance(args: &Args) -> bool {
    args.risol
        && args.screenshot.is_none()
        && args.control.is_none()
        && !args.mcp
        && std::env::var_os("FLOWDRAFT_SELFTEST").is_none()
        && std::env::var_os("FLOWDRAFT_RISOL").is_none()
        && std::env::var_os("FLOWDRAFT_PFD").is_none()
        && std::env::var_os("FLOWDRAFT_LOOK").is_none()
}

fn main() -> eframe::Result<()> {
    // Hidden: a stand-in engine for tests and the self-test (see fake_engine.rs).
    if std::env::args().nth(1).as_deref() == Some("--fake-engine") {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(flowdraft::fake_engine::run(&rest));
    }
    let args = parse_args();
    if args.mcp {
        std::process::exit(run_mcp(&args));
    }
    if let Some((dir, sheet)) = &args.make_icons {
        match flowdraft::brand::write_icon_files(dir, sheet.as_deref()) {
            Ok(files) => {
                for f in files {
                    println!("Wrote {f}");
                }
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(code) = flowsheet_cli(&args) {
        std::process::exit(code);
    }
    if args.export_svg.is_some() || args.export_png.is_some() {
        if let Err(e) = export_cli(&args) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if should_guard_instance(&args) {
        match try_acquire_single_instance(47_391) {
            Ok(listener) => {
                let _ = SINGLE_INSTANCE_LOCK.set(listener);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                eprintln!("RiSol is already running (single-instance guard on port 47391).");
                return Ok(());
            }
            Err(_) => {}
        }
    }
    let shot = args.screenshot.is_some();

    if args.risol {
        // Its own taskbar identity, before any window exists.
        ui::set_app_user_model_id(flowdraft::brand::APP_USER_MODEL_ID);
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(if args.risol { "RiSol" } else { "FlowDraft" })
        .with_inner_size(window_size())
        .with_min_inner_size([760.0, 480.0]);
    if shot {
        // Don't take focus from whatever the person is doing.
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    if args.risol {
        if let Ok(rgba) = flowdraft::brand::render_rgba(64) {
            viewport = viewport.with_icon(egui::IconData { rgba, width: 64, height: 64 });
        }
    }

    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    if shot {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_activate_ignoring_other_apps(false);
        }));
    }

    let risol = args.risol;
    eframe::run_native(
        if risol { "RiSol" } else { "FlowDraft" },
        options,
        Box::new(move |cc| {
            let mut app = ui::DiagramApp::new(cc, args.screenshot, args.open, args.control.map(|p| (p, args.allow_path.clone())));
            if risol {
                app.enter_risol_mode(&cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    )
}

/// The first window size in points; FLOWDRAFT_WINDOW=WxH overrides it (screenshots at laptop sizes).
fn window_size() -> [f32; 2] {
    std::env::var("FLOWDRAFT_WINDOW")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some([w.trim().parse().ok()?, h.trim().parse().ok()?])
        })
        .unwrap_or([1280.0, 800.0])
}
