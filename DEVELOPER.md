# FlowDraft

A desktop diagramming app for process and control engineers, written in Rust
with egui/eframe. Windows first; the code is portable to Linux and macOS.

## Build and run

```
cargo build --release
cargo run --release                 # opens with an example diagram
cargo run --release -- my.json      # opens a file
cargo test                          # model + undo/redo unit tests
```

Command-line options:

| Option | What it does |
| --- | --- |
| `FILE.json` | open a diagram |
| `--export-svg OUT.svg` / `--export-png OUT.png` | export a whole page (sheet + background page) without opening a window (`--page N`, default 1) |
| `--export-model IN.json OUT.model.json [--page N]` | write the flowsheet model (SI, ids) a simulator reads; see `docs/flowsheet-model.md` |
| `--apply-results IN.json RESULTS.json OUT.json` | store a simulator's results in a copy of the diagram |
| `--check IN.json [--page N]` | list flowsheet problems; exit code 1 if there are any, 2 on a file error |
| `--mcp [--allow-path DIR] [--connect PORT]` | MCP server on stdin/stdout so an AI agent can draw and check flowsheets; files only below DIR; see `docs/mcp.md` |
| `--control PORT [--allow-path DIR]` | open the window and accept the same tool calls on 127.0.0.1:PORT (each one is an undo step) |
| `--fake-engine solve MODEL RESULTS [--events ndjson]` | a stand-in for the RiSol engine (tests and demos): canned events, made-up results, honours abort |
| `--screenshot OUT.png` | open without taking focus, draw ~120 frames, save the window picture, exit |

Setting `FLOWDRAFT_SELFTEST=1` together with `--screenshot OUT.png` replays
scripted mouse and keyboard input through egui (200 checks): move/drop/label/
connect, the 8 resize handles, rotation, copy/paste/duplicate, align and
distribute, page tabs, save-close-reopen, SVG/PNG export, the stencil
library, and every Visio-style item (page setup, rulers and guides, ribbon,
Size & Position, background pages, AutoConnect, dynamic glue and routing,
line jumps, dynamic grid, Ctrl/Shift drag, groups, layers, flips, auto align,
Format Painter, Find and Replace, text format and handle, connection point
tool, Shapes window, Shape Data, Format Shape, Pan & Zoom, title block,
tiled PDF). Results go to `OUT-report.txt`; exports and round-trip files are
written next to it.

### Windows toolchain notes

The project builds with the GNU Rust toolchain without a separate MinGW
install. Two things make that work:

* `Cargo.lock` pins `parking_lot`, `parking_lot_core`, `libloading`, `arboard`
  and `webbrowser` to releases that don't need `dlltool` (raw-dylib linking).
  Run `cargo update` with care; check the build afterwards.
* `build.rs` supplies a stand-in `libshlwapi.a` that forwards to the import
  library shipped in `windows_x86_64_gnu`.

With the MSVC toolchain neither is needed.

## Features


FlowDraft also keeps optional process data (typed ports, streams, unit
operations, components) and exchanges it with a separate simulator as JSON;
see `docs/flowsheet-model.md`. In the app (Process tab):

* **Streams:** draw material (blue), energy (red) and signal streams from an
  outlet port to an inlet port; a wrong connection is refused with a message.
  Ports show on hover or selection (hollow arrow = inlet, filled arrow =
  outlet, colour = kind). Streams carry a numbered name and a label above the
  line.
* **Shape Data pane:** a block's kind, parameters (value, unit, "calc"
  for solver outputs) and ports; a stream's role, name, T / P / flows /
  vapour fraction and a composition table driven by **Components**.
* **RiSol:** Components, Environment, Solver Options, **Run RiSol**, Abort, Message Log, Clear results and **Examples** (two typed
  flowsheets that run at once: Feed-Pump-Heater-Flash and a depropanizer). The default engine is RiSol's launcher
  (`engine\bin\risol.cmd`); Solver Options has a *Test connection* button; the built-in demo engine is labelled as such
  (`docs/risol-frontend.md`).
* **Flowsheet:** Check Flowsheet (a list of problems; click one to select it),
  Export Model, Import Results.
* **Results:** stream tags (choose the values), status badges on blocks and a
  stream table shape, all on a "Results" layer you can hide. Results are not
  included in SVG/PNG/PDF export.
* **Symbols:** pumps, compressors, exchangers, drums, columns, valves and the
  reactor have typed ports; the new "Process Blocks" group adds Feed, Product,
  Mixer and Splitter.

* **Page:** white sheet with a shadow on a grey workspace; Page Setup (A4-A0,
  Letter, Tabloid, custom mm; portrait/landscape; drawing scale; mm/inch);
  auto-size grows the page by whole sheets; page breaks; Fit page.
* **Rulers and guides:** top and left rulers in page units with cursor
  markers; drag a guide out of a ruler and shapes snap to it.
