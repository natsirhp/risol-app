//! Running the RiSol engine as a child process (round 3d stage B).
//!
//! FlowDraft starts `<engine> solve <model.json> <results.json> --events ndjson [--scope S --target ID]`, reads one JSON
//! event per line from its standard output on a thread, and can send control messages on its standard input
//! (`{"type":"abort"}`, `pause`, `continue`). Events of unknown type are kept and logged, never fatal; lines that are not
//! JSON become log text. Exit code 0 = finished (converged or not, see the results), 2 = bad input, 3 = crash.
//!
//! The pieces:
//! * [`parse_event`]: one line -> [`RunEvent`];
//! * [`RunHandle`]: the child process, its reader threads, `abort()` and the timeout;
//! * [`RunState`]: what the events add up to (the message log, the block that is running, the warning count);
//! * [`SolverRun`]: handle + state + files, the object the window and the tools use.
//!
//! Nothing here knows about a window. `docs/flowsheet-model.md` and `docs/engine-handoff.md` describe the protocol.

use crate::contract::{RunSummary, SolverOptions};
use crate::flowsheet::{self, MessageLevel, ResultsFile};
use crate::model::Document;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// How long the engine gets to stop after an abort request before FlowDraft ends the process.
pub const ABORT_GRACE: Duration = Duration::from_secs(10);

// ----------------------------------------------------------------------
// Events
// ----------------------------------------------------------------------

/// One value of a `solve.results.patch`.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    pub object: String,
    pub property: String,
    pub value: Option<f64>,
    pub si_value: Option<f64>,
    pub state: String,
}

