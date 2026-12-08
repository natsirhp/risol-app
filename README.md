# RiSol

A desktop app for drawing process flow diagrams and simulating them. You draw the flowsheet (feeds, pumps, heat
exchangers, separators, columns, reactors), the app checks it, a separate engine solves it, and the results come back
onto the drawing: stream tags, block states and duties.

It is written in Rust with egui. It builds and runs on Windows; the code is portable to Linux and macOS.

![Oil column example, solved](docs/images/oil-column-solved.png)

## What it does

- **Drawing.** Pages, layers, groups, rulers and guides, connectors that stay glued and re-route, title blocks,
  P&ID symbols and line types, SVG/PNG/PDF export.
- **Process data on the drawing.** Every block has typed ports and parameters, and every stream has conditions and
  a composition. A degrees-of-freedom check colours each block: green when it is fully specified, red when something
  is missing.
- **Simulation.** Run All, Run page or Run selection sends the flowsheet to the
  [RiSol engine](https://github.com/natsirhp/risol-engine) and shows progress, messages and results. Stream tables, block reports and
  scenario tables can be exported.
- **Components and oils.** A component library, pseudo-components typed in by properties, and oil assays: enter a TBP
  or ASTM D86 curve and SG, choose the number of cuts, and the app estimates MW, Tc, Pc, ω, Rackett Z and ideal-gas
  Cp for each cut.
- **Paste from a spreadsheet.** A column or block of numbers copied from Excel fills the assay curve, the
  pseudo-component grid or a stream composition in one go.
- **Agent access.** An MCP server (`--mcp`) lets an AI agent draw, check and run flowsheets.

![Oil assay cut into pseudo-components](docs/images/oil-assay-cuts.png)

When a column spec is missing, the column turns red, and so do its condenser and reboiler loops:

![Column with a missing spec](docs/images/oil-column-spec-missing.png)

## Build

```
cargo build --release
cargo run --release -- --risol      # open in RiSol (process) mode
cargo test --lib                    # unit tests
```

The **Examples** menu on the RiSol tab has ready flowsheets: feed–pump–heater–flash, gas compression, a
depropanizer, an absorber–stripper with recycle, an equipment train and an oil column with 16 pseudo-components.

Simulating needs the engine and its Python environment; see [DEVELOPER.md](DEVELOPER.md). The drawing side works
without them.

## Repository layout

| Folder | Contents |
| --- | --- |
| `src/` | the app: model, editor, drawing, process data, assays, UI |
| `stencils/` | block and P&ID symbols (SVG) |
| `docs/` | the flowsheet model contract, the MCP tools and JSON schemas |
| `tests/` | contract tests against the schemas |
| `contract/` | reference model and results files |

[DEVELOPER.md](DEVELOPER.md) has the command-line options, the GUI self-test and the code structure.

## Status

A personal project, still in progress. The physical property methods are published correlations and the engine
reproduces its reference cases, but nothing here has been validated for design work. Don't use the results for real
equipment without checking them against an established simulator.

## Licence

Copyright © 2026. All rights reserved. The code is published so that others can read it. No licence is granted to
copy, modify or redistribute it. Issues are welcome; pull requests are not accepted.
