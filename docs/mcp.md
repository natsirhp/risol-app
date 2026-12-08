# FlowDraft for AI agents (MCP and the control channel)

An agent can draw, edit, check and export flowsheets with FlowDraft through the **Model Context Protocol**
(MCP). Nothing here needs the window: the same tools also work headless.

```
flowdraft --mcp --allow-path C:\work\flowsheets        # headless MCP server on stdin/stdout
flowdraft --control 47000 --allow-path C:\work         # the window, listening for tool calls
flowdraft --mcp --connect 47000                        # MCP server that drives that window
```

| Option | Meaning |
|---|---|
| `--mcp` | Serve the tools as an MCP server on standard input and output (JSON-RPC 2.0, one message per line: `initialize`, `ping`, `tools/list`, `tools/call`). |
| `--allow-path DIR` | The only folder the tools may read or write files in. Relative paths start there; `..` and links cannot leave it. **Without it there is no file access at all** (the file tools answer with an error that says so). |
| `--control PORT` | Open the normal window and accept tool calls on `127.0.0.1:PORT` (this machine only). Every call is an ordinary undo step in the window, so a person can watch, undo or correct what the agent does. |
| `--connect PORT` | With `--mcp`: forward every tool call to the window listening on PORT instead of working on a document of its own. File paths are then checked by the window, against the window's `--allow-path`. |

## Setting it up in an MCP client

Most clients take a command and arguments, for example:

```json
{
  "mcpServers": {
    "flowdraft": {
      "command": "C:\\Tools\\flowdraft.exe",
      "args": ["--mcp", "--allow-path", "C:\\work\\flowsheets"]
    }
  }
}
```

To watch the agent draw, start the window with `flowdraft --control 47000 --allow-path C:\work\flowsheets` and
use `"args": ["--mcp", "--connect", "47000"]` for the client.

## The control channel

One JSON request per line, one JSON response per line:

```
-> {"id": 1, "tool": "add_block", "arguments": {"stencil": "pid/centrifugal-pump", "x": 260, "y": 200, "tag": "P-101"}}
<- {"id": 1, "ok": true, "result": {"id": 3, "tag": "P-101", "kind": "pump", "ports": [...], ...}}
-> {"id": 2, "tool": "add_stream", "arguments": {"from": {"block": "P-101", "port": "suction"}, "to": {"block": "P-101", "port": "discharge"}}}
<- {"id": 2, "ok": false, "error": "A stream cannot end at an outlet port: end it at an inlet."}
```

## Tools

Coordinates are page units (96 to the inch, `y` grows downwards); pages count from 1. Ids are the
numbers FlowDraft gives shapes and streams (they are also the ids in the model file, see
`docs/flowsheet-model.md`). A block can be named by its id or by its **tag** ("P-101"); a port by its
id ("suction") or its position number. Quantities are `{"value": 25, "unit": "°C"}`, `[25, "°C"]` or
`"25 °C"`.

| Tool | What it does |
|---|---|
| `new` | Start an empty diagram. |
| `open` `{path}` | Open a diagram file. |
| `save` `{path?}` | Save (to the file it came from, if no path). |
| `export_svg` `{path, page?}`, `export_png` `{path, page?, scale?}` | Write a page as a picture. |
| `render_page` `{path, page?, scale?}` | Draw a page to a PNG so the agent can look at it. |
| `list_stencils` `{category?, search?}` | The symbols that can be placed, with their ports and block kind. |
| `add_block` `{stencil` or `shape, x, y, tag?, kind?, unit_op?, size?, ports?, page?}` | Place a block. `unit_op` is `{"kind": ..., "params": {"outlet_pressure": "5 bar(g)", "efficiency": 0.75, "duty": {"calculated": true, "unit": "kW"}}}`. Returns the block with its port ids. |
| `add_stream` `{from, to, role?, name?, specs?, routing?, text?, page?}` | Connect two blocks. `from` / `to` are `{"block": ..., "port": ...}`. `role` is `material` (default), `energy`, `signal` or `line`. A wrong connection is refused and nothing changes. |
| `set_properties` `{id, properties}` | Shapes: `text`, `tag`, `data`, `size`, `rotation`, `unit_op`, `ports`. Streams: `text`, `stream` (`role`, `name`, `specs`). |
| `get_properties` `{id}` | One block or stream, including its results. |
| `delete` `{ids}` | Delete blocks or streams. |
| `move` `{id, x, y}` or `{id, dx, dy}` | Move a block; its streams follow. |
| `check_flowsheet` `{page?}` | The issues (unconnected ports, no source or destination, direction conflicts, duplicate names, missing specs). |
| `export_model` `{path?, page?}` | The `risol-model` v2 file for the engine; written to `path`, or returned. |
| `apply_results` `{path}` or `{results}` | Store results (`risol-results` v2, or v1) in the diagram. |
| `clear_results` | Remove them. |
| `set_components` `{components}` | Replace the component list `[{id, name, cas?}]`. |
| `set_environment` `{propertyPackage?, packageMode?, name?, customModels?, options?}` | The property environment the engine uses; only the fields given change. `options`: `checkFreezeOut`, `freezeOutDelta_K`, `phaseTolerancePct`, `emulsionEnabled`. |
| `set_unit_set` `{name}` | `SI`, `Metric`, `US` or `Custom`. |
| `set_solver_options` `{maxIterations?, tolerance?, recycleAcceleration?, timeoutSeconds?, command?}` | How the engine iterates, and the command that runs it (`python -m risol solve {model} {results}`). The environment variable `FLOWDRAFT_SOLVER` gives the command a headless server starts with. |
| `run_solver` `{scope?, target?, command?}` | Export the model, run the engine (`<engine> solve <model> <results> --events ndjson`), wait for it, apply its results. Returns `converged`, `aborted`, `exit_code`, `iterations`, `warnings`, `errors`, `applied` and the end of the log. Against a window the call is answered when the run ends, and the window keeps drawing meanwhile. |
| `get_run_log` `{since?}` | The message log of the last run: lines (`index`, `t_ms`, `level`, `text`), counts, `running`. |
| `abort_run` | Ask a running engine to stop (its results are not applied). Useful against a window; a headless server waits inside `run_solver`. |
| `inspect_document` | Pages, blocks (ports, parameters, results), streams (specs, results), components, environment, unit set, solver options and run status. |

