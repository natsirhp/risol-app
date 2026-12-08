//! The command-line flowsheet tools behind `flowdraft --export-model`,
//! `--apply-results` and `--check`. They live here, in the library, so they
//! can be tested; `main.rs` only parses the arguments and sets the exit code.

use crate::check::{check_flowsheet, report};
use crate::flowsheet::{self, ModelFile, ResultsFile};
use crate::io;
use std::path::Path;

/// `--export-model IN.json OUT.model.json [--page N]`: write the model file
/// for a diagram (every drawing page, or only `page`, a 0-based index).
pub fn export_model(input: &Path, output: &Path, page: Option<usize>) -> Result<String, String> {
    let doc = io::load_document(input)?;
    let model: ModelFile = flowsheet::export_model(&doc, page)?;
    std::fs::write(output, model.to_json()?).map_err(|e| format!("Could not write {}: {e}", output.display()))?;
    Ok(format!("Wrote {} ({} block(s), {} stream(s)).\n", output.display(), model.blocks.len(), model.streams.len()))
}

/// `--apply-results IN.json RESULTS.json OUT.json`: store a simulator's
/// results in a copy of the diagram. The inputs are untouched.
pub fn apply_results(input: &Path, results: &Path, output: &Path) -> Result<String, String> {
    let mut doc = io::load_document(input)?;
    let text = std::fs::read_to_string(results).map_err(|e| format!("Could not open {}: {e}", results.display()))?;
    let parsed = ResultsFile::from_json(&text)?;
    let r = flowsheet::apply_results(&mut doc, &parsed);
    io::save_document(&doc, output)?;
    let mut out = format!("Wrote {} with results for {} stream(s) and {} block(s); status {:?}.\n", output.display(), r.streams, r.blocks, r.status);
    for u in &r.unknown {
        out.push_str(&format!("warning: the results mention {u}, which is not in the diagram (ignored)\n"));
    }
    for m in &r.messages {
        out.push_str(&format!("{:?}: {}\n", m.level, m.text));
    }
    Ok(out)
}

/// `--check IN.json [--page N]`: the report text and the number of issues
/// (the caller exits non-zero when there is any).
pub fn check(input: &Path, page: Option<usize>) -> Result<(String, usize), String> {
    let doc = io::load_document(input)?;
    if let Some(p) = page {
        if p >= doc.pages.len() {
            return Err(format!("The diagram has {} page(s); there is no page {}.", doc.pages.len(), p + 1));
        }
    }
    let issues = check_flowsheet(&doc, page);
    Ok((report(&doc, &issues, page), issues.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::example::process_example_document;
    use crate::flowsheet::{id_text, ResultStatus, StreamResult};

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("flowdraft-cli-{name}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn export_model_writes_a_readable_model() {
        let d = dir("export");
        let (input, out) = (d.join("in.json"), d.join("out.model.json"));
        io::save_document(&process_example_document(), &input).unwrap();
        let msg = export_model(&input, &out, None).unwrap();
        assert!(msg.contains("6 block(s), 5 stream(s)"), "{msg}");
        let m = ModelFile::from_json(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(m.blocks.len(), 6);
        assert_eq!(m, flowsheet::export_model(&process_example_document(), None).unwrap());
        // One page only; a page that does not exist is an error.
        assert!(export_model(&input, &out, Some(0)).is_ok());
        assert!(export_model(&input, &out, Some(4)).unwrap_err().contains("no page 5"));
        assert!(export_model(&d.join("missing.json"), &out, None).unwrap_err().contains("Could not open"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn apply_results_stores_them_in_a_copy() {
        let d = dir("apply");
        let doc = process_example_document();
        let (input, res, out) = (d.join("in.json"), d.join("results.json"), d.join("out.json"));
        io::save_document(&doc, &input).unwrap();
        let mut r = ResultsFile::new(ResultStatus::Warning);
        r.streams.insert(id_text(doc.pages[0].connectors[0].id), StreamResult { t: Some(300.0), ..Default::default() });
        r.streams.insert("9999".into(), StreamResult::default());
        std::fs::write(&res, r.to_json().unwrap()).unwrap();
        let msg = apply_results(&input, &res, &out).unwrap();
        assert!(msg.contains("1 stream(s)") && msg.contains("stream 9999") && msg.contains("Warning"), "{msg}");
        let back = io::load_document(&out).unwrap();
        assert_eq!(back.stream_result(doc.pages[0].connectors[0].id).unwrap().t, Some(300.0));
        // The input file is unchanged and the drawing in the copy is too.
        assert_eq!(io::load_document(&input).unwrap(), doc);
        let mut stripped = back.clone();
        flowsheet::clear_results(&mut stripped);
        assert_eq!(stripped, doc);
        // A file that is not a results file is refused with a clear message.
        std::fs::write(&res, "{\"hello\": 1}").unwrap();
        assert!(apply_results(&input, &res, &out).unwrap_err().contains("not a results file"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn check_reports_and_counts() {
        let d = dir("check");
        let input = d.join("in.json");
        let mut doc = process_example_document();
        io::save_document(&doc, &input).unwrap();
        let (text, n) = check(&input, None).unwrap();
        assert_eq!(n, 0);
        assert!(text.contains("no problems"), "{text}");
        doc.pages[0].connectors.pop();
        io::save_document(&doc, &input).unwrap();
        let (text, n) = check(&input, None).unwrap();
        assert_eq!(n, 2);
        assert!(text.contains("error:") && text.contains("2 error(s)"), "{text}");
        assert!(check(&input, Some(3)).unwrap_err().contains("no page 4"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