/// Something that happened in a run: an event of the protocol, or something FlowDraft noticed about the process.
#[derive(Clone, Debug, PartialEq)]
pub enum RunEvent {
    Started { run_id: String, scope: String, object_count: u64 },
    BlockStarted { block_id: String, index: u64 },
    BlockFinished { block_id: String, status: String, evaluations: u64, wall_time_ms: u64 },
    RecycleIteration { block_id: String, iteration: u64, residual: f64 },
    Warning { code: String, object: String, message: String, severity: MessageLevel },
    ResultsPatch { patches: Vec<Patch> },
    Finished { run_id: String, converged: bool, total_time_ms: u64, warning_count: u64, aborted: bool },
    /// An event type this version does not know; kept as text.
    Unknown { kind: String, raw: String },
    /// A line of the engine's output that is not an event (stderr lines too).
    Output { text: String, stderr: bool },
    /// The process ended (`None` = killed by a signal).
    Exited { code: Option<i32> },
    /// FlowDraft could not start or had to stop the engine.
    Failed { message: String },
    /// One of the two output streams closed (internal).
    Eof,
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn u(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// An id written as a number or as text.
fn id_of(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn level(sev: &str) -> MessageLevel {
    match sev {
        "error" => MessageLevel::Error,
        "warning" => MessageLevel::Warning,
        _ => MessageLevel::Info,
    }
}

/// Parse one line of the engine's standard output.
pub fn parse_event(line: &str) -> RunEvent {
    let line = line.trim();
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return RunEvent::Output { text: line.to_string(), stderr: false };
    };
    let Some(kind) = v.get("type").and_then(Value::as_str) else {
        return RunEvent::Output { text: line.to_string(), stderr: false };
    };
    match kind {
        "solve.started" => RunEvent::Started { run_id: id_of(&v, "runId"), scope: s(&v, "scope"), object_count: u(&v, "objectCount") },
        "solve.block.started" => RunEvent::BlockStarted { block_id: id_of(&v, "blockId"), index: u(&v, "index") },
        "solve.block.finished" => RunEvent::BlockFinished {
            block_id: id_of(&v, "blockId"),
            status: s(&v, "status"),
            evaluations: u(&v, "evaluations"),
            wall_time_ms: u(&v, "wallTimeMs"),
        },
        "solve.recycle.iteration" => RunEvent::RecycleIteration {
            block_id: id_of(&v, "blockId"),
            iteration: u(&v, "iteration"),
            residual: v.get("residual").and_then(Value::as_f64).unwrap_or(f64::NAN),
        },
        "solve.warning" => RunEvent::Warning { code: s(&v, "code"), object: s(&v, "object"), message: s(&v, "message"), severity: level(&s(&v, "severity")) },
        "solve.results.patch" => RunEvent::ResultsPatch {
            patches: v
                .get("patches")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|p| Patch {
                            object: id_of(p, "object"),
                            property: s(p, "property"),
                            value: p.get("value").and_then(Value::as_f64),
                            si_value: p.get("siValue").and_then(Value::as_f64),
                            state: s(p, "state"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        },
        "solve.finished" => RunEvent::Finished {
            run_id: id_of(&v, "runId"),
            converged: v.get("converged").and_then(Value::as_bool).unwrap_or(false),
            total_time_ms: u(&v, "totalTimeMs"),
            warning_count: u(&v, "warningCount"),
            aborted: v.get("aborted").and_then(Value::as_bool).unwrap_or(false),
        },
        other => RunEvent::Unknown { kind: other.to_string(), raw: line.to_string() },
    }
}

// ----------------------------------------------------------------------
// The command line
// ----------------------------------------------------------------------

/// What a run covers: the whole project, one flowsheet (page), or one block with everything upstream of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    pub kind: String,
    pub target: Option<String>,
}

impl Default for Scope {
    fn default() -> Self {
        Self { kind: "project".into(), target: None }
    }
}

impl Scope {
    pub fn parse(kind: &str, target: Option<&str>) -> Result<Self, String> {
        match kind {
            "project" | "flowsheet" => Ok(Self { kind: kind.into(), target: target.map(str::to_string) }),
            "block" => match target {
                Some(t) if !t.trim().is_empty() => Ok(Self { kind: "block".into(), target: Some(t.trim().to_string()) }),
                _ => Err("A run with scope \"block\" needs a target block id.".into()),
            },
            other => Err(format!("Unknown scope \"{other}\" (use project, flowsheet or block).")),
        }
    }
}

/// Split a command line into words; double quotes keep spaces inside a word.
pub fn split_command(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// The argument list for a run: the solver command with `{model}` and `{results}` filled in, then
/// `--events ndjson` and the scope unless the command has them already.
pub fn build_args(template: &str, model: &Path, results: &Path, scope: &Scope) -> Result<Vec<String>, String> {
    if template.trim().is_empty() {
        return Err("No solver command is set. Choose Process > Solver settings first.".into());
    }
    let mut args = split_command(&flowsheet::expand_command(template, model, results));
    if !args.iter().any(|a| a == "--events") {
        args.push("--events".into());
        args.push("ndjson".into());
    }
    if !args.iter().any(|a| a == "--scope") && (scope.kind != "project" || scope.target.is_some()) {
        args.push("--scope".into());
        args.push(scope.kind.clone());
        if let Some(t) = &scope.target {
            args.push("--target".into());
            args.push(t.clone());
        }
    }
    Ok(args)
}


// ----------------------------------------------------------------------
// The RiSol launcher (round 7): the default solver command, the demo engine, the connection test
// ----------------------------------------------------------------------

/// The arguments RiSol's launcher takes to solve a model (`engine/bin/risol.cmd run MODEL --out RESULTS`).
pub const RISOL_RUN_ARGS: &str = "run {model} --out {results}";

/// Where the launcher is, relative to FlowDraft's `app/` folder (shown when it cannot be found).
pub const LAUNCHER_RELATIVE: &str = "..\\engine\\bin\\risol.cmd";

fn launcher_file_name() -> &'static str {
    if cfg!(windows) {
        "risol.cmd"
    } else {
        "risol"
    }
}

/// Find RiSol's launcher: the `RISOL_LAUNCHER` environment variable, else `engine/bin/risol.cmd` in the folders above the program
/// or above the working folder (so `..\engine\bin\risol.cmd` from `app/` works for a build in `app/target/`).
pub fn find_launcher() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RISOL_LAUNCHER").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let mut starts: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        starts.push(d);
    }
    if let Ok(d) = std::env::current_dir() {
        starts.push(d);
    }
    for start in starts {
        for dir in start.ancestors() {
            let candidate = dir.join("engine").join("bin").join(launcher_file_name());
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The solver command that runs `launcher`.
pub fn risol_command(launcher: &Path) -> String {
    format!("\"{}\" {RISOL_RUN_ARGS}", launcher.display())
}

/// The default solver command: RiSol's launcher where it can be found, else its relative path (the Solver dialog says it is missing).
pub fn default_command() -> String {
    match find_launcher() {
        Some(p) => risol_command(&p),
        None => format!("{LAUNCHER_RELATIVE} {RISOL_RUN_ARGS}"),
    }
}

/// The command of the built-in demo engine (`flowdraft --fake-engine`): canned results, for trying the window without RiSol.
pub fn demo_command() -> String {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "flowdraft".into());
    format!("\"{exe}\" --fake-engine solve {{model}} {{results}}")
}

/// Which engine a solver command runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    /// RiSol's launcher.
    RiSol,
    /// The built-in demo engine (not a simulator).
    Demo,
    /// Anything else the person typed.
    Custom,
}

impl EngineKind {
    pub fn label(&self) -> &'static str {
        match self {
            EngineKind::RiSol => "RiSol",
            EngineKind::Demo => "Demo engine (canned results, not a simulator)",
            EngineKind::Custom => "Custom command",
        }
    }
}

pub fn engine_kind(command: &str) -> EngineKind {
    if command.contains("--fake-engine") {
        return EngineKind::Demo;
    }
    let first = split_command(command).into_iter().next().unwrap_or_default().replace('\\', "/").to_lowercase();
    let file = first.rsplit('/').next().unwrap_or("");
    if file.starts_with("risol") {
        EngineKind::RiSol
    } else {
        EngineKind::Custom
    }
}

/// The command that asks the engine of `command` for its version: the program part of the command (up to `run`, `solve` or the first
/// `{placeholder}`) followed by `--version`. A launcher given by a relative path that does not exist from here is looked up with [`find_launcher`].
pub fn version_args(command: &str) -> Result<Vec<String>, String> {
    if engine_kind(command) == EngineKind::Demo {
        return Err("The demo engine is built into FlowDraft; there is nothing to connect to.".into());
    }
    let words = split_command(command);
    let mut program: Vec<String> = words.into_iter().take_while(|w| w != "run" && w != "solve" && !w.contains('{')).collect();
    if program.is_empty() {
        return Err("The solver command is empty.".into());
    }
    if engine_kind(command) == EngineKind::RiSol && program.len() == 1 && Path::new(&program[0]).is_relative() && !Path::new(&program[0]).is_file() {
        if let Some(found) = find_launcher() {
            program[0] = found.display().to_string();
        }
    }
    program.push("--version".into());
    Ok(program)
}

/// A RiSol command whose launcher is a relative path that does not exist from here is pointed at the launcher [`find_launcher`] finds.
pub fn resolve_launcher(args: &mut [String]) {
    let Some(first) = args.first_mut() else { return };
    let looks_like_risol = first.replace('\\', "/").to_lowercase().rsplit('/').next().is_some_and(|f| f.starts_with("risol"));
    if looks_like_risol && Path::new(first.as_str()).is_relative() && !Path::new(first.as_str()).is_file() {
        if let Some(p) = find_launcher() {
            *first = p.display().to_string();
        }
    }
}

/// What the connection test found.
#[derive(Clone, Debug, PartialEq)]
pub struct ConnectionInfo {
    pub ok: bool,
    /// The first line of the answer ("RiSol 0.3.0 (engine stage E3)") or what went wrong, short.
    pub title: String,
    /// The rest of the answer: contract versions, property packages with their status.
    pub details: Vec<String>,
}

/// Run `<engine> --version` and report. Blocks for up to `timeout`; call it from a thread.
pub fn test_connection(command: &str, timeout: Duration) -> ConnectionInfo {
    let fail = |title: String, details: Vec<String>| ConnectionInfo { ok: false, title, details };
    let args = match version_args(command) {
        Ok(a) => a,
        Err(e) => return fail(e, Vec::new()),
    };
    let (program, rest) = args.split_first().expect("version_args is never empty");
    let mut cmd = Command::new(program);
    cmd.args(rest).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(format!("Could not start \"{program}\": {e}"), vec!["Check the command in Solver settings (the launcher file must exist).".into()]),
    };
    let (tx, rx) = channel::<(bool, String)>();
    for (is_err, pipe) in [(false, child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>)), (true, child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>))] {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut p) = pipe {
                let _ = std::io::Read::read_to_string(&mut p, &mut text);
            }
            let _ = tx.send((is_err, text));
        });
    }
    drop(tx);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return fail(format!("No answer from \"{program}\" after {} s.", timeout.as_secs()), vec!["The engine did not respond; is its Python installation working?".into()]);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return fail(format!("Could not wait for \"{program}\": {e}"), Vec::new()),
        }
    };
    let (mut out, mut err) = (String::new(), String::new());
    while let Ok((is_err, text)) = rx.recv_timeout(Duration::from_secs(5)) {
        if is_err {
            err = text;
        } else {
            out = text;
        }
    }
    let lines = |t: &str| t.lines().map(|l| l.trim_end().to_string()).filter(|l| !l.trim().is_empty()).collect::<Vec<_>>();
    let (out_lines, err_lines) = (lines(&out), lines(&err));
    if status.success() && out_lines.first().is_some_and(|l| l.starts_with("RiSol")) {
        return ConnectionInfo { ok: true, title: out_lines[0].clone(), details: out_lines[1..].to_vec() };
    }
    let code = status.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into());
    let mut details: Vec<String> = err_lines.into_iter().chain(out_lines).take(8).collect();
    if details.is_empty() {
        details.push("The program printed nothing.".into());
    }
    if status.code() == Some(9) {
        details.push("Exit code 9: the launcher could not start Python. Set RISOL_PYTHON or edit engine\\bin\\risol.config.".into());
    }
    fail(format!("\"{program}\" ended with exit code {code} and did not answer like RiSol."), details)
}

