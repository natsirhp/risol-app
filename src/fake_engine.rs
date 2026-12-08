//! A stand-in for the RiSol engine, for tests and the self-test (round 3d stage B). Hidden command line:
//!
//! `flowdraft --fake-engine solve MODEL RESULTS [--events ndjson] [--scope project|flowsheet|block --target ID]`
//!
//! It speaks the same protocol as the engine: it prints a canned event transcript (with short delays, so a run
//! can be watched and aborted), writes a results file with made-up numbers for **any** model (every material
//! stream and every block of the model gets values), and honours `{"type":"abort"}` / `pause` / `continue` on
//! its standard input. After an abort it writes the results solved so far, with `run.aborted = true`, and exits 0.
//! Exit codes as for the engine: 0 finished, 2 bad input. No thermodynamics: do not believe the numbers.
//!
//! `--delay-ms N` (or the environment variable `FLOWDRAFT_FAKE_DELAY_MS`) sets the pause per step (default 40).

use crate::contract::{RunSummary, RunWarning};
use crate::flowsheet::{BlockResult, MessageLevel, ModelFile, ResultStatus, ResultsFile, StreamResult};
use crate::process::{StreamRole, UnitOpKind};
use serde_json::json;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn emit(events: bool, v: serde_json::Value) {
    if events {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    }
}

/// Made-up results for a model: specified numbers are kept, the rest filled in so that every stream and block has values.
pub fn fake_results(model: &ModelFile, solved_blocks: &[String]) -> ResultsFile {
    let mut r = ResultsFile::new(ResultStatus::Converged);
    let ncomp = model.components.len().max(1);
    let mut done: Vec<(String, StreamResult)> = Vec::new();
    // Streams in model order; an unspecified stream copies the stream that enters its source block.
    for _pass in 0..model.streams.len().max(1) {
        for st in model.streams.iter().filter(|s| s.role == StreamRole::Material) {
            if done.iter().any(|(id, _)| *id == st.id) {
                continue;
            }
            let upstream = st.from.as_ref().and_then(|f| model.streams.iter().find(|u| u.to.as_ref().is_some_and(|t| t.block == f.block) && u.role == StreamRole::Material));
            let up = upstream.and_then(|u| done.iter().find(|(id, _)| *id == u.id).map(|(_, r)| r.clone()));
            if upstream.is_some() && up.is_none() && st.specs == Default::default() {
                continue; // wait for the upstream stream
            }
            let sp = &st.specs;
            let base = up.unwrap_or_default();
            let mut res = StreamResult {
                t: sp.t.or(base.t).or(Some(300.0 + 5.0 * done.len() as f64)),
                p: sp.p.or(base.p).or(Some(101_325.0)),
                vapour_fraction: sp.vapour_fraction.or(base.vapour_fraction).or(Some(0.0)),
                ..Default::default()
            };
            let molar = sp.flow_molar.or_else(|| sp.flow_mass.map(|m| m / 0.0264)).or(base.flow_molar).unwrap_or(1.0);
            res.flow_molar = Some(molar);
            res.flow_mass = sp.flow_mass.or(base.flow_mass).or(Some(molar * 0.0264));
            res.composition = if !sp.composition.is_empty() {
                sp.composition.clone()
            } else if !base.composition.is_empty() {
                base.composition.clone()
            } else {
                model.components.iter().map(|c| (c.id.clone(), 1.0 / ncomp as f64)).collect()
            };
            res.extra.insert("status".into(), json!("solved"));
            res.extra.insert("messages".into(), json!([]));
            done.push((st.id.clone(), res));
        }
    }
    for (id, res) in done {
        r.streams.insert(id, res);
    }
    for (i, b) in model.blocks.iter().enumerate() {
        let status = if solved_blocks.contains(&b.id) { "solved" } else { "skipped" };
        let mut br = BlockResult { status: Some(status.into()), ..Default::default() };
        if status == "solved" {
            match b.kind {
                UnitOpKind::Heater | UnitOpKind::Cooler | UnitOpKind::HeatExchanger | UnitOpKind::Flash | UnitOpKind::Column | UnitOpKind::Reactor => {
                    br.duty = Some(1000.0 * (i as f64 + 1.0));
                }
                UnitOpKind::Pump | UnitOpKind::Compressor | UnitOpKind::Expander => br.power = Some(500.0 + 10.0 * i as f64),
                _ => {}
            }
        }
        br.extra.insert("messages".into(), json!([]));
        r.blocks.insert(b.id.clone(), br);
    }
    r
}

