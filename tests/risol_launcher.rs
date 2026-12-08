//! FlowDraft against the real RiSol (stage 7.2): the default solver command, the connection test, a whole run of both example
//! flowsheets, and a failure that must land on the offending block. Each test is skipped with a message when RiSol's launcher or its
//! Python is not available (nothing here needs the network).

use flowdraft::example::RisolExample;
use flowdraft::flowsheet::{self, MessageLevel};
use flowdraft::solver_run::{self, EngineKind, RunOutcome, Scope, SolverRun};
use flowdraft::stencil::StencilLibrary;
use flowdraft::{Document, Editor};
use std::time::Duration;

/// One engine process at a time (child processes started together inherit each other's pipe ends on Windows).
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn lib() -> StencilLibrary {
    StencilLibrary::load_dir(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stencils")).library
}

/// The connection answer, or None (with a message) when RiSol cannot be reached.
fn risol() -> Option<solver_run::ConnectionInfo> {
    let info = solver_run::test_connection(&solver_run::default_command(), Duration::from_secs(90));
    if !info.ok {
        eprintln!("SKIPPED: RiSol is not reachable: {} {:?}", info.title, info.details);
        return None;
    }
    Some(info)
}

fn run(doc: &Document, name: &str) -> (SolverRun, RunOutcome) {
    let mut r = SolverRun::default();
    let dir = std::env::temp_dir().join(format!("flowdraft-risol-launcher-{name}-{}", std::process::id()));
    let outcome = r.run_blocking(&solver_run::default_command(), doc, &doc.solver_options, Scope::default(), &dir).expect("the run starts");
    (r, outcome)
}

#[test]
fn the_default_command_is_risol_and_the_connection_test_lists_the_packages() {
    let _g = serial();
    assert_eq!(solver_run::engine_kind(&solver_run::default_command()), EngineKind::RiSol);
    let Some(info) = risol() else { return };
    assert!(info.title.starts_with("RiSol "), "{}", info.title);
    let text = info.details.join("\n");
    assert!(text.contains("risol-model v2") && text.contains("Peng-Robinson") && text.contains("declared"), "{text}");
}

#[test]
fn the_flash_example_is_solved_by_risol_and_its_results_apply() {
    let _g = serial();
    if risol().is_none() {
        return;
    }
    let doc = RisolExample::FeedPumpHeaterFlash.document(&lib()).expect("example");
    let (r, outcome) = run(&doc, "flash");
    assert_eq!(outcome.exit_code, Some(0), "{:?}", r.state.log.iter().map(|l| l.text.clone()).collect::<Vec<_>>());
    let results = outcome.results.expect("results were read");
    assert!(results.run.as_ref().is_some_and(|x| x.converged));
    let mut ed = Editor::default();
    ed.load(doc);
    let report = ed.apply_results(&results);
    assert_eq!((report.streams, report.blocks), (5, 6), "{report:?}");
    assert!(report.unknown.is_empty(), "{:?}", report.unknown);
    assert!(r.state.log.iter().any(|l| l.text.contains("Run finished")));
    assert_eq!(r.state.errors, 0);
}

#[test]
fn the_depropanizer_example_is_solved_with_its_column_settings() {
    let _g = serial();
    if risol().is_none() {
        return;
    }
    let doc = RisolExample::Depropanizer.document(&lib()).expect("example");
    let (_, outcome) = run(&doc, "column");
    let results = outcome.results.expect("results");
    assert!(results.run.as_ref().is_some_and(|x| x.converged));
    let overhead = doc.pages[0].connectors.iter().find(|c| c.stream.as_ref().is_some_and(|s| s.name == "2")).map(|c| flowsheet::id_text(c.id)).unwrap();
    let propane = results.streams[&overhead].composition["propane"];
    assert!((propane - 0.92).abs() < 1e-3, "overhead propane {propane}");
}

#[test]
fn a_failure_is_attached_to_the_block_it_is_about() {
    let _g = serial();
    if risol().is_none() {
        return;
    }
    let mut doc = RisolExample::FeedPumpHeaterFlash.document(&lib()).expect("example");
    let heater = doc.pages[0].shapes.iter().find(|s| s.tag() == "E-101").map(|s| s.id).unwrap();
    for p in doc.pages[0].shape_mut(heater).unwrap().unit_op.as_mut().unwrap().params.iter_mut().filter(|p| p.label == "outlet_temperature") {
        p.value.clear(); // under-specified: RiSol must refuse to solve this block
    }
    let (_, outcome) = run(&doc, "unspecified");
    let mut results = outcome.results.expect("RiSol still answers (exit code 0) and explains itself");
    flowsheet::attach_targets(&doc, &mut results);
    let id = flowsheet::id_text(heater);
    let on_heater: Vec<_> = results.messages.iter().filter(|m| m.target.as_deref() == Some(id.as_str())).collect();
    assert!(!on_heater.is_empty(), "no message points at the heater: {:?}", results.messages);
    assert!(on_heater.iter().any(|m| m.level != MessageLevel::Info && m.text.contains("specif")), "{on_heater:?}");
}

#[test]
fn the_absorber_stripper_example_is_solved_with_recycle() {
    let _g = serial();
    if risol().is_none() {
        return;
    }
    let doc = RisolExample::AbsorberStripper.document(&lib()).expect("example");
    let (_, outcome) = run(&doc, "absorber_stripper");
    let results = outcome.results.expect("results");
    assert!(
        results.run.as_ref().is_some_and(|x| x.converged),
        "did not converge: {:?}",
        results.messages
    );
}

#[test]
fn the_r16b_equipment_example_is_solved() {
    let _g = serial();
    if risol().is_none() {
        return;
    }
    let doc = RisolExample::R16bEquipment.document(&lib()).expect("example");
    let (_, outcome) = run(&doc, "r16b");
    let results = outcome.results.expect("results");
    assert!(
        results.run.as_ref().is_some_and(|x| x.converged),
        "did not converge: {:?}",
        results.messages
    );
}