// ----------------------------------------------------------------------
// The child process
// ----------------------------------------------------------------------

/// A running engine process. Events arrive through [`RunHandle::poll`].
pub struct RunHandle {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<RunEvent>,
    eofs: u8,
    started: Instant,
    timeout: Option<Duration>,
    abort_sent: Option<Instant>,
    killed: bool,
    done: bool,
}

fn read_lines(reader: impl std::io::Read + Send + 'static, tx: Sender<RunEvent>, stderr: bool) {
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let ev = if stderr { RunEvent::Output { text: line.trim().to_string(), stderr: true } } else { parse_event(&line) };
            if tx.send(ev).is_err() {
                return;
            }
        }
        let _ = tx.send(RunEvent::Eof);
    });
}

impl RunHandle {
    /// Start the process. `timeout` ends the run if the engine takes longer.
    pub fn spawn(args: &[String], timeout: Option<Duration>) -> Result<Self, String> {
        let (program, rest) = args.split_first().ok_or("The solver command is empty.")?;
        let mut cmd = Command::new(program);
        cmd.args(rest).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // no console window
        }
        let mut child = cmd.spawn().map_err(|e| format!("Could not start the solver \"{program}\": {e}"))?;
        let (tx, rx) = channel();
        read_lines(child.stdout.take().ok_or("no standard output")?, tx.clone(), false);
        read_lines(child.stderr.take().ok_or("no standard error")?, tx, true);
        let stdin = child.stdin.take();
        Ok(Self { child, stdin, rx, eofs: 0, started: Instant::now(), timeout, abort_sent: None, killed: false, done: false })
    }

    /// Send a control message (`abort`, `pause`, `continue`) on the engine's standard input.
    pub fn send(&mut self, kind: &str) -> bool {
        let Some(w) = self.stdin.as_mut() else { return false };
        writeln!(w, "{{\"type\":\"{kind}\"}}").and_then(|_| w.flush()).is_ok()
    }

    /// Ask the engine to stop. It should write what it has and exit; if it has not stopped after [`ABORT_GRACE`]
    /// FlowDraft ends the process.
    pub fn abort(&mut self) -> bool {
        if self.done || self.abort_sent.is_some() {
            return false;
        }
        self.abort_sent = Some(Instant::now());
        if !self.send("abort") {
            self.kill();
        }
        true
    }

    fn kill(&mut self) {
        if !self.killed {
            self.killed = true;
            let _ = self.child.kill();
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Everything that arrived since the last call, in order. Ends with `Exited` once the process is over.
    pub fn poll(&mut self) -> Vec<RunEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            if ev == RunEvent::Eof {
                self.eofs += 1;
            } else {
                out.push(ev);
            }
        }
        if self.done {
            return out;
        }
        if !self.killed {
            if let Some(limit) = self.timeout {
                if self.started.elapsed() > limit {
                    self.kill();
                    out.push(RunEvent::Failed { message: format!("The run took longer than the timeout ({} s) and was stopped.", limit.as_secs_f64()) });
                }
            }
            if self.abort_sent.is_some_and(|t| t.elapsed() > ABORT_GRACE) {
                self.kill();
                out.push(RunEvent::Failed { message: "The engine did not stop after the abort request and was ended.".into() });
            }
        }
        if self.eofs >= 2 {
            let code = self.child.wait().ok().and_then(|st| st.code());
            self.done = true;
            self.stdin = None;
            out.push(RunEvent::Exited { code });
        }
        out
    }
}