fn write_results(path: &str, model: &ModelFile, solved: &[String], run: RunSummary) -> Result<(), String> {
    let mut r = fake_results(model, solved);
    if run.aborted {
        r.status = ResultStatus::Warning;
    }
    r.run = Some(run);
    std::fs::write(path, r.to_json()?).map_err(|e| format!("Could not write {path}: {e}"))
}

/// Run the fake engine. `args` are the words after `--fake-engine`. Returns the exit code.
pub fn run(args: &[String]) -> i32 {
    let mut it = args.iter();
    if it.next().map(String::as_str) != Some("solve") {
        eprintln!("usage: flowdraft --fake-engine solve MODEL RESULTS [--events ndjson] [--scope S --target ID]");
        return 2;
    }
    let (Some(model_path), Some(results_path)) = (it.next(), it.next()) else {
        eprintln!("usage: flowdraft --fake-engine solve MODEL RESULTS [--events ndjson] [--scope S --target ID]");
        return 2;
    };
    let (mut events, mut scope, mut target) = (false, "project".to_string(), None::<String>);
    let mut delay_ms: Option<u64> = None;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--events" => events = it.next().map(String::as_str) == Some("ndjson"),
            "--scope" => scope = it.next().cloned().unwrap_or_default(),
            "--target" => target = it.next().cloned(),
            "--delay-ms" => delay_ms = it.next().and_then(|v| v.parse().ok()),
            other => {
                eprintln!("unknown option {other}");
                return 2;
            }
        }
    }
    let model = match std::fs::read_to_string(model_path).map_err(|e| format!("Cannot read the model: {e}")).and_then(|t| ModelFile::from_json(&t)) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("fake engine: {e}");
            return 2;
        }
    };
    if scope == "block" && !model.blocks.iter().any(|b| Some(&b.id) == target.as_ref()) {
        eprintln!("fake engine: --scope block needs --target with a block id of the model");
        return 2;
    }

    // control messages on standard input
    let abort = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    if events {
        let (a, p) = (abort.clone(), paused.clone());
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                match serde_json::from_str::<serde_json::Value>(&line).ok().and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_string)).as_deref() {
                    Some("abort") => {
                        a.store(true, Ordering::SeqCst);
                        p.store(false, Ordering::SeqCst);
                    }
                    Some("pause") => p.store(true, Ordering::SeqCst),
                    Some("continue") => p.store(false, Ordering::SeqCst),
                    _ => {}
                }
            }
        });
    }
    let delay = Duration::from_millis(delay_ms.or_else(|| std::env::var("FLOWDRAFT_FAKE_DELAY_MS").ok().and_then(|v| v.parse().ok())).unwrap_or(40));
    // sleep in small slices so an abort is seen quickly; stay here while paused
    let wait = |d: Duration| {
        let end = Instant::now() + d;
        while Instant::now() < end && !abort.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        while paused.load(Ordering::SeqCst) && !abort.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    let blocks: Vec<&crate::flowsheet::ModelBlock> = if scope == "block" { model.blocks.iter().filter(|b| Some(&b.id) == target.as_ref()).collect() } else { model.blocks.iter().collect() };
    let t0 = Instant::now();
    emit(events, json!({ "type": "solve.started", "runId": "fake-1", "scope": scope, "objectCount": blocks.len() + model.streams.len() }));
    let mut warnings = vec![RunWarning { code: "W-FAKE".into(), object: "engine".into(), message: "This is FlowDraft's built-in fake engine: the numbers are made up.".into(), severity: MessageLevel::Info }];
    emit(events, json!({ "type": "solve.warning", "code": "W-FAKE", "object": "engine", "message": warnings[0].message, "severity": "info" }));
    let mut solved: Vec<String> = Vec::new();
    let mut aborted = false;
    for (index, b) in blocks.iter().enumerate() {
        wait(delay);
        if abort.load(Ordering::SeqCst) {
            aborted = true;
            break;
        }
        emit(events, json!({ "type": "solve.block.started", "blockId": b.id, "index": index }));
        if b.kind == UnitOpKind::Recycle {
            for k in 1..=3 {
                wait(delay / 2);
                emit(events, json!({ "type": "solve.recycle.iteration", "blockId": b.id, "iteration": k, "residual": 10f64.powi(-k) }));
            }
        }
        wait(delay);
        if abort.load(Ordering::SeqCst) {
            aborted = true;
            break;
        }
        emit(events, json!({ "type": "solve.block.finished", "blockId": b.id, "status": "solved", "evaluations": 3, "wallTimeMs": delay.as_millis() as u64 * 2 }));
        solved.push(b.id.clone());
        if index == 0 {
            if let Some(s) = model.streams.iter().find(|s| s.role == StreamRole::Material) {
                emit(events, json!({ "type": "solve.results.patch", "patches": [{ "object": s.id, "property": "temperature", "value": 300.0, "siValue": 300.0, "state": "calculated_locked" }] }));
            }
        }
    }
    if aborted {
        warnings.push(RunWarning { code: "E-ABORT".into(), object: "run".into(), message: "The run was aborted.".into(), severity: MessageLevel::Warning });
        emit(events, json!({ "type": "solve.warning", "code": "E-ABORT", "object": "run", "message": "The run was aborted.", "severity": "warning" }));
    }
    let wall = t0.elapsed().as_millis() as u64;
    let run = RunSummary { converged: !aborted, iterations: 3, wall_time_ms: wall, aborted, residual: 0.0, warnings: warnings.clone() };
    if let Err(e) = write_results(results_path, &model, &solved, run) {
        eprintln!("fake engine: {e}");
        return 3;
    }
    emit(events, json!({ "type": "solve.finished", "runId": "fake-1", "converged": !aborted, "totalTimeMs": wall, "warningCount": warnings.len(), "aborted": aborted }));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::example::process_example_document;
    use crate::flowsheet::export_model;

    #[test]
    fn fake_results_cover_every_stream_and_block_of_any_model() {
        let doc = process_example_document();
        let model = export_model(&doc, None).unwrap();
        let ids: Vec<String> = model.blocks.iter().map(|b| b.id.clone()).collect();
        let r = fake_results(&model, &ids);
        assert_eq!(r.streams.len(), model.streams.len());
        assert_eq!(r.blocks.len(), model.blocks.len());
        assert!(r.streams.values().all(|s| s.t.is_some() && s.p.is_some() && s.flow_molar.is_some() && !s.composition.is_empty()));
        assert!(r.blocks.values().all(|b| b.status.as_deref() == Some("solved")));
        // an unspecified stream copies what enters its source block
        let s2 = &r.streams[&model.streams[1].id];
        let s1 = &r.streams[&model.streams[0].id];
        assert_eq!((s2.t, s2.flow_molar), (s1.t, s1.flow_molar));
        // an empty model is fine too
        let empty = export_model(&crate::model::Document::new(), None).unwrap();
        let r = fake_results(&empty, &[]);
        assert!(r.streams.is_empty() && r.blocks.is_empty());
    }

    #[test]
    fn blocks_that_were_not_solved_are_skipped() {
        let model = export_model(&process_example_document(), None).unwrap();
        let first = model.blocks[0].id.clone();
        let r = fake_results(&model, &[first.clone()]);
        assert_eq!(r.blocks[&first].status.as_deref(), Some("solved"));
        assert_eq!(r.blocks[&model.blocks[2].id].status.as_deref(), Some("skipped"));
        assert!(r.blocks[&model.blocks[2].id].duty.is_none());
    }
}
