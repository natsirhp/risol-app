//! The live run protocol against the built-in fake engine (`flowdraft --fake-engine`): a whole run, an abort, a timeout,
//! bad input, a program that does not exist. No Python needed.

use flowdraft::contract::SolverOptions;
use flowdraft::example::process_example_document;
use flowdraft::flowsheet::{self, MessageLevel};
use flowdraft::solver_run::{RunEvent, Scope, SolverRun};
use std::time::{Duration, Instant};

/// Windows lets child processes started at the same moment inherit each other's pipe ends, which delays the end of a
/// child's output until all of them are over. One run at a time keeps these tests fast and honest.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn exe() -> String {
    env!("CARGO_BIN_EXE_flowdraft").to_string()
}

fn dir(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("flowdraft-solver-run-{name}-{}", std::process::id()))
}

fn command(extra: &str) -> String {
    format!("\"{}\" --fake-engine solve {{model}} {{results}} {extra}", exe())
}

/// Poll until the process has ended; returns every event.
fn wait_all(run: &mut SolverRun) -> Vec<RunEvent> {
    let mut all = Vec::new();
    let end = Instant::now() + Duration::from_secs(60);
    while run.is_running() && Instant::now() < end {
        all.extend(run.poll());
        std::thread::sleep(Duration::from_millis(5));
    }
    all.extend(run.poll());
    all
}

#[test]
fn a_whole_run_streams_events_and_hands_over_results_once() {
    let _one = serial();
    let doc = process_example_document();
    let mut run = SolverRun::default();
    run.start(&command(""), &doc, &SolverOptions::default(), Scope::default(), &dir("full")).unwrap();
    assert!(run.is_running());
    let events = wait_all(&mut run);
    // the order of the protocol: started, then each block started before it finished, then finished, then the exit
    assert!(matches!(events.first(), Some(RunEvent::Started { object_count: 11, .. })), "{:?}", events.first());
    let kinds: Vec<&str> = events
        .iter()
        .map(|e| match e {
            RunEvent::Started { .. } => "started",
            RunEvent::BlockStarted { .. } => "bs",
            RunEvent::BlockFinished { .. } => "bf",
            RunEvent::Warning { .. } => "warn",
            RunEvent::ResultsPatch { .. } => "patch",
            RunEvent::Finished { .. } => "finished",
            RunEvent::Exited { .. } => "exit",
            _ => "other",
        })
        .collect();
    let last3: Vec<&str> = kinds[kinds.len() - 2..].to_vec();
    assert_eq!(last3, ["finished", "exit"], "{kinds:?}");
    for pair in kinds.iter().enumerate().filter(|(_, k)| **k == "bs") {
        assert_eq!(kinds[pair.0 + 1..].iter().find(|k| **k == "bf" || **k == "bs"), Some(&"bf"), "a block finishes before the next starts");
    }
    assert_eq!(kinds.iter().filter(|k| **k == "bs").count(), 6);
    assert_eq!(kinds.iter().filter(|k| **k == "bf").count(), 6);
    let st = &run.state;
    assert!(st.running.is_empty() && !st.active && st.exit == Some(Some(0)));
    assert!(st.finished.as_ref().is_some_and(|f| f.converged && !f.aborted));
    assert_eq!(st.block_status.len(), 6);
    assert!(st.log.iter().any(|l| l.text == "Solving P-101…"), "log lines use the tag: {:?}", st.log.iter().map(|l| &l.text).collect::<Vec<_>>());
    // the outcome carries the results, once
    let outcome = run.take_outcome().expect("an outcome after the exit");
    assert!(run.take_outcome().is_none(), "handed over once");
    let sum = outcome.summary(&run.state);
    assert_eq!(outcome.exit_code, Some(0));
    let results = outcome.results.expect("results file read");
    let mut doc2 = doc.clone();
    let report = flowsheet::apply_results(&mut doc2, &results);
    assert_eq!((report.blocks, report.streams, report.unknown.len()), (6, 5, 0));
    assert!(results.run.as_ref().is_some_and(|r| r.converged && !r.aborted));
    // the summary a tool would return
    assert_eq!((sum["converged"].as_bool(), sum["exit_code"].as_i64()), (Some(true), Some(0)));
    let _ = std::fs::remove_dir_all(dir("full"));
}