impl Drop for RunHandle {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

// ----------------------------------------------------------------------
// What the events add up to
// ----------------------------------------------------------------------

/// Is this a line about the whole run (start, finish, abort) rather than about one object? Those carry the path "Run".
pub fn is_run_level_line(text: &str) -> bool {
    let t = text.trim_start();
    ["Starting:", "Run started", "Run finished", "Run aborted", "Aborted", "Abort requested", "Engine exited", "RiSol exited", "Results applied"]
        .iter()
        .any(|p| t.starts_with(p))
}

/// Warnings and errors in log lines, by their codes: `[W-…]` is a warning, `[E-…]` an error (R24-C).
pub fn count_log_codes<'a>(lines: impl Iterator<Item = &'a str>) -> (usize, usize) {
    let mut w = 0;
    let mut e = 0;
    for l in lines {
        w += l.matches("[W-").count();
        e += l.matches("[E-").count();
    }
    (w, e)
}

/// R31: the codes of the log lines that are warnings or errors; an information line keeps its code
/// ([E-KNOWNISSUE] is an engine note, not an error) but is not counted.
pub fn count_log_lines(lines: &[LogLine]) -> (usize, usize) {
    count_log_codes(lines.iter().filter(|l| l.level != MessageLevel::Info).map(|l| l.text.as_str()))
}

/// One line of the message log.
#[derive(Clone, Debug, PartialEq)]
pub struct LogLine {
    /// Milliseconds since the run started.
    pub t_ms: u64,
    pub level: MessageLevel,
    pub text: String,
}

/// The end of a run as the engine reported it.
#[derive(Clone, Debug, PartialEq)]
pub struct FinishInfo {
    pub converged: bool,
    pub aborted: bool,
    pub total_time_ms: u64,
    pub warning_count: u64,
}

/// The accumulated state of a run: the log, the block that is being solved, counts.
#[derive(Clone, Debug, Default)]
pub struct RunState {
    pub log: Vec<LogLine>,
    /// Block id -> tag, for readable log lines.
    pub names: BTreeMap<String, String>,
    /// Ids of the blocks that have started and not finished.
    pub running: Vec<String>,
    /// Block id -> the status its last `solve.block.finished` reported.
    pub block_status: BTreeMap<String, String>,
    /// `solve.warning` events with severity warning or error.
    pub warnings: usize,
    pub errors: usize,
    pub patches: Vec<Patch>,
    pub finished: Option<FinishInfo>,
    /// `Some(code)` once the process has ended.
    pub exit: Option<Option<i32>>,
    pub started: bool,
    pub active: bool,
    /// An abort was asked for.
    pub abort_requested: bool,
}

impl RunState {
    pub fn new(names: BTreeMap<String, String>) -> Self {
        Self { names, active: true, ..Default::default() }
    }