* **Window:** title strip with FlowDraft's glyph, Quick Access Toolbar (Save,
  Undo, Redo, Touch/Mouse mode) and a Tell Me box that finds and runs commands.
  **Ribbon:** FILE (backstage: Info, New, Open, Save, Print, Export, Options)
  + Home, Insert, Design (themes and variants with live preview), Process,
  Review and View tabs, plus Picture Tools / Container Tools when selected;
  icons on every command, dropdown menus, galleries that preview on hover,
  collapse with Ctrl+F1, KeyTips on Alt. **Status bar:** page, language,
  editable width/height/angle, presentation mode, Fit, zoom slider.
* **Pages:** tabs (add, rename, duplicate, reorder, delete), All pages menu,
  background pages; Borders & Titles puts a border and an engineering title
  block on a background page.
* **Shapes window:** Quick Shapes, P&ID stencils (open/close per document via
  More Shapes), search results, list view with full names or icons;
  resizable and collapsible. Click a master to use it with AutoConnect, drag
  it onto the page, double-click to add it.
* **Editing:** move, 8 resize handles (Shift keeps proportions), rotate,
  flip (Ctrl+H / Ctrl+J), Ctrl+drag copies, Shift+drag constrains, arrow
  nudge (Shift = 1 unit), dynamic grid hints, group / ungroup (Ctrl+G /
  Ctrl+Shift+U) with select-inside, align, space, auto align & space, z-order,
  cut/copy/paste/duplicate, undo/redo (200 steps).
* **Connectors:** straight, elbow or dynamic (routes around shapes); point
  glue or shape glue; AutoConnect arrows; arrowheads; line jumps (arc or gap,
  per page); P&ID line types (process, signal, pneumatic, electrical).
* **Text:** double-click or F2; font family, size, colour, bold, italic,
  underline, alignment, text angle, text background, movable text block;
  Text tool (Ctrl+2).
* **Task panes:** Format Shape, Size & Position (with pin position), Shape
  Data (fields per stencil), Layers (show, print, lock, colour, assign).
* **Tools:** Pointer (Ctrl+1), Text (Ctrl+2), Connector (Ctrl+3), Connection
  point (Ctrl+Shift+1: Ctrl+click adds, Delete removes), Format Painter,
  Find and Replace (Ctrl+F), Pan & Zoom window.
* **Files:** New, Open, Save, Save As (JSON), export SVG and PNG of the whole
  sheet, export PDF, Print (PDF tiled onto smaller paper, opened in the PDF
  viewer). Asks before throwing away unsaved changes.

## P&ID stencils (version 2, part 1)

* Symbols load from `stencils/<category>/<name>.svg` plus an optional JSON
  sidecar (id, name, category, connection points, default size, text
  position); see `stencils/README.md`. The folder is found next to the
  program (or a parent folder), via `FLOWDRAFT_STENCILS`, or chosen with
  **Stencils → Choose stencil folder**. **Stencils → Reload** re-reads it.
  Broken files are skipped with a warning.
* Symbols are drawn with resvg, stretched into the shape box, rotated with
  the shape and recoloured with the shape's line colour and width.
* 63 symbols (ISA-5.1 / ISO 10628 style, black line, no fill) in 8 groups:
  Equipment - General (filter, agitator, static mixer, fan/blower, cooling
  tower, ejector, belt conveyor), Compressors, Heat Exchangers (shell and
  tube, air cooler, fired heater, plate, kettle reboiler, double pipe,
  condenser), Pumps (centrifugal, positive displacement, vertical inline,
  gear, screw, vacuum), Vessels (vertical/horizontal drums, drum with boot,
  columns with trays/packing, jacketed reactor, sphere, cone-roof tank),
  Valves and Fittings (gate, globe, ball, butterfly, check, control, PSV,
  three-way, angle, needle, diaphragm, plug, motor-operated, solenoid,
  normally-closed variants, reducer, blind, spectacle blind, Y-strainer,
  steam trap, flange), Instruments (field, DCS, shared display, interlock,
  ESD, orifice plate, rotameter, thermowell), Piping (off-page connector,
  line number tag, insulation, heat tracing).
* Each stencil's sidecar lists its Shape Data fields (`shape_data`), copied
  onto every shape made from it.
* Line types: process line, instrument signal (dashed), pneumatic (`//`),
  electrical (`///`) — pick one in the left panel, or change a selected
  line's type in the properties panel.
* Instrument bubbles split their text: tag letters on top, loop number below
  (`FIC-101` → FIC / 101).
* Shapes made from stencils store their connection points in the file, so
  diagrams still open (with placeholders) without the stencil folder.
* The example has a "P&ID" page drawn with the symbols: A3 landscape, title
  block on its background page, line jumps, and Shape Data tags.
* The example also has a "PFD" page: the worked flowsheet (Feed, pump, heater,
  flash drum, vapour and liquid products) drawn from typed symbols, with
  parameters, stream specs and components. Run Process > Check Flowsheet on it
  (no problems), Export Model, or give it to an AI agent (`docs/mcp.md`).

