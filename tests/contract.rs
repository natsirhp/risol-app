//! The FlowDraft <-> RiSol contract (round 3d stage A): the engine's fixtures and schemas, copied into `contract/` and
//! `docs/schema/`, against what FlowDraft exports and imports.
//!
//! * the drawing in `contract/*.flowdraft.json` exports a `risol-model` v2 equal to `contract/*.v2.model.json`;
//! * the engine's `*.v2.results.json` apply to that drawing, every stream and block gets its values;
//! * the v1 files (`*.model.json`, `*.results.json`) migrate to the same thing;
//! * every file validates against the engine's draft-07 schemas (a minimal validator for the keywords they use);
//! * if the engine folder is next to `app/` its files are identical to the copies (re-copy, do not edit).

use flowdraft::contract::{self, UnitSetName};
use flowdraft::flowsheet::{self, id_text, ModelFile, ResultStatus, ResultsFile};
use flowdraft::io;
use serde_json::Value;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn contract_file(name: &str) -> PathBuf {
    root().join("contract").join(name)
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&read(path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn schema(name: &str) -> Value {
    json(&root().join("docs").join("schema").join(name))
}

const FIXTURES: [&str; 2] = ["feed-pump-heater-flash", "feed-pump-heater-flash-hc"];

// ---------------------------------------------------------------------------
// A minimal draft-07 validator: type, const, enum, required, properties, additionalProperties (false or schema),
// items, oneOf, minLength, minimum, exclusiveMinimum, and `$ref` to `#/definitions/...`.
// ---------------------------------------------------------------------------

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.as_f64().is_some_and(|f| f.fract() == 0.0) && v.is_number(),
        "boolean" => v.is_boolean(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        "null" => v.is_null(),
        _ => false,
    }
}

fn validate(schema: &Value, root: &Value, v: &Value, path: &str, errs: &mut Vec<String>) {
    if let Some(r) = schema.get("$ref").and_then(Value::as_str) {
        let name = r.strip_prefix("#/definitions/").unwrap_or_else(|| panic!("unsupported $ref {r}"));
        validate(&root["definitions"][name], root, v, path, errs);
        return;
    }
    if let Some(t) = schema.get("type") {
        let ok = match t {
            Value::String(s) => type_ok(s, v),
            Value::Array(a) => a.iter().any(|x| type_ok(x.as_str().unwrap_or(""), v)),
            _ => true,
        };
        if !ok {
            errs.push(format!("{path}: expected type {t}, got {v}"));
            return;
        }
    }
    if let Some(c) = schema.get("const") {
        if c != v {
            errs.push(format!("{path}: expected {c}, got {v}"));
        }
    }
    if let Some(Value::Array(e)) = schema.get("enum") {
        if !e.contains(v) {
            errs.push(format!("{path}: {v} is not one of {e:?}"));
        }
    }
    if let (Some(n), Some(s)) = (schema.get("minLength").and_then(Value::as_u64), v.as_str()) {
        if (s.chars().count() as u64) < n {
            errs.push(format!("{path}: shorter than {n}"));
        }
    }
    if let (Some(m), Some(x)) = (schema.get("minimum").and_then(Value::as_f64), v.as_f64()) {
        if x < m {
            errs.push(format!("{path}: {x} < {m}"));
        }
    }
    if let (Some(m), Some(x)) = (schema.get("exclusiveMinimum").and_then(Value::as_f64), v.as_f64()) {
        if x <= m {
            errs.push(format!("{path}: {x} <= {m}"));
        }
    }
    if let Some(alts) = schema.get("oneOf").and_then(Value::as_array) {
        let n = alts.iter().filter(|a| {
            let mut e = Vec::new();
            validate(a, root, v, path, &mut e);
            e.is_empty()
        }).count();
        if n != 1 {
            errs.push(format!("{path}: matches {n} of the oneOf alternatives"));
        }
    }
    if let Some(o) = v.as_object() {
        if let Some(Value::Array(req)) = schema.get("required") {
            for k in req.iter().filter_map(Value::as_str) {
                if !o.contains_key(k) {
                    errs.push(format!("{path}: missing \"{k}\""));
                }
            }
        }
        let props = schema.get("properties").and_then(Value::as_object);
        for (k, x) in o {
            let sub = format!("{path}/{k}");
            match props.and_then(|p| p.get(k)) {
                Some(s) => validate(s, root, x, &sub, errs),
                None => match schema.get("additionalProperties") {
                    Some(Value::Bool(false)) => errs.push(format!("{sub}: not allowed here")),
                    Some(s @ Value::Object(_)) => validate(s, root, x, &sub, errs),
                    _ => {}
                },
            }
        }
    }
    if let (Some(items), Some(a)) = (schema.get("items"), v.as_array()) {
        for (i, x) in a.iter().enumerate() {
            validate(items, root, x, &format!("{path}[{i}]"), errs);
        }
    }
}

fn check(schema_name: &str, doc: &Value, what: &str) {
    let s = schema(schema_name);
    let mut errs = Vec::new();
    validate(&s, &s, doc, "", &mut errs);
    assert!(errs.is_empty(), "{what} does not match {schema_name}:\n{}", errs.join("\n"));
}

// ---------------------------------------------------------------------------

#[test]
fn the_validator_itself_catches_mistakes() {
    let s = schema("risol-model.v2.schema.json");
    let mut m = json(&contract_file("feed-pump-heater-flash.v2.model.json"));
    let mut errs = Vec::new();
    validate(&s, &s, &m, "", &mut errs);
    assert!(errs.is_empty(), "{errs:?}");
    m["blocks"][0]["params"] = serde_json::json!({"x": {"value": 1.0, "siValue": 1.0, "unit": "Pa", "state": "frozen"}});
    m["version"] = serde_json::json!(3);
    m["streams"][0]["spec"]["colour"] = serde_json::json!("red");
    m.as_object_mut().unwrap().remove("environment");
    validate(&s, &s, &m, "", &mut errs);
    let all = errs.join("\n");
    for needle in ["frozen", "expected 2", "colour", "missing \"environment\""] {
        assert!(all.contains(needle), "{needle} not reported:\n{all}");
    }
}

#[test]
fn the_fixtures_validate_against_the_engines_schemas() {
    for f in FIXTURES {
        check("risol-model.v2.schema.json", &json(&contract_file(&format!("{f}.v2.model.json"))), f);
        check("risol-results.v2.schema.json", &json(&contract_file(&format!("{f}.v2.results.json"))), f);
        check("flowdraft-model.v1.schema.json", &json(&contract_file(&format!("{f}.model.json"))), f);
        check("flowdraft-results.v1.schema.json", &json(&contract_file(&format!("{f}.results.json"))), f);
    }
}

#[test]
fn the_drawing_exports_the_fixture_model_and_validates() {
    for f in FIXTURES {
        let doc = io::load_document(&contract_file(&format!("{f}.flowdraft.json"))).unwrap();
        let model = flowsheet::export_model(&doc, None).unwrap();
        let written: Value = serde_json::from_str(&model.to_json().unwrap()).unwrap();
        check("risol-model.v2.schema.json", &written, &format!("{f} export"));
        // Value equality ignores key order; the ids are the drawing's own, so they match too.
        assert_eq!(written, json(&contract_file(&format!("{f}.v2.model.json"))), "{f}: the export differs from the fixture");
        assert_eq!(ModelFile::from_json(&model.to_json().unwrap()).unwrap(), model, "{f}: import of the export");
    }
}

#[test]
fn the_cli_export_matches_too_and_so_does_the_engines_own_copy() {
    let dir = std::env::temp_dir().join(format!("flowdraft-contract-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("out.model.json");
    let engine = root().join("..").join("engine").join("contract");
    for f in FIXTURES {
        flowdraft::cli::export_model(&contract_file(&format!("{f}.flowdraft.json")), &out, None).unwrap();
        assert_eq!(json(&out), json(&contract_file(&format!("{f}.v2.model.json"))), "{f}");
        if engine.is_dir() {
            // the engine's copy of the drawing exports to the engine's model
            flowdraft::cli::export_model(&engine.join(format!("{f}.flowdraft.json")), &out, None).unwrap();
            assert_eq!(json(&out), json(&engine.join(format!("{f}.v2.model.json"))), "{f} (engine folder)");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn applying_the_fixture_results_gives_every_stream_and_block_its_values() {
    for f in FIXTURES {
        let mut doc = io::load_document(&contract_file(&format!("{f}.flowdraft.json"))).unwrap();
        let results = ResultsFile::from_json(&read(&contract_file(&format!("{f}.v2.results.json")))).unwrap();
        let report = flowsheet::apply_results(&mut doc, &results);
        assert!(report.unknown.is_empty(), "{f}: {:?}", report.unknown);
        let (blocks, streams) = flowsheet::export_counts(&doc, None);
        assert_eq!((report.blocks, report.streams), (blocks, streams), "{f}");
        for c in doc.pages.iter().flat_map(|p| p.connectors.iter()).filter(|c| c.stream.is_some()) {
            let r = doc.stream_result(c.id).unwrap_or_else(|| panic!("{f}: no result for stream {}", c.id.0));
            assert!(r.t.is_some() && r.p.is_some() && r.flow_molar.is_some(), "{f}: stream {} incomplete: {r:?}", c.id.0);
            // a stream with flow carries its composition (an empty product of a flash has none)
            assert!(r.flow_molar.unwrap() <= 0.0 || !r.composition.is_empty(), "{f}: stream {} has flow but no composition", c.id.0);
            assert!(r.extra.contains_key("status"), "stream status kept");
        }
        for s in doc.pages.iter().flat_map(|p| p.shapes.iter()).filter(|s| s.unit_op.is_some()) {
            let r = doc.block_result(s.id).unwrap_or_else(|| panic!("{f}: no result for block {}", s.id.0));
            assert!(r.status.is_some(), "block status kept");
        }
        // Block results: the pump takes shaft power, the heater adds heat.
        let by_tag = |t: &str| doc.pages[0].shapes.iter().find(|s| s.tag() == t).map(|s| s.id).unwrap();
        assert!(doc.block_result(by_tag("P-101")).unwrap().power.unwrap() > 0.0);
        assert!(doc.block_result(by_tag("E-101")).unwrap().duty.unwrap() > 0.0);
        assert!(results.run.as_ref().is_some_and(|r| r.converged));
        assert_eq!(doc.results.as_ref().unwrap().run, results.run, "{f}: the run summary is stored with the results");
        assert_ne!(report.status, ResultStatus::Error);
        // The document still round-trips with its results, and the model export is unchanged by them.
        let json = io::document_to_json(&doc).unwrap();
        assert_eq!(io::document_from_json(&json).unwrap(), doc);
        let before = flowsheet::export_model(&io::load_document(&contract_file(&format!("{f}.flowdraft.json"))).unwrap(), None).unwrap();
        assert_eq!(flowsheet::export_model(&doc, None).unwrap(), before);
    }
}

#[test]
fn the_v1_files_migrate_to_the_same_model_and_results() {
    for f in FIXTURES {
        let doc = io::load_document(&contract_file(&format!("{f}.flowdraft.json"))).unwrap();
        let exported = flowsheet::export_model(&doc, None).unwrap();
        let v1 = ModelFile::from_json(&read(&contract_file(&format!("{f}.model.json")))).unwrap();
        assert_eq!(v1, exported, "{f}: the v1 model migrates to what is exported today");
        assert_eq!(v1.unit_set, UnitSetName::Si);
        // v1 results: apply works, flat SI numbers arrive.
        let old = ResultsFile::from_json(&read(&contract_file(&format!("{f}.results.json")))).unwrap();
        let new = ResultsFile::from_json(&read(&contract_file(&format!("{f}.v2.results.json")))).unwrap();
        assert_eq!(old.streams.len(), new.streams.len());
        for (id, o) in &old.streams {
            let n = &new.streams[id];
            for (a, b) in [(o.t, n.t), (o.p, n.p), (o.flow_molar, n.flow_molar), (o.flow_mass, n.flow_mass)] {
                match (a, b) {
                    (Some(a), Some(b)) => assert!((a - b).abs() <= 1e-6 * a.abs().max(1.0), "{f} stream {id}: {a} vs {b}"),
                    (None, None) => {}
                    _ => panic!("{f} stream {id}: v1 and v2 results disagree on what is present"),
                }
            }
        }
        let mut d = doc.clone();
        let r = flowsheet::apply_results(&mut d, &old);
        assert!(r.unknown.is_empty());
        let ids: Vec<String> = d.pages[0].connectors.iter().map(|c| id_text(c.id)).collect();
        assert!(ids.iter().all(|i| d.results.as_ref().unwrap().streams.contains_key(i)));
    }
}

#[test]
fn the_copies_equal_the_engines_files_when_the_engine_folder_is_there() {
    let engine = root().join("..").join("engine").join("contract");
    if !engine.is_dir() {
        return;
    }
    for name in ["flowdraft-model.v1", "flowdraft-results.v1", "risol-model.v2", "risol-results.v2"] {
        let file = format!("{name}.schema.json");
        assert_eq!(read(&root().join("docs").join("schema").join(&file)).replace("\r\n", "\n"), read(&engine.join("schema").join(&file)).replace("\r\n", "\n"), "{file}: re-copy it from engine/contract/schema");
    }
    for f in FIXTURES {
        for s in [".flowdraft.json", ".model.json", ".results.json", ".v2.model.json", ".v2.results.json"] {
            let file = format!("{f}{s}");
            assert_eq!(read(&contract_file(&file)).replace("\r\n", "\n"), read(&engine.join(&file)).replace("\r\n", "\n"), "{file}: re-copy it from engine/contract");
        }
    }
}

#[test]
fn the_documentation_example_validates_against_the_schemas() {
    let doc = read(&root().join("docs").join("flowsheet-model.md")).replace("\r\n", "\n");
    let block = |tag: &str| -> Value {
        let start = doc.find(&format!("```json {tag}\n")).unwrap() + tag.len() + 9;
        let end = doc[start..].find("\n```").unwrap() + start;
        serde_json::from_str(&doc[start..end]).unwrap()
    };
    check("risol-model.v2.schema.json", &block("model"), "docs model example");
    check("risol-results.v2.schema.json", &block("results"), "docs results example");
}

#[test]
fn fixtures_and_unit_op_keys_agree_with_the_catalogue_when_simdata_is_there() {
    // every `unitOp` in the fixtures is a key FlowDraft maps; and, if SimData is on this machine, a catalogue key
    for f in FIXTURES {
        let m = json(&contract_file(&format!("{f}.v2.model.json")));
        for b in m["blocks"].as_array().unwrap() {
            let key = b["unitOp"].as_str().unwrap();
            assert!(contract::UNITOP_KEYS.iter().any(|(_, k)| *k == key), "{key} is not in contract::UNITOP_KEYS");
        }
    }
    let yaml = Path::new(r"C:\Claude\05_Code\SimData\catalog\unitops.yaml");
    if let Ok(text) = std::fs::read_to_string(yaml) {
        for (kind, key) in contract::UNITOP_KEYS.iter() {
            if *key != "generic" {
                assert!(text.lines().any(|l| l.trim_end() == format!("{key}:")), "{kind:?}: `{key}` is not a key of catalog/unitops.yaml");
            }
        }
    }
}

#[test]
fn the_doc_the_fixture_and_the_code_do_not_drift_apart() {
    let doc = read(&root().join("docs").join("flowsheet-model.md")).replace("\r\n", "\n");
    let block = |tag: &str| -> Value {
        let start = doc.find(&format!("```json {tag}\n")).unwrap() + tag.len() + 9;
        let end = doc[start..].find("\n```").unwrap() + start;
        serde_json::from_str(&doc[start..end]).unwrap()
    };
    // the results example in the doc is a trimmed copy of the engine's fixture: every value it shows is the fixture's value
    let shown = block("results");
    let fixture = json(&contract_file("feed-pump-heater-flash.v2.results.json"));
    for section in ["streams", "blocks"] {
        for (id, entry) in shown[section].as_object().unwrap() {
            for (k, v) in entry.as_object().unwrap() {
                assert_eq!(&fixture[section][id][k], v, "docs results example, {section} {id} {k}: re-trim it from contract/feed-pump-heater-flash.v2.results.json");
            }
        }
    }
    assert_eq!(shown["format"], fixture["format"]);
    // every catalogue key FlowDraft writes is in the doc's table, and every kind name too
    for (kind, key) in contract::UNITOP_KEYS.iter() {
        assert!(doc.contains(&format!("`{key}`")), "unitOp key {key} is missing from docs/flowsheet-model.md");
        assert!(doc.contains(&format!("`{}`", kind.as_str())), "block kind {} is missing from docs/flowsheet-model.md", kind.as_str());
    }
    // the schemas accept the model FlowDraft writes for the doc's own example, and the states the doc lists are the schema's
    let model = block("model");
    check("risol-model.v2.schema.json", &model, "docs model example");
    let states: Vec<String> = schema("risol-model.v2.schema.json")["definitions"]["unitValue"]["properties"]["state"]["enum"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    assert_eq!(states, contract::STATES, "contract::STATES differs from the schema");
    for st in &states {
        assert!(doc.contains(&format!("`{st}`")), "state {st} is not in the doc");
    }
    let defaults = json(&contract_file("feed-pump-heater-flash.v2.model.json"));
    assert_eq!(model["environment"], defaults["environment"], "the default environment differs from the engine's fixture");
    assert_eq!(model["solverOptions"], defaults["solverOptions"], "the default solver options differ from the engine's fixture");
}