    fn name(&self, id: &str) -> String {
        self.names.get(id).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("block {id}"))
    }

    /// R25: how far a run is - blocks finished, blocks in the run, and the block being solved now.
    pub fn progress(&self) -> (usize, usize, Option<String>) {
        let total = self.names.len().max(self.block_status.len());
        let current = self.running.last().map(|b| self.name(b).to_string());
        (self.block_status.len().min(total), total, current)
    }

    /// One line for the status bar: "Solving P-101 - 3 of 29 blocks".
    pub fn progress_text(&self) -> String {
        let (done, total, current) = self.progress();
        match current {
            Some(b) => format!("Solving {b} - {done} of {total} blocks"),
            None => format!("Running - {done} of {total} blocks"),
        }
    }

    pub fn push(&mut self, t_ms: u64, level: MessageLevel, text: impl Into<String>) {
        self.log.push(LogLine { t_ms, level, text: text.into() });
    }

    /// Add one event: update the counts and write the log line(s) it deserves.
    pub fn feed(&mut self, ev: &RunEvent, t_ms: u64) {
        use MessageLevel::{Error, Info, Warning};
        match ev {
            RunEvent::Started { scope, object_count, .. } => {
                self.started = true;
                self.push(t_ms, Info, format!("Run started ({scope}, {object_count} object(s))."));
            }
            RunEvent::BlockStarted { block_id, .. } => {
                if !self.running.contains(block_id) {
                    self.running.push(block_id.clone());
                }
                self.push(t_ms, Info, format!("Solving {}…", self.name(block_id)));
            }
            RunEvent::BlockFinished { block_id, status, evaluations, wall_time_ms } => {
                self.running.retain(|b| b != block_id);
                self.block_status.insert(block_id.clone(), status.clone());
                let lvl = match status.as_str() {
                    "failed" => Error,
                    "approximate" | "skipped" => Warning,
                    _ => Info,
                };
                self.push(t_ms, lvl, format!("{}: {status} ({evaluations} evaluation(s), {wall_time_ms} ms).", self.name(block_id)));
            }
            RunEvent::RecycleIteration { block_id, iteration, residual } => {
                self.push(t_ms, Info, format!("Recycle loop at {}: iteration {iteration}, residual {residual:.3e}.", self.name(block_id)));
            }
            RunEvent::Warning { code, object, message, severity } => {
                match severity {
                    MessageLevel::Warning => self.warnings += 1,
                    MessageLevel::Error => {
                        self.warnings += 1;
                        self.errors += 1;
                    }
                    MessageLevel::Info => {}
                }
                let who = if object.is_empty() { String::new() } else { format!("{object}: ") };
                let text = if message.starts_with(&who) { message.clone() } else { format!("{who}{message}") };
                self.push(t_ms, *severity, if code.is_empty() { text } else { format!("[{code}] {text}") });
            }
            RunEvent::ResultsPatch { patches } => {
                self.patches.extend(patches.iter().cloned());
                self.push(t_ms, Info, format!("Intermediate results for {} value(s).", patches.len()));
            }
            RunEvent::Finished { converged, aborted, total_time_ms, warning_count, .. } => {
                self.finished = Some(FinishInfo { converged: *converged, aborted: *aborted, total_time_ms: *total_time_ms, warning_count: *warning_count });
                self.running.clear();
                let (lvl, what) = if *aborted {
                    (Warning, "aborted")
                } else if *converged {
                    (Info, "finished, converged")
                } else {
                    (Warning, "finished, not converged")
                };
                self.push(t_ms, lvl, format!("Run {what} in {:.2} s, {warning_count} warning(s).", *total_time_ms as f64 / 1000.0));
            }
            RunEvent::Unknown { kind, raw } => {
                let shown: String = raw.chars().take(160).collect();
                self.push(t_ms, Info, format!("({kind}) {shown}"));
            }
            RunEvent::Output { text, stderr } => self.push(t_ms, if *stderr { Warning } else { Info }, text.clone()),
            RunEvent::Failed { message } => {
                self.errors += 1;
                self.push(t_ms, Error, message.clone());
            }
            RunEvent::Exited { code } => {
                self.exit = Some(*code);
                self.active = false;
                self.running.clear();
                match code {
                    Some(0) if self.finished.is_some() => {}
                    Some(0) => self.push(t_ms, Warning, "The engine ended without reporting that the run finished."),
                    Some(2) => {
                        self.errors += 1;
                        self.push(t_ms, Error, "The engine stopped with exit code 2: it did not accept the model (bad input).");
                    }
                    Some(3) => {
                        self.errors += 1;
                        self.push(t_ms, Error, "The engine stopped with exit code 3: it crashed.");
                    }
                    Some(c) => {
                        self.errors += 1;
                        self.push(t_ms, Error, format!("The engine stopped with exit code {c}."));
                    }
                    None => {
                        self.errors += 1;
                        self.push(t_ms, Error, "The engine was ended before it finished.");
                    }
                }
            }
            RunEvent::Eof => {}
        }
    }
}

// ----------------------------------------------------------------------
// A run: process + state + files
// ----------------------------------------------------------------------

/// The result of a run, available once the process has ended.
#[derive(Debug)]
pub struct RunOutcome {
    pub exit_code: Option<i32>,
    pub finished: Option<FinishInfo>,
    /// The engine wrote results and the run was not aborted: the file, read.
    pub results: Option<ResultsFile>,
    /// A problem reading the results file.
    pub results_error: Option<String>,
    pub aborted: bool,
}