## Using FlowDraft with the RiSol engine

FlowDraft draws the flowsheet; **RiSol** (a separate program, `engine/`) solves it. They share two JSON files and a
small run protocol, all described in `docs/flowsheet-model.md`:

1. **Model.** Draw the flowsheet from the Process Blocks, give it components (Process > Components), a property
   package and unit set (Process > Environment) and engine options (Process > Solver settings). *Export Model* writes
   `risol-model` v2: every number SI, each block's `unitOp` a key of the SimData catalogue, every value a
   `{value, siValue, unit, state}`. Older `flowdraft-model` v1 files are still read.
2. **Run.** *Run RiSol* (Process tab) exports the model, starts RiSol's launcher (`engine\bin\risol.cmd run {model} --out {results}`
   with `--events ndjson`) and shows its events in the **Message Log** pane while the window stays live; the block being solved shows
   a spinner; *Abort* stops the run. Solver Options sets the command and tests the connection. With no engine at hand, choose
   *Demo engine* there (`"flowdraft.exe" --fake-engine solve {model} {results}`): canned results, not a simulator.
   An error of RiSol is shown on the block or stream it is about.
3. **Results.** When the engine ends cleanly FlowDraft reads `risol-results` v2 once and puts the numbers on the
   drawing (stream tags, status badges, stream table). An aborted run applies nothing. *Import Results* reads a file by hand.
4. **Fixture.** `contract/` holds the engine's own example (the drawing, the model it must export, the answer) and
   `docs/schema/` its JSON Schemas, copied unchanged; `cargo test` fails if FlowDraft and those files drift apart.
5. **Agents.** The same steps are MCP tools (`set_environment`, `set_unit_set`, `set_solver_options`, `run_solver`,
   `get_run_log`, `abort_run`, see `docs/mcp.md`). What the engine side must provide is in `docs/engine-handoff.md`.

## Code structure

```
src/lib.rs        library crate "flowdraft" - no GUI dependency
  model.rs        Document → Page → Shape / Connector, styles, ids
  geometry.rs     points, rects, hit testing helpers
  routing.rs      straight and orthogonal (elbow) connector routing
  drawing.rs      backend-neutral geometry for arrows and labels
  history.rs      generic snapshot undo/redo stack (History<T>)
  editor.rs       all document edits (selection, clipboard, align, pages ...)
                  each one recorded in the undo history
  io.rs           JSON load/save + Importer trait (for .vsdx later)
  contract.rs     the FlowDraft <-> RiSol wire format (v2), environment, unit set, unitOp keys, monikers
  solver_run.rs   running the engine as a child process: events, message log, abort, timeout
  fake_engine.rs  the built-in stand-in engine (--fake-engine)
  export.rs       SVG writer, PNG via resvg, whole-sheet export, PDF
  stencil.rs      stencil folder loading, recolouring, rasterising
  example.rs      the example diagram
src/main.rs       command line, window setup
  tools.rs        the agent tool layer (add_block, add_stream, check, export ...)
  mcp.rs          MCP server (JSON-RPC over stdio)
  control.rs      the localhost control channel
src/ui/           egui front end - replaceable:
  titlebar.rs     title strip: Quick Access Toolbar, Tell Me
  backstage.rs    FILE view (Info, New, Open, Print, Export, Options)
  icons.rs        FlowDraft's own line icons
  looks.rs        quick styles, themes, variants, live preview
  app.rs          window layout, commands, shortcuts, dialogs
  ribbon.rs       ribbon tabs and groups
  canvas.rs       drawing page and mouse/keyboard editing
  rulers.rs       rulers and guide drag-out
  panes.rs        Shapes window, task panes, Find, Print, Pan & Zoom
  panels.rs       Quick Shapes, properties, page tabs
  selftest.rs     scripted UI self-test
```

The GUI only talks to `Editor`; swapping egui for another toolkit means
rewriting `src/ui` and leaving the library alone.

## Ready for version 2

* **Stencils:** done (see above). Possible next steps: more symbol sets
  and a stencil editor.
* **Layers and grouping:** done (Layers pane, Ctrl+G).
* **Visio .vsdx import:** implement `io::Importer` for `.vsdx` and map Visio
  masters/connects onto `Shape`/`Connector`. `format_version` handles
  migrations.

## Process Blocks and block states

The simulator's block symbols (`stencils/Process Blocks/`, 51 `blk/*` symbols, listed first in the library) are generated from SimData's
`catalog/block_icons.yaml`; do not edit them by hand. A block shows its state by outline, a subtly shaded body and a badge: Solved (green), Ready (blue),
Needs data (red), Approximate (orange), Failed (purple), No flow (grey). Process > State colours and View > Block style (Shaded / Flat) change the look.
Examples (Process > Examples): Feed-Pump-Heater-Flash, Depropanizer, Gas compression, Two columns, Gas processing site. See `docs/flowsheet-model.md`.
