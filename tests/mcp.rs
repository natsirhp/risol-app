//! Runs the real `flowdraft --mcp` program over pipes and draws the worked
//! example (Feed -> Pump -> Heater -> Flash) with it.

use flowdraft::flowsheet::ModelFile;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Mcp {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: u64,
}

impl Mcp {
    fn start(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_flowdraft")).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self { child, stdin, stdout, next: 1 }
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        writeln!(self.stdin, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad reply {line:?}: {e}"));
        assert_eq!(v["id"], id);
        v
    }

    /// Call a tool; Ok(result) or Err(error text).
    fn tool(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let r = self.rpc("tools/call", json!({"name": name, "arguments": args}));
        let text = r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
        if r["result"]["isError"] == true {
            Err(text)
        } else {
            Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("flowdraft-mcptest-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Draw the worked example (Feed -> Pump -> Heater -> Flash -> Vapour / Liquid) with the tools; returns the stencil search result.
fn draw_example(m: &mut Mcp) -> Value {
    m.tool("new", json!({})).unwrap();
    m.tool("set_components", json!({"components": [{"id": "water", "name": "Water"}, {"id": "ethanol", "name": "Ethanol"}]})).unwrap();
    let stencils = m.tool("list_stencils", json!({"search": "centrifugal pump"})).unwrap();

    m.tool("add_block", json!({"stencil": "process/feed", "x": 100, "y": 200, "tag": "Feed"})).unwrap();
    m.tool("add_block", json!({"stencil": "pid/centrifugal-pump", "x": 260, "y": 200, "tag": "P-101", "unit_op": {"params": {"outlet_pressure": "5 bar(g)", "efficiency": 0.75}}})).unwrap();
    m.tool("add_block", json!({"stencil": "pid/air-cooler", "x": 440, "y": 200, "tag": "E-101", "kind": "heater", "unit_op": {"params": {"outlet_temperature": "80 °C", "duty": {"calculated": true, "unit": "kW"}}}})).unwrap();
    m.tool("add_block", json!({"stencil": "pid/vertical-drum", "x": 640, "y": 200, "tag": "V-101", "unit_op": {"params": {"pressure": "1.5 bar(a)", "duty": "0 kW"}}})).unwrap();
    m.tool("add_block", json!({"stencil": "process/product", "x": 640, "y": 60, "tag": "Vapour"})).unwrap();
    m.tool("add_block", json!({"stencil": "process/product", "x": 640, "y": 360, "tag": "Liquid"})).unwrap();

    m.tool("add_stream", json!({"from": {"block": "Feed", "port": "out"}, "to": {"block": "P-101", "port": "suction"},
        "specs": {"temperature": "25 °C", "pressure": "1.01325 bar(a)", "mass_flow": "1000 kg/h", "composition": {"water": 0.7, "ethanol": 0.3}}})).unwrap();
    m.tool("add_stream", json!({"from": {"block": "P-101", "port": "discharge"}, "to": {"block": "E-101", "port": 0}})).unwrap();
    m.tool("add_stream", json!({"from": {"block": "E-101", "port": 1}, "to": {"block": "V-101", "port": "feed"}})).unwrap();
    m.tool("add_stream", json!({"from": {"block": "V-101", "port": "vapour"}, "to": {"block": "Vapour", "port": "in"}})).unwrap();
    m.tool("add_stream", json!({"from": {"block": "V-101", "port": "liquid"}, "to": {"block": "Liquid", "port": "in"}})).unwrap();
    stencils
}

#[test]
fn draw_the_worked_example_over_stdio() {
    let d = dir("example");
    let mut m = Mcp::start(&["--mcp", "--allow-path", d.to_str().unwrap()]);
    let init = m.rpc("initialize", json!({"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}));
    assert_eq!(init["result"]["serverInfo"]["name"], "flowdraft");
    writeln!(m.stdin, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
    let list = m.rpc("tools/list", json!({}));
    let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    for want in ["new", "open", "save", "export_svg", "export_png", "list_stencils", "add_block", "add_stream", "set_properties", "get_properties", "delete", "move", "check_flowsheet", "export_model", "apply_results", "clear_results", "render_page", "inspect_document", "set_components", "set_environment", "set_unit_set", "set_solver_options", "run_solver", "get_run_log", "abort_run"] {
        assert!(names.contains(&want), "tool {want} missing: {names:?}");
    }

    let stencils = draw_example(&mut m);
    assert_eq!(stencils["stencils"][0]["id"], "pid/centrifugal-pump");

    // A mistake is explained, and changes nothing.
    let e = m.tool("add_stream", json!({"from": {"block": "P-101", "port": "suction"}, "to": {"block": "E-101", "port": 0}})).unwrap_err();
    assert!(e.contains("cannot start at an inlet"), "{e}");

    let check = m.tool("check_flowsheet", json!({})).unwrap();
    let relevant: Vec<String> = check["issues"].as_array().unwrap().iter().map(|i| i["message"].as_str().unwrap().to_string()).collect();
    // The heater symbol (an air cooler drawing) has only an inlet and an outlet, so nothing about streams 1-5 may be reported.
    assert!(relevant.iter().all(|m| !m.starts_with("Stream ")), "{relevant:?}");

    let out = m.tool("export_model", json!({"path": "example.model.json"})).unwrap();
    assert_eq!((out["blocks"].clone(), out["streams"].clone()), (json!(6), json!(5)));
    let model = ModelFile::from_json(&std::fs::read_to_string(d.join("example.model.json")).unwrap()).unwrap();
    assert_eq!(model.streams.len(), 5);
    let pump = model.blocks.iter().find(|b| b.tag == "P-101").unwrap();
    assert!((pump.params["outlet_pressure"].value.unwrap() - 601_325.0).abs() < 1e-6, "5 bar(g) in Pa");
    let heater = model.blocks.iter().find(|b| b.tag == "E-101").unwrap();
    assert!((heater.params["outlet_temperature"].value.unwrap() - 353.15).abs() < 1e-9, "80 degC in K");
    assert!(!heater.params["duty"].spec, "duty is calculated");
    assert_eq!(model.streams[0].specs.composition.len(), 2);

    // Save, render, and reopen the diagram.
    m.tool("save", json!({"path": "example.json"})).unwrap();
    m.tool("render_page", json!({"path": "example.png"})).unwrap();
    assert!(std::fs::metadata(d.join("example.png")).unwrap().len() > 2000);
    m.tool("new", json!({})).unwrap();
    m.tool("open", json!({"path": "example.json"})).unwrap();
    let inspect = m.tool("inspect_document", json!({})).unwrap();
    assert_eq!(inspect["pages"][0]["blocks"].as_array().unwrap().len(), 6);
    assert_eq!(inspect["pages"][0]["streams"].as_array().unwrap().len(), 5);

    // Files cannot leave the allowed folder.
    let e = m.tool("save", json!({"path": "../escape.json"})).unwrap_err();
    assert!(e.contains("outside the allowed folder"), "{e}");
    let e = m.tool("open", json!({"path": std::env::temp_dir().join("x.json").to_str().unwrap()})).unwrap_err();
    assert!(e.contains("outside the allowed folder"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn without_allow_path_there_is_no_file_access() {
    let mut m = Mcp::start(&["--mcp"]);
    m.rpc("initialize", json!({}));
    m.tool("add_block", json!({"shape": "rectangle", "x": 1, "y": 1, "tag": "A"})).unwrap();
    let e = m.tool("save", json!({"path": "x.json"})).unwrap_err();
    assert!(e.contains("--allow-path"), "{e}");
}

#[test]
fn forwarding_to_a_window_with_connect() {
    use flowdraft::control;
    use flowdraft::tools::Session;
    use std::sync::{Arc, Mutex};
    // A stand-in for the window: the same tool layer behind the control channel.
    let window = Arc::new(Mutex::new(Session::new(None)));
    let w2 = window.clone();
    let listener = control::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    control::serve_tcp(listener, Arc::new(move |line| control::handle_line(&mut |t, a| w2.lock().unwrap().call(t, a), &line)));
    let mut m = Mcp::start(&["--mcp", "--connect", &port.to_string()]);
    m.rpc("initialize", json!({}));
    m.tool("add_block", json!({"shape": "ellipse", "x": 50, "y": 60, "tag": "Remote", "kind": "generic"})).unwrap();
    assert!(window.lock().unwrap().editor.page().shapes.iter().any(|s| s.tag() == "Remote"), "the block is in the window's document");
    // No window on that port: a clear failure at start-up.
    let free = control::bind(0).unwrap().local_addr().unwrap().port();
    let out = Command::new(env!("CARGO_BIN_EXE_flowdraft")).args(["--mcp", "--connect", &free.to_string()]).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--control"));
}

#[test]
fn set_the_environment_run_the_fake_engine_and_read_the_results() {
    let d = dir("run");
    let mut m = Mcp::start(&["--mcp", "--allow-path", d.to_str().unwrap()]);
    m.rpc("initialize", json!({}));
    draw_example(&mut m);

    // the environment, unit set and solver options are set and read back
    let e = m.tool("set_environment", json!({"propertyPackage": "SRK", "options": {"emulsionEnabled": true, "phaseTolerancePct": 0.5}})).unwrap();
    assert_eq!((e["environment"]["propertyPackage"].clone(), e["environment"]["packageMode"].clone()), (json!("SRK"), json!("predefined")));
    assert_eq!(e["environment"]["options"]["emulsionEnabled"], json!(true));
    assert!(m.tool("set_environment", json!({"options": {"colour": 1}})).unwrap_err().contains("Unknown environment option"));
    assert!(m.tool("set_environment", json!({"packageMode": "weird"})).unwrap_err().contains("predefined"));
    assert_eq!(m.tool("set_unit_set", json!({"name": "Metric"})).unwrap()["unitSet"], json!("Metric"));
    assert!(m.tool("set_unit_set", json!({"name": "Imperial"})).unwrap_err().contains("Unknown unit set"));
    let command = format!("\"{}\" --fake-engine solve {{model}} {{results}} --delay-ms 5", env!("CARGO_BIN_EXE_flowdraft"));
    m.tool("set_solver_options", json!({"maxIterations": 50, "tolerance": 1e-7, "recycleAcceleration": "broyden", "timeoutSeconds": 30, "command": command})).unwrap();
    assert!(m.tool("set_solver_options", json!({"maxIterations": 0})).unwrap_err().contains("at least 1"));
    assert!(m.tool("set_solver_options", json!({"recycleAcceleration": "magic"})).unwrap_err().contains("wegstein"));
    let inspect = m.tool("inspect_document", json!({})).unwrap();
    assert_eq!(inspect["environment"]["propertyPackage"], json!("SRK"));
    assert_eq!(inspect["unitSet"], json!("Metric"));
    assert_eq!((inspect["solverOptions"]["maxIterations"].clone(), inspect["solverOptions"]["recycleAcceleration"].clone()), (json!(50), json!("broyden")));
    assert_eq!(inspect["run"]["running"], json!(false));

    // the exported model carries all three, as risol-model v2
    let model = m.tool("export_model", json!({})).unwrap();
    assert_eq!((model["format"].clone(), model["version"].clone(), model["unitSet"].clone()), (json!("risol-model"), json!(2), json!("Metric")));
    assert_eq!(model["environment"]["options"]["emulsionEnabled"], json!(true));
    assert_eq!(model["solverOptions"]["tolerance"], json!(1e-7));
    assert_eq!(model["blocks"][1]["unitOp"], json!("pump"));
    assert_eq!(model["blocks"][3]["unitOp"], json!("flash_tank"));

    // run: the engine process is started, its events are read, the results are applied
    let run = m.tool("run_solver", json!({})).unwrap();
    assert_eq!((run["finished"].clone(), run["converged"].clone(), run["aborted"].clone(), run["exit_code"].clone()), (json!(true), json!(true), json!(false), json!(0)));
    assert_eq!((run["applied"]["streams"].clone(), run["applied"]["blocks"].clone()), (json!(5), json!(6)));
    assert!(run["log_tail"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().starts_with("Run finished")), "{run}");
    let log = m.tool("get_run_log", json!({})).unwrap();
    assert_eq!(log["running"], json!(false));
    let lines: Vec<&str> = log["lines"].as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap()).collect();
    assert!(lines.first().unwrap().starts_with("Starting:") && lines.iter().any(|l| l.starts_with("Run started")) && lines.iter().any(|l| l.starts_with("Solving V-101")));
    let more = m.tool("get_run_log", json!({"since": lines.len() - 1})).unwrap();
    assert_eq!(more["lines"].as_array().unwrap().len(), 1, "since skips what was read");
    assert_eq!(log["last_run"]["converged"], json!(true));
    // the results are in the document
    let inspect = m.tool("inspect_document", json!({})).unwrap();
    assert!(inspect["pages"][0]["streams"][0]["result"]["T"].is_number(), "{}", inspect["pages"][0]["streams"][0]);
    assert!(inspect["pages"][0]["blocks"][1]["result"]["power"].is_number());
    assert_eq!(inspect["results"]["streams"], json!(5));

    // nothing is running now; a bad scope and a missing program are explained
    assert_eq!(m.tool("abort_run", json!({})).unwrap()["aborted"], json!(false));
    assert!(m.tool("run_solver", json!({"scope": "block"})).unwrap_err().contains("needs a target"));
    assert!(m.tool("run_solver", json!({"command": "no-such-engine-xyz {model} {results}"})).unwrap_err().contains("Could not start the solver"));
    m.tool("set_solver_options", json!({"command": ""})).unwrap();
    assert!(m.tool("run_solver", json!({})).unwrap_err().contains("No solver command"));
    let _ = std::fs::remove_dir_all(&d);
}