impl RunOutcome {
    pub fn summary(&self, state: &RunState) -> Value {
        let run: Option<&RunSummary> = self.results.as_ref().and_then(|r| r.run.as_ref());
        serde_json::json!({
            "finished": self.finished.is_some(),
            "converged": self.finished.as_ref().map(|f| f.converged).unwrap_or(false),
            "aborted": self.aborted,
            "exit_code": self.exit_code,
            "iterations": run.map(|r| r.iterations),
            "wall_time_ms": self.finished.as_ref().map(|f| f.total_time_ms),
            "warnings": state.warnings,
            "errors": state.errors,
            "results": self.results.as_ref().map(|r| format!("{:?}", r.status).to_lowercase()),
            "results_error": self.results_error,
        })
    }
}

/// The engine run of a document: starts the process, collects events, hands over the results once.
#[derive(Default)]
pub struct SolverRun {
    handle: Option<RunHandle>,
    pub state: RunState,
    pub model_path: Option<PathBuf>,
    pub results_path: Option<PathBuf>,
    clock: Option<Instant>,
    outcome: Option<RunOutcome>,
    /// The summary of the last finished run (kept for `get_run_log`).
    pub last_summary: Option<Value>,
}

impl SolverRun {
    pub fn is_running(&self) -> bool {
        self.handle.is_some()
    }

