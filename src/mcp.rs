//! A Model Context Protocol server over standard input and output:
//! JSON-RPC 2.0, one message per line. It answers `initialize`, `ping`,
//! `tools/list` and `tools/call`; the tools are the ones in
//! [`crate::tools`], run either on a headless [`Session`] or forwarded to a
//! running window (`--connect PORT`).

use crate::control::Client;
use crate::tools::{tool_definitions, Session};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

/// Where tool calls go.
pub trait Backend {
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, String>;
}

impl Backend for Session {
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        Session::call(self, tool, args)
    }
}

impl Backend for Client {
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        Client::call(self, tool, args)
    }
}

const PROTOCOL_VERSION: &str = "2024-11-05";

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Handle one message; None for notifications (no answer is due).
pub fn handle_message(msg: &Value, backend: &mut dyn Backend) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(error(Value::Null, -32600, "A message must be a JSON object."));
    };
    let id = obj.get("id").cloned();
    let method = obj.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
    // Messages without an id are notifications ("notifications/initialized" ...).
    let Some(id) = id else { return None };
    let ok = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": id.clone(), "result": result }));
    match method {
        "initialize" => ok(json!({
            "protocolVersion": params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or(PROTOCOL_VERSION),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "flowdraft", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "FlowDraft draws process flow diagrams. Use list_stencils to see the symbols, add_block and add_stream to draw (outlet port to inlet port), check_flowsheet, then export_model. Coordinates are page units; y grows downwards."
        })),
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(|n| n.as_str()) else {
                return Some(error(id, -32602, "tools/call needs a \"name\"."));
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let (text, is_error) = match backend.call(name, args) {
                Ok(v) => (serde_json::to_string(&v).unwrap_or_default(), false),
                Err(e) => (e, true),
            };
            ok(json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }))
        }
        other => Some(error(id, -32601, &format!("Method not found: {other}"))),
    }
}

/// Serve until the input ends.
pub fn serve<R: BufRead, W: Write>(input: R, mut output: W, backend: &mut dyn Backend) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle_message(&msg, backend),
            Err(e) => Some(error(Value::Null, -32700, &format!("Parse error: {e}"))),
        };
        if let Some(r) = reply {
            writeln!(output, "{r}")?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn run(lines: &[Value], backend: &mut dyn Backend) -> Vec<Value> {
        let input = lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join("\n");
        let mut out = Vec::new();
        serve(Cursor::new(input), &mut out, backend).unwrap();
        String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn handshake_list_and_a_call() {
        let mut s = Session::new(None);
        let replies = run(
            &[
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}}),
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
                json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "set_components", "arguments": {"components": [{"id": "water"}]}}}),
                json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "add_block", "arguments": {"stencil": "nope", "x": 1, "y": 1}}}),
                json!({"jsonrpc": "2.0", "id": 5, "method": "ping"}),
                json!({"jsonrpc": "2.0", "id": 6, "method": "resources/list"}),
            ],
            &mut s,
        );
        assert_eq!(replies.len(), 6, "the notification gets no answer");
        assert_eq!(replies[0]["id"], 1);
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(replies[0]["result"]["serverInfo"]["name"], "flowdraft");
        assert!(replies[0]["result"]["capabilities"]["tools"].is_object());
        let tools = replies[1]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 27);
        assert!(tools.iter().all(|t| t["name"].is_string() && t["inputSchema"]["type"] == "object"));
        assert_eq!(replies[2]["result"]["isError"], false);
        let text = replies[2]["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap()["components"], 1);
        assert_eq!(replies[3]["result"]["isError"], true);
        assert!(replies[3]["result"]["content"][0]["text"].as_str().unwrap().contains("No stencil"));
        assert_eq!(replies[4]["result"], json!({}));
        assert_eq!(replies[5]["error"]["code"], -32601);
    }

    #[test]
    fn bad_input_gets_proper_errors_and_the_server_keeps_going() {
        let mut s = Session::new(None);
        let mut out = Vec::new();
        serve(Cursor::new("not json\n\n[1,2]\n{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"tools/call\",\"params\":{}}\n{\"jsonrpc\":\"2.0\",\"id\":10,\"method\":\"ping\"}\n"), &mut out, &mut s).unwrap();
        let replies: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(replies.len(), 4);
        assert_eq!(replies[0]["error"]["code"], -32700);
        assert_eq!(replies[1]["error"]["code"], -32600);
        assert_eq!(replies[2]["error"]["code"], -32602);
        assert_eq!(replies[3]["id"], 10);
    }

    #[test]
    fn forwarding_to_a_window_over_the_control_channel() {
        use crate::control;
        use std::sync::{Arc, Mutex};
        let window = Arc::new(Mutex::new(Session::new(None)));
        let w2 = window.clone();
        let listener = control::bind(0).unwrap();
        let port = listener.local_addr().unwrap().port();
        control::serve_tcp(listener, Arc::new(move |line| control::handle_line(&mut |t, a| w2.lock().unwrap().call(t, a), &line)));
        // The MCP server talks to the "window" instead of working on its own document.
        let mut remote = Client::connect(port).unwrap();
        let replies = run(
            &[
                json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "add_block", "arguments": {"shape": "rectangle", "x": 5, "y": 5, "tag": "W-1", "kind": "generic"}}}),
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "inspect_document", "arguments": {}}}),
            ],
            &mut remote,
        );
        assert_eq!(replies[0]["result"]["isError"], false);
        // The block is in the window's own document.
        let w = window.lock().unwrap();
        assert!(w.editor.page().shapes.iter().any(|s| s.tag() == "W-1"));
        let text = replies[1]["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("W-1"));
    }
}
