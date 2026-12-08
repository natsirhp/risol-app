//! Runs the real `flowdraft` program for the flowsheet command-line options.

use flowdraft::example::process_example_document;
use flowdraft::flowsheet::{id_text, ModelFile, ResultStatus, ResultsFile, StreamResult};
use flowdraft::io;
use std::path::PathBuf;
use std::process::Command;

fn exe() -> Command {
    Command::new(env!("CARGO_BIN_EXE_flowdraft"))
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("flowdraft-clitest-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn check_exits_zero_when_clean_and_one_with_problems() {
    let d = dir("check");
    let input = d.join("in.json");
    let mut doc = process_example_document();
    io::save_document(&doc, &input).unwrap();
    let out = exe().arg("--check").arg(&input).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("no problems"));

    doc.pages[0].connectors.pop();
    io::save_document(&doc, &input).unwrap();
    let out = exe().arg("--check").arg(&input).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("error:") && text.contains("has no stream"), "{text}");

    // A missing file is a different failure (2), not "problems found".
    let out = exe().arg("--check").arg(d.join("nope.json")).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Could not open"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn export_model_then_apply_results() {
    let d = dir("roundtrip");
    let doc = process_example_document();
    let (input, model, results, output) = (d.join("in.json"), d.join("out.model.json"), d.join("results.json"), d.join("out.json"));
    io::save_document(&doc, &input).unwrap();

    let out = exe().arg("--export-model").arg(&input).arg(&model).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let m = ModelFile::from_json(&std::fs::read_to_string(&model).unwrap()).unwrap();
    assert_eq!((m.blocks.len(), m.streams.len()), (6, 5));

    // Answer the way a simulator would: keyed by the ids in the model file.
    let mut r = ResultsFile::new(ResultStatus::Converged);
    for s in &m.streams {
        r.streams.insert(s.id.clone(), StreamResult { t: Some(310.0), ..Default::default() });
    }
    std::fs::write(&results, r.to_json().unwrap()).unwrap();
    let out = exe().arg("--apply-results").arg(&input).arg(&results).arg(&output).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let back = io::load_document(&output).unwrap();
    assert_eq!(back.stream_result(doc.pages[0].connectors[2].id).unwrap().t, Some(310.0));
    assert_eq!(id_text(doc.pages[0].connectors[2].id), m.streams[2].id);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn missing_arguments_are_a_usage_error() {
    for args in [&["--check"][..], &["--export-model", "a.json"], &["--apply-results", "a", "b"]] {
        let out = exe().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("needs"));
    }
}