Errors come back as plain sentences that say what to change ("P-101 has no port "nope" (ports:
suction, discharge)."). Over MCP they arrive as a tool result with `isError: true`.

## Worked example: Feed, Pump, Heater, Flash

The calls below (shown as `tools/call` arguments) draw the flowsheet of `docs/flowsheet-model.md`,
check it and export the model. `tests/mcp.rs` runs exactly this against the real program over pipes.

```
set_components   {"components": [{"id": "water", "name": "Water"}, {"id": "ethanol", "name": "Ethanol"}]}

add_block  {"stencil": "process/feed",          "x": 100, "y": 200, "tag": "Feed"}
add_block  {"stencil": "pid/centrifugal-pump",  "x": 260, "y": 200, "tag": "P-101",
            "unit_op": {"params": {"outlet_pressure": "5 bar(g)", "efficiency": 0.75}}}
add_block  {"stencil": "pid/air-cooler",        "x": 440, "y": 200, "tag": "E-101", "kind": "heater",
            "unit_op": {"params": {"outlet_temperature": "80 °C", "duty": {"calculated": true, "unit": "kW"}}}}
add_block  {"stencil": "pid/vertical-drum",     "x": 640, "y": 200, "tag": "V-101",
            "unit_op": {"params": {"pressure": "1.5 bar(a)", "duty": "0 kW"}}}
add_block  {"stencil": "process/product",       "x": 640, "y": 60,  "tag": "Vapour"}
add_block  {"stencil": "process/product",       "x": 640, "y": 360, "tag": "Liquid"}

add_stream {"from": {"block": "Feed",  "port": "out"},       "to": {"block": "P-101", "port": "suction"},
            "specs": {"temperature": "25 °C", "pressure": "1.01325 bar(a)", "mass_flow": "1000 kg/h",
                      "composition": {"water": 0.7, "ethanol": 0.3}}}
add_stream {"from": {"block": "P-101", "port": "discharge"}, "to": {"block": "E-101", "port": 0}}
add_stream {"from": {"block": "E-101", "port": 1},           "to": {"block": "V-101", "port": "feed"}}
add_stream {"from": {"block": "V-101", "port": "vapour"},    "to": {"block": "Vapour", "port": "in"}}
add_stream {"from": {"block": "V-101", "port": "liquid"},    "to": {"block": "Liquid", "port": "in"}}

check_flowsheet  {}
export_model     {"path": "example.model.json"}
render_page      {"path": "example.png"}
save             {"path": "example.json"}
```

After a simulator answers with a results file, `apply_results {"path": "results.json"}` puts the numbers on
the drawing (stream tags, status badges) and `get_properties` / `inspect_document` return them with each
block and stream.

To let FlowDraft run the engine itself, set the environment and the command, then run (`tests/mcp.rs` does this with the
built-in fake engine, which needs no Python):

```
set_environment    {"propertyPackage": "Peng-Robinson"}
set_unit_set       {"name": "Metric"}
set_solver_options {"maxIterations": 100, "tolerance": 1e-6, "command": "python -m risol solve {model} {results}"}
run_solver         {}
get_run_log        {}
```

## Notes

* The server never starts a window and never reads outside `--allow-path`. A window started with
  `--control` accepts calls from any program on the same machine, so use it on a machine you trust; bind
  address and port are not configurable on purpose (127.0.0.1 only).
* Tool calls from the control channel run on the window's own thread between frames, so the window stays
  responsive and never sees half-finished edits.
* The `--mcp` server keeps one document per process; run several processes for several diagrams.