    /// Export the model of `doc`, start the engine and begin collecting events. A previous run's log is replaced.
    pub fn start(&mut self, template: &str, doc: &Document, options: &SolverOptions, scope: Scope, dir: &Path) -> Result<(), String> {
        if self.is_running() {
            return Err("A solver run is already in progress.".into());
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        let (model_path, results_path) = (dir.join("model.json"), dir.join("results.json"));
        let page_only = if scope.kind == "flowsheet" {
            scope.target.as_deref().and_then(|s| s.parse::<usize>().ok())
        } else {
            None
        };
        let model = flowsheet::export_model(doc, page_only)?;
        std::fs::write(&model_path, model.to_json()?).map_err(|e| format!("Could not write {}: {e}", model_path.display()))?;
        let _ = std::fs::remove_file(&results_path);
        let mut args = build_args(template, &model_path, &results_path, &scope)?;
        resolve_launcher(&mut args);
        let timeout = (options.timeout_seconds.is_finite() && options.timeout_seconds > 0.0).then(|| Duration::from_secs_f64(options.timeout_seconds));
        let names = model.blocks.iter().map(|b| (b.id.clone(), b.tag.clone())).collect();
        self.state = RunState::new(names);
        self.outcome = None;
        self.clock = Some(Instant::now());
        self.model_path = Some(model_path);
        self.results_path = Some(results_path);
        match RunHandle::spawn(&args, timeout) {
            Ok(h) => {
                self.handle = Some(h);
                // R31: no command line or temp paths in the log a user reads (FLOWDRAFT_LOG_COMMAND=1 shows them)
                let detail = if std::env::var_os("FLOWDRAFT_LOG_COMMAND").is_some() { format!(" {}", args.join(" ")) } else { String::new() };
                self.state.push(0, MessageLevel::Info, format!("Starting: the RiSol engine…{detail}"));
                Ok(())
            }
            Err(e) => {
                self.state.active = false;
                self.state.push(0, MessageLevel::Error, e.clone());
                self.state.errors += 1;
                Err(e)
            }
        }
    }

    fn t_ms(&self) -> u64 {
        self.clock.map(|c| c.elapsed().as_millis() as u64).unwrap_or(0)
    }

    /// Collect new events into the state; returns them. When the process has ended the outcome becomes available.
    pub fn poll(&mut self) -> Vec<RunEvent> {
        let Some(h) = self.handle.as_mut() else { return Vec::new() };
        let events = h.poll();
        let t = self.t_ms();
        for ev in &events {
            self.state.feed(ev, t);
            if let RunEvent::Exited { code } = ev {
                self.finish(*code);
            }
        }
        if self.handle.as_ref().is_some_and(RunHandle::is_done) {
            self.handle = None;
        }
        events
    }

    fn finish(&mut self, code: Option<i32>) {
        let finished = self.state.finished.clone();
        let aborted = finished.as_ref().is_some_and(|f| f.aborted) || (self.state.abort_requested && finished.is_none());
        let (mut results, mut results_error) = (None, None);
        if code == Some(0) && finished.is_some() && !aborted {
            match self.results_path.as_ref().map(|p| std::fs::read_to_string(p).map_err(|e| format!("Could not read the results file {}: {e}", p.display())).and_then(|t| ResultsFile::from_json(&t))) {
                Some(Ok(r)) => {
                    if r.run.as_ref().is_some_and(|r| r.aborted) {
                        self.state.push(self.t_ms(), MessageLevel::Warning, "The results file says the run was aborted; it was not applied.");
                    } else {
                        results = Some(r);
                    }
                }
                Some(Err(e)) => {
                    self.state.push(self.t_ms(), MessageLevel::Error, e.clone());
                    self.state.errors += 1;
                    results_error = Some(e);
                }
                None => {}
            }
        } else if aborted {
            self.state.push(self.t_ms(), MessageLevel::Warning, "The run was aborted; no results were applied.");
        }
        let outcome = RunOutcome { exit_code: code, finished, results, results_error, aborted };
        self.last_summary = Some(outcome.summary(&self.state));
        self.outcome = Some(outcome);
    }

    /// Ask the engine to stop (see [`RunHandle::abort`]).
    pub fn abort(&mut self) -> bool {
        let Some(h) = self.handle.as_mut() else { return false };
        let sent = h.abort();
        if sent {
            self.state.abort_requested = true;
            let t = self.t_ms();
            self.state.push(t, MessageLevel::Warning, "Abort requested.");
        }
        sent
    }

    pub fn pause(&mut self, on: bool) -> bool {
        self.handle.as_mut().is_some_and(|h| h.send(if on { "pause" } else { "continue" }))
    }

    /// The outcome of the run that just ended (once).
    pub fn take_outcome(&mut self) -> Option<RunOutcome> {
        self.outcome.take()
    }

    /// Start and wait for the end (no window): used by the tools.
    pub fn run_blocking(&mut self, template: &str, doc: &Document, options: &SolverOptions, scope: Scope, dir: &Path) -> Result<RunOutcome, String> {
        self.start(template, doc, options, scope, dir)?;
        loop {
            self.poll();
            if let Some(o) = self.take_outcome() {
                return Ok(o);
            }
            if !self.is_running() {
                return Err("The engine run ended without an outcome.".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// The solver command and the run it belongs to.
#[derive(Default)]
pub struct SolverSetup {
    pub command: String,
    pub run: SolverRun,
}

/// A fresh scratch folder for one run (model and results files).
pub fn run_dir() -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!("flowdraft-run-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_command_runs_risol_and_is_classified() {
        let c = risol_command(Path::new(r"C:\Work Folder\engine\bin\risol.cmd"));
        assert_eq!(c, r#""C:\Work Folder\engine\bin\risol.cmd" run {model} --out {results}"#);
        assert_eq!(engine_kind(&c), EngineKind::RiSol);
        assert_eq!(engine_kind(&default_command()), EngineKind::RiSol);
        assert_eq!(engine_kind(&demo_command()), EngineKind::Demo);
        assert_eq!(engine_kind("python solve.py {model} {results}"), EngineKind::Custom);
        assert_eq!(engine_kind(""), EngineKind::Custom);
        // the model and results paths are quoted into the arguments, and the events flag is added
        let args = build_args(&c, Path::new(r"C:\tmp dir\m.json"), Path::new(r"C:\tmp dir\r.json"), &Scope::default()).unwrap();
        assert_eq!(args[1..4], ["run".to_string(), r"C:\tmp dir\m.json".to_string(), "--out".to_string()]);
        assert!(args.ends_with(&["--events".to_string(), "ndjson".to_string()]));
    }

    #[test]
    fn the_version_command_is_the_program_part_of_the_solver_command() {
        let a = version_args(r#""C:\x y\risol.cmd" run {model} --out {results}"#).unwrap();
        assert_eq!(a, vec![r"C:\x y\risol.cmd".to_string(), "--version".to_string()]);
        let a = version_args(r#"python -m risol solve {model} {results}"#).unwrap();
        assert_eq!(a, vec!["python".to_string(), "-m".to_string(), "risol".to_string(), "--version".to_string()]);
        assert!(version_args(&demo_command()).unwrap_err().contains("demo engine"));
        assert!(version_args("").is_err());
        // a program that does not exist is reported, not hung on
        let info = test_connection(r#""C:\no such folder\risol-missing.cmd" run {model} --out {results}"#, Duration::from_secs(5));
        assert!(!info.ok && !info.title.is_empty());
    }

    /// A recorded transcript of the real engine (stage E1) for the worked example, with one event type this version does not know.
    const TRANSCRIPT: &str = r#"{"type": "solve.started", "runId": "run-123", "scope": "project", "objectCount": 11}
{"type": "solve.warning", "code": "W-RANGE", "object": "environment", "message": "package suitability = polar components (water)", "severity": "warning"}
{"type": "solve.block.started", "blockId": "2", "index": 0}
{"type": "solve.block.finished", "blockId": "2", "status": "solved", "evaluations": 1, "wallTimeMs": 3}
{"type": "solve.block.started", "blockId": "3", "index": 1}
{"type": "solve.recycle.iteration", "blockId": "3", "iteration": 1, "residual": 0.5}
{"type": "solve.column.iteration", "blockId": "3", "iteration": 1, "residual": 0.1}
{"type": "solve.block.finished", "blockId": "3", "status": "approximate", "evaluations": 5, "wallTimeMs": 12}
{"type": "solve.results.patch", "patches": [{"object": "8", "property": "temperature", "value": 300.0, "siValue": 300.0, "state": "calculated_locked"}]}
engine says hello
{"type": "solve.block.started", "blockId": "4", "index": 2}
{"type": "solve.block.finished", "blockId": "4", "status": "failed", "evaluations": 2, "wallTimeMs": 1}
{"type": "solve.finished", "runId": "run-123", "converged": false, "totalTimeMs": 250, "warningCount": 1}"#;

    #[test]
    fn a_recorded_transcript_parses_and_adds_up() {
        let names: BTreeMap<String, String> = [("2", "Feed"), ("3", "P-101"), ("4", "E-101")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        let mut st = RunState::new(names);
        let events: Vec<RunEvent> = TRANSCRIPT.lines().map(parse_event).collect();
        assert_eq!(events.len(), 13);
        assert!(matches!(&events[0], RunEvent::Started { run_id, scope, object_count: 11 } if run_id == "run-123" && scope == "project"));
        assert!(matches!(&events[6], RunEvent::Unknown { kind, .. } if kind == "solve.column.iteration"), "unknown types are kept, not fatal");
        assert!(matches!(&events[8], RunEvent::ResultsPatch { patches } if patches.len() == 1 && patches[0].property == "temperature" && patches[0].si_value == Some(300.0)));
        assert!(matches!(&events[9], RunEvent::Output { text, stderr: false } if text == "engine says hello"));
        for (i, e) in events.iter().enumerate() {
            st.feed(e, i as u64 * 10);
            if i == 4 {
                assert_eq!(st.running, ["3"], "the block that is being solved is known while it runs");
            }
        }
        st.feed(&RunEvent::Exited { code: Some(0) }, 130);
        assert!(st.running.is_empty() && !st.active && st.exit == Some(Some(0)));
        assert_eq!(st.warnings, 1);
        assert_eq!(st.block_status["3"], "approximate");
        // R25: progress counts finished blocks out of the run's blocks
        let (done, total, _) = st.progress();
        assert!(done <= total && total == 3, "{done} of {total}");
        let fin = st.finished.clone().unwrap();
        assert_eq!((fin.converged, fin.aborted, fin.total_time_ms, fin.warning_count), (false, false, 250, 1));
        // the log is readable and in order
        let texts: Vec<&str> = st.log.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts[0], "Run started (project, 11 object(s)).");
        assert!(texts[1].starts_with("[W-RANGE] environment: package suitability"), "{}", texts[1]);
        assert_eq!(texts[2], "Solving Feed…");
        assert!(texts.contains(&"P-101: approximate (5 evaluation(s), 12 ms)."));
        assert!(texts.iter().any(|t| t.starts_with("(solve.column.iteration)")));
        assert!(texts.contains(&"engine says hello"));
        assert!(texts.last().unwrap().starts_with("Run finished, not converged in 0.25 s"));
        let levels: Vec<MessageLevel> = st.log.iter().map(|l| l.level).collect();
        assert_eq!(levels[1], MessageLevel::Warning);
        assert!(st.log.iter().any(|l| l.level == MessageLevel::Error && l.text.starts_with("E-101: failed")));
        assert!(st.log.windows(2).all(|w| w[0].t_ms <= w[1].t_ms));
    }

    #[test]
    fn bad_lines_and_exit_codes_are_reported_not_fatal() {
        assert!(matches!(parse_event("{ not json"), RunEvent::Output { .. }));
        assert!(matches!(parse_event(r#"{"no":"type"}"#), RunEvent::Output { .. }));
        assert!(matches!(parse_event(r#"{"type":"solve.started"}"#), RunEvent::Started { object_count: 0, .. }), "missing fields default");
        assert!(matches!(parse_event(r#"{"type":"solve.block.started","blockId":7,"index":1}"#), RunEvent::BlockStarted { block_id, .. } if block_id == "7"), "numeric ids are accepted");
        for (code, text) in [(2, "bad input"), (3, "crashed"), (9, "exit code 9")] {
            let mut st = RunState::default();
            st.feed(&RunEvent::Exited { code: Some(code) }, 5);
            assert_eq!(st.log.last().unwrap().level, MessageLevel::Error);
            assert!(st.log.last().unwrap().text.contains(text), "{}", st.log.last().unwrap().text);
        }
        let mut st = RunState::default();
        st.feed(&RunEvent::Exited { code: Some(0) }, 1);
        assert_eq!(st.log.last().unwrap().level, MessageLevel::Warning, "exit 0 without solve.finished is worth a warning");
        let mut st = RunState::default();
        st.feed(&RunEvent::Failed { message: "timed out".into() }, 1);
        assert_eq!((st.errors, st.log[0].level), (1, MessageLevel::Error));
    }

    #[test]
    fn command_lines_are_split_and_completed() {
        assert_eq!(split_command(r#"python -m risol solve "C:\a b\m.json" r.json"#), ["python", "-m", "risol", "solve", r"C:\a b\m.json", "r.json"]);
        assert_eq!(split_command("  a   b "), ["a", "b"]);
        assert!(split_command("  ").is_empty());
        let (m, r) = (Path::new("m.json"), Path::new("r.json"));
        let a = build_args("risol solve {model} {results}", m, r, &Scope::default()).unwrap();
        assert_eq!(a, ["risol", "solve", "m.json", "r.json", "--events", "ndjson"]);
        let a = build_args("risol solve", m, r, &Scope::parse("block", Some("5")).unwrap()).unwrap();
        assert_eq!(a, ["risol", "solve", "m.json", "r.json", "--events", "ndjson", "--scope", "block", "--target", "5"]);
        let a = build_args("risol solve {model} {results} --events ndjson", m, r, &Scope::default()).unwrap();
        assert_eq!(a.iter().filter(|x| *x == "--events").count(), 1);
        assert!(build_args(" ", m, r, &Scope::default()).unwrap_err().contains("No solver command"));
        assert!(Scope::parse("block", None).is_err() && Scope::parse("galaxy", None).is_err());
    }

    #[test]
    fn a_missing_program_is_a_clear_error() {
        let e = RunHandle::spawn(&["definitely-not-a-program-xyz".to_string()], None).err().unwrap();
        assert!(e.contains("Could not start the solver"), "{e}");
    }
}
