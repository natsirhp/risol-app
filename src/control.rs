//! The control channel: a window (or any program) listens on
//! `127.0.0.1:PORT` and answers one JSON request per line with one JSON
//! response per line.
//!
//! ```text
//! -> {"id": 1, "tool": "add_block", "arguments": {"stencil": "pid/centrifugal-pump", "x": 200, "y": 150}}
//! <- {"id": 1, "ok": true, "result": {...}}
//! <- {"id": 2, "ok": false, "error": "No stencil ..."}
//! ```
//!
//! Only the local machine can connect. The tools are the ones in
//! [`crate::tools`].

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;

/// Answer one request line. `call` runs the tool; a line that is not a
/// request gets an error response.
pub fn handle_line(call: &mut dyn FnMut(&str, Value) -> Result<Value, String>, line: &str) -> String {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return json!({ "id": Value::Null, "ok": false, "error": format!("The request is not valid JSON: {e}") }).to_string(),
    };
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(tool) = req.get("tool").and_then(|t| t.as_str()) else {
        return json!({ "id": id, "ok": false, "error": "The request needs a \"tool\" (text)." }).to_string();
    };
    let args = req.get("arguments").cloned().unwrap_or_else(|| json!({}));
    match call(tool, args) {
        Ok(result) => json!({ "id": id, "ok": true, "result": result }).to_string(),
        Err(error) => json!({ "id": id, "ok": false, "error": error }).to_string(),
    }
}

/// Listen on 127.0.0.1:`port` (0 = any free port).
pub fn bind(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
}

/// Accept connections for ever, on a background thread; each connection is
/// served on its own thread, one line at a time, through `handler`.
pub fn serve_tcp(listener: TcpListener, handler: Arc<dyn Fn(String) -> String + Send + Sync>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let handler = handler.clone();
            std::thread::spawn(move || {
                let Ok(read_half) = conn.try_clone() else { return };
                let mut write_half = conn;
                for line in BufReader::new(read_half).lines() {
                    let Ok(line) = line else { break };
                    if line.trim().is_empty() {
                        continue;
                    }
                    let mut reply = handler(line);
                    reply.push('\n');
                    if write_half.write_all(reply.as_bytes()).and_then(|_| write_half.flush()).is_err() {
                        break;
                    }
                }
            });
        }
    })
}

/// A connection to a control channel.
#[derive(Debug)]
pub struct Client {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    next_id: u64,
}

impl Client {
    pub fn connect(port: u16) -> Result<Self, String> {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(|e| format!("Could not connect to the FlowDraft window on port {port}: {e}. Start it with --control {port}."))?;
        let writer = stream.try_clone().map_err(|e| e.to_string())?;
        Ok(Self { reader: BufReader::new(stream), writer, next_id: 1 })
    }

    /// Run a tool in the window.
    pub fn call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let line = json!({ "id": id, "tool": tool, "arguments": args }).to_string();
        self.writer.write_all(line.as_bytes()).and_then(|_| self.writer.write_all(b"\n")).and_then(|_| self.writer.flush()).map_err(|e| format!("The FlowDraft window did not take the request: {e}"))?;
        let mut reply = String::new();
        let n = self.reader.read_line(&mut reply).map_err(|e| format!("No answer from the FlowDraft window: {e}"))?;
        if n == 0 {
            return Err("The FlowDraft window closed the connection.".into());
        }
        let v: Value = serde_json::from_str(&reply).map_err(|e| format!("Unreadable answer from the window: {e}"))?;
        if v["ok"] == true {
            Ok(v["result"].clone())
        } else {
            Err(v["error"].as_str().unwrap_or("The window reported an error.").to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Session;
    use std::sync::Mutex;

    #[test]
    fn lines_in_lines_out() {
        let mut s = Session::new(None);
        let mut call = |t: &str, a: Value| s.call(t, a);
        let ok = handle_line(&mut call, r#"{"id": 7, "tool": "set_components", "arguments": {"components": [{"id": "water"}]}}"#);
        let v: Value = serde_json::from_str(&ok).unwrap();
        assert_eq!((v["id"].clone(), v["ok"].clone(), v["result"]["components"].clone()), (json!(7), json!(true), json!(1)));
        let bad = handle_line(&mut call, r#"{"id": "x", "tool": "nothing"}"#);
        let v: Value = serde_json::from_str(&bad).unwrap();
        assert_eq!((v["id"].clone(), v["ok"].clone()), (json!("x"), json!(false)));
        assert!(v["error"].as_str().unwrap().contains("Unknown tool"));
        for junk in ["not json", "[1]", r#"{"id": 1}"#] {
            let v: Value = serde_json::from_str(&handle_line(&mut call, junk)).unwrap();
            assert_eq!(v["ok"], false, "{junk}");
        }
    }

    #[test]
    fn a_tcp_round_trip_and_several_clients() {
        let session = Arc::new(Mutex::new(Session::new(None)));
        let s2 = session.clone();
        let handler: Arc<dyn Fn(String) -> String + Send + Sync> = Arc::new(move |line| {
            let mut s = s2.lock().unwrap();
            handle_line(&mut |t, a| s.call(t, a), &line)
        });
        let listener = bind(0).unwrap();
        let port = listener.local_addr().unwrap().port();
        serve_tcp(listener, handler);
        let mut a = Client::connect(port).unwrap();
        let mut b = Client::connect(port).unwrap();
        a.call("set_components", json!({"components": [{"id": "water"}, {"id": "ethanol"}]})).unwrap();
        // Another connection sees the same document.
        let inspected = b.call("inspect_document", json!({})).unwrap();
        assert_eq!(inspected["components"].as_array().unwrap().len(), 2);
        let block = a.call("add_block", json!({"shape": "rectangle", "x": 10, "y": 10, "tag": "B-1"})).unwrap();
        assert_eq!(block["tag"], "B-1");
        assert!(b.call("get_properties", json!({"id": block["id"].clone()})).is_ok());
        let e = a.call("add_block", json!({"stencil": "nope", "x": 1, "y": 1})).unwrap_err();
        assert!(e.contains("No stencil"), "{e}");
        // Nobody is listening here.
        let free = bind(0).unwrap().local_addr().unwrap().port();
        assert!(Client::connect(free).unwrap_err().contains("Could not connect"));
    }
}
