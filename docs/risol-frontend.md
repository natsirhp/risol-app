# FlowDraft as the front end of RiSol

FlowDraft draws, sets data, runs and shows results; **RiSol** (the separate Python program in `engine/`) solves. They meet only
through the frozen contract (`risol-model` / `risol-results` v2, NDJSON events, abort on standard input; see
`docs/flowsheet-model.md` and `docs/engine-handoff.md`). The window title stays "name - FlowDraft"; RiSol is named wherever the
solver is meant.

## How to run

1. **Process tab > Examples** (or File > New > "RiSol: flash" / "RiSol: depropanizer") builds a typed PFD with its data filled in.
2. **Process tab > Run RiSol.** The Message Log pane opens and fills while RiSol works; the block being solved has a spinner; Abort
   stops the run (nothing is applied). When RiSol ends cleanly the results appear as stream tags, status badges and, on request,
   a stream table (Process > Stream Table). *Clear results* removes them (one undo step).
3. If RiSol cannot solve something, its message is listed in the Message Log and in the Flowsheet pane, the object it is about is
   selected, and a dialog shows the text (for example "E-101 is under-specified: one of outlet_temperature, duty ...").

## The RiSol group (Process tab)

| Button | What it does |
|---|---|
| Components | the chemical components compositions refer to |
| Environment | property package (RiSol's own list: Peng-Robinson, SRK and NRTL run; the others are declared, not run yet), options, unit set |
| Solver Options | which engine to run, **Test connection**, and the iteration options written into the model |
| Run RiSol / Abort | start a run; ask it to stop |
| Message Log | the live log of the last run (warnings and errors counted on the button) |
| Clear results | remove the stored results |
| Units | the unit set RiSol shows its results in (the files stay SI) |
| Examples | the two example flowsheets |

## Where the RiSol path is set

*Solver Options* (Process tab) holds the **solver command**. The default is RiSol's launcher:

```
"<folder>\engine\bin\risol.cmd" run {model} --out {results}
```

FlowDraft looks for `engine\bin\risol.cmd` next to the program or in any folder above it (so a build in `app\target\...` finds
`..\engine\bin\risol.cmd` from `app\`), and in the file named by the environment variable `RISOL_LAUNCHER`. The command is stored in
`%APPDATA%\FlowDraft\settings.json`. To use another copy of RiSol, type its full path in the command.

The launcher itself finds Python from the `RISOL_PYTHON` environment variable or the line `RISOL_PYTHON=...` in
`engine\bin\risol.config` (see `engine/README.md`, "Run RiSol"). If the launcher or its Python is missing, Run RiSol says so and opens
Solver Options instead of failing silently.

* **Engine** list: *RiSol* (the launcher), *Demo engine* (built into FlowDraft, returns canned results, **calculates nothing**, and says so
  in the dialog, the Message Log and the status bar) and *Custom command*.
* **Test connection** runs `risol --version` (up to 60 s, the window stays live) and shows RiSol's version, the contract versions and
  every property package with its status (implemented / declared), or the reason it could not connect (exit code 9 = the launcher could
  not start Python). The demo engine has nothing to test.

## Column settings

Select a column block: Shape Data > COLUMN SETTINGS (add them with *Add column settings*). Fields: stages, feed stage, condenser
(total / partial / none), reboiler, top pressure and pressure drop per tray (any pressure unit), and a list of specifications with a
kind, a component (for purities and recoveries), a value and a unit. The kinds are SimData SD-18 (`catalog/column_settings.csv`).
The settings are written into the model as the block's `column` object. Check Flowsheet reports a feed stage outside the column or a
purity without a component, and a column with no specification. Side draws, pumparounds and efficiencies are not edited yet.

## What was tested

* `cargo test`: unit tests (command line, launcher lookup, version command, column settings, example flowsheets) and
  `tests/risol_launcher.rs`, which runs both examples on the real RiSol, the connection test and a failure that must land on the
  offending block (each skipped with a message when RiSol is not installed).
* The self-test (`FLOWDRAFT_SELFTEST=1 flowdraft --screenshot shots/selftest.png`): section "RiSol 1" draws the example from the menu,
  runs the real RiSol through the ribbon, checks the applied results (split flash, material balance, heater duty), the Solver dialog and
  Test connection, an under-specified heater, the column settings and the depropanizer run.
* Screenshots: `shots/risol-run.png` (results on the PFD, Message Log) and `shots/risol-column.png` (column settings, results);
  made with `FLOWDRAFT_RISOL=flash|column flowdraft --screenshot ...`.

## RiSol mode and the RiSol look (round 8)

RiSol is the same program as FlowDraft with its own face, the way a simulator add-in differs from its drawing host.

```
flowdraft.exe --risol
```

| | Plain FlowDraft | `--risol` |
|---|---|---|
| Window and taskbar icon | FlowDraft's blue line glyph | the RiSol colour icon (green tile, orange flask) |
| Window title | `name - FlowDraft` | `name - RiSol` |
| Logo in the title strip | FlowDraft glyph | RiSol colour logo |
| First ribbon tab | Home | **Process** (the RiSol group) |
| Taskbar identity (Windows AppUserModelID) | the program's default | `RiSol.FlowDraft.RiSol.1`, so the taskbar does not group it with FlowDraft |

Everything else (drawing, files, solving) is identical; plain FlowDraft is unchanged when `--risol` is not given.

### The icon (original artwork)

`assets/risol/`: `risol.svg` (full detail, 40 px and up), `risol-small.svg` (simplified, bolder, used at 16 to 32 px),
`risol-<16|20|24|32|40|48|64|96|128|256>.png` and `risol.ico` (16, 24, 32, 48, 64, 128, 256; PNG-compressed entries).
The palette is the state palette of spec 10.5 (green `1F6F43`, blue `1D4F91`, orange family). Nothing is taken from another product's
icons, shapes or colours. `shots/risol-icons.png` is the contact sheet (every size on light and dark, 16 px and 32 px magnified).

Regenerate the files after editing the SVGs:

```
flowdraft.exe --make-risol-icons assets\risol shots\risol-icons.png
```

The window renders its icon from the SVGs embedded in the program (`src/brand.rs`), so the program needs no icon file at run time.

### Colour icons in the ribbon

The RiSol group's buttons have colour icons drawn in code (`src/ui/risol_icons.rs`): Run (green disc, white play), Abort (red disc, white
stop square), Components (three linked atoms), Environment (dial from green to orange), Solver Options (three sliders), Message Log (sheet with
a warning badge), Clear results (table with a red cross), Examples (two blocks and a flow arrow with a spark). A disabled button shows the
same drawing washed out to grey. The other tabs keep FlowDraft's grey line icons.

### Starting it: `RiSol.lnk`

```
powershell -ExecutionPolicy Bypass -File app\scripts\make-risol-shortcut.ps1
```

writes `RiSol.lnk` in the project folder (target `flowdraft.exe --risol`, icon `risol.ico`). It uses `app\target\release\flowdraft.exe`,
else `...\debug\...`; `-Exe` and `-OutDir` override. It refuses to write into the Desktop or the Start menu: copy or pin the file yourself.
The shortcut does not start the engine; **Run RiSol** finds `engine\bin\risol.cmd` as before. A pinned shortcut is matched to the window by
program and arguments; the process also sets its own AppUserModelID, which keeps the window out of FlowDraft's taskbar group.

### Checks

`flowdraft.exe --risol --screenshot shots\risol-mode.png` (picture of RiSol mode); self-test section "RiSol 2" (7 checks: plain FlowDraft
unchanged, RiSol mode title / tab / logo, taskbar id, colour icon at 16 and 256 px, `risol.ico` sizes, the eight ribbon icons, return to
FlowDraft); unit tests in `brand.rs` (render at every size, colour, legible at 16 px, ico layout), `risol_icons.rs`, and `taskbar.rs` (the
AppUserModelID is set and read back).

## Gas compression example and the compressor block (round 9)

**Process tab > Examples > Gas compression** (or File > New > "RiSol: gas compression") builds Feed -> compressor K-101 -> Product, filled in so
**Run RiSol** works at once: methane / ethane 50:50 (mole), 5000 kg/h, 30 C, 10 bar(a), compressed to 30 bar(a) with isentropic efficiency 0.75.
On RiSol (Peng-Robinson with Peneloux) the discharge is about 117.5 C, the shaft power 234.0 kW and the isentropic power 175.5 kW.

- **Compressor block.** Shape Data fields: `outlet_pressure` or `pressure_ratio` (give exactly one), `isentropic_efficiency` (default 0.75); the
  engine also reads `polytropic_efficiency` when it is added as a parameter. `power` is calculated.
- **Results on the drawing.** Stream tags show T, P and mass flow; K-101 gets a small tag above the symbol: shaft power, pressure ratio and
  isentropic efficiency (`W 234.0 kW`, `PR 3.00`, `ηs 0.750`). Pumps show their power the same way. The tags follow *Stream tags* in the Results group.
- **Energy streams are drawn dashed** (red), so they read as "not material" on a black-and-white print. The example has no energy stream: the
  power port is not connected and, like every typed port, is drawn only when the block is hovered or selected.
- **Errors** come from the engine and land on K-101: liquid or two-phase inlet ("not a gas"), outlet pressure not above the inlet pressure,
  both or neither of outlet pressure and ratio, efficiency outside 0..1.
- The saved example with its results is `engine/examples/gas-compression.flowdraft.json` (written by the self-test; open it with File > Open).
- Checks: self-test section "RiSol 1" (4 more checks on the real engine), `shots/risol-compressor.png` (`FLOWDRAFT_RISOL=compressor flowdraft --risol --screenshot ...`).