#[test]
fn abort_stops_the_run_and_nothing_is_applied() {
    let _one = serial();
    let doc = process_example_document();
    let mut run = SolverRun::default();
    run.start(&command("--delay-ms 400"), &doc, &SolverOptions::default(), Scope::default(), &dir("abort")).unwrap();
    // wait for the first block to start, then abort
    let t0 = Instant::now();
    let mut seen = Vec::new();
    while !seen.iter().any(|e| matches!(e, RunEvent::BlockStarted { .. })) && t0.elapsed() < Duration::from_secs(20) {
        seen.extend(run.poll());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(seen.iter().any(|e| matches!(e, RunEvent::BlockStarted { .. })), "the run never started a block");
    assert_eq!(run.state.running.len(), 1, "one block is running");
    assert!(run.abort());
    assert!(!run.abort(), "a second abort is ignored");
    seen.extend(wait_all(&mut run));
    assert!(t0.elapsed() < Duration::from_secs(8), "an abort is quick (six blocks at 0.8 s would take longer than 4 s)");
    let fin = run.state.finished.clone().expect("the engine still reports the end");
    assert!(fin.aborted && !fin.converged);
    assert!(run.state.block_status.len() < 6, "not every block was solved");
    let outcome = run.take_outcome().unwrap();
    assert!(outcome.aborted && outcome.results.is_none(), "results of an aborted run are not applied");
    assert!(run.state.log.iter().any(|l| l.text == "Abort requested.") && run.state.log.iter().any(|l| l.text.contains("aborted; no results")));
    // the file the engine wrote says it was aborted
    let text = std::fs::read_to_string(dir("abort").join("results.json")).unwrap();
    assert!(text.contains("\"aborted\": true"), "{text}");
    let _ = std::fs::remove_dir_all(dir("abort"));
}

#[test]
fn a_run_over_its_timeout_is_stopped_with_a_message() {
    let _one = serial();
    let doc = process_example_document();
    let opts = SolverOptions { timeout_seconds: 0.5, ..Default::default() };
    let mut run = SolverRun::default();
    run.start(&command("--delay-ms 600"), &doc, &opts, Scope::default(), &dir("timeout")).unwrap();
    wait_all(&mut run);
    let outcome = run.take_outcome().unwrap();
    assert!(outcome.results.is_none() && outcome.finished.is_none());
    assert!(run.state.log.iter().any(|l| l.level == MessageLevel::Error && l.text.contains("longer than the timeout")), "{:?}", run.state.log.iter().map(|l| &l.text).collect::<Vec<_>>());
    assert!(run.state.errors >= 1);
    let _ = std::fs::remove_dir_all(dir("timeout"));
}

#[test]
fn bad_input_exit_code_2_is_an_error_in_the_log() {
    let _one = serial();
    let doc = process_example_document();
    let mut run = SolverRun::default();
    run.start(&command(""), &doc, &SolverOptions::default(), Scope::parse("block", Some("9999")).unwrap(), &dir("bad")).unwrap();
    wait_all(&mut run);
    let outcome = run.take_outcome().unwrap();
    assert_eq!(outcome.exit_code, Some(2));
    assert!(outcome.results.is_none());
    let errors: Vec<&str> = run.state.log.iter().filter(|l| l.level == MessageLevel::Error).map(|l| l.text.as_str()).collect();
    assert!(errors.iter().any(|t| t.contains("exit code 2") && t.contains("bad input")), "{errors:?}");
    assert!(run.state.log.iter().any(|l| l.level == MessageLevel::Warning && l.text.contains("block needs --target")), "stderr text reaches the log");
    let _ = std::fs::remove_dir_all(dir("bad"));
}

#[test]
fn a_block_scope_runs_only_that_block() {
    let _one = serial();
    let doc = process_example_document();
    let model = flowsheet::export_model(&doc, None).unwrap();
    let target = model.blocks[2].id.clone();
    let mut run = SolverRun::default();
    run.start(&command(""), &doc, &SolverOptions::default(), Scope::parse("block", Some(&target)).unwrap(), &dir("scope")).unwrap();
    let events = wait_all(&mut run);
    assert_eq!(events.iter().filter(|e| matches!(e, RunEvent::BlockStarted { .. })).count(), 1);
    assert!(matches!(events.iter().find(|e| matches!(e, RunEvent::Started { .. })), Some(RunEvent::Started { scope, .. }) if scope == "block"));
    let outcome = run.take_outcome().unwrap();
    let r = outcome.results.unwrap();
    assert_eq!(r.blocks[&target].status.as_deref(), Some("solved"));
    assert_eq!(r.blocks.values().filter(|b| b.status.as_deref() == Some("skipped")).count(), 5);
    let _ = std::fs::remove_dir_all(dir("scope"));
}

#[test]
fn a_program_that_does_not_exist_is_reported_at_once() {
    let _one = serial();
    let doc = process_example_document();
    let mut run = SolverRun::default();
    let e = run.start("no-such-engine-xyz solve {model} {results}", &doc, &SolverOptions::default(), Scope::default(), &dir("nope")).unwrap_err();
    assert!(e.contains("Could not start the solver"), "{e}");
    assert!(!run.is_running() && run.state.errors == 1);
    let e = run.start("  ", &doc, &SolverOptions::default(), Scope::default(), &dir("nope")).unwrap_err();
    assert!(e.contains("No solver command"), "{e}");
    let _ = std::fs::remove_dir_all(dir("nope"));
}

#[test]
fn run_blocking_waits_for_the_end() {
    let _one = serial();
    let doc = process_example_document();
    let mut run = SolverRun::default();
    let outcome = run.run_blocking(&command("--delay-ms 5"), &doc, &SolverOptions::default(), Scope::default(), &dir("blocking")).unwrap();
    assert!(outcome.results.is_some() && outcome.finished.as_ref().is_some_and(|f| f.converged));
    assert!(run.last_summary.is_some());
    let _ = std::fs::remove_dir_all(dir("blocking"));
}
