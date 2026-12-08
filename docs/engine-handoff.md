# Engine hand-off: what the RiSol engine session needs from FlowDraft

One page for the engine side. FlowDraft (the editor) is finished with round 3d; this is what to copy, what to run,
and what FlowDraft expects. The full format is in `docs/flowsheet-model.md`.

## What to copy

| From `app/` | What it is | Rule |
|---|---|---|
| `docs/schema/*.schema.json` | the four draft-07 schemas | they are **the engine's own files** (`engine/contract/schema/`); FlowDraft's copies are identical and a test fails if they differ. If the engine changes a schema, copy it into `app/docs/schema/` and `app/contract/`, do not edit it there. |
| `contract/` | the worked example: `*.flowdraft.json` (the drawing), `*.v2.model.json` (the model FlowDraft must export), `*.v2.results.json` (the answer), and the v1 files for migration | same: copied from `engine/contract/`; re-copy, never edit |
| `docs/flowsheet-model.md` | the human-readable contract | where it differs from a schema, the schema wins |

## What FlowDraft sends

`risol-model` v2: `components`, `environment` (package id, mode, options), `unitSet`, `solverOptions`, `blocks`
(`unitOp` = catalogue key, `params` as UnitValues with a `state`, `ports` with `role` / `multi` / `required`), `streams`
(`spec` UnitValues). Every number is SI (`value == siValue`, `unit` the SI symbol); read `siValue`. FlowDraft ids are
text and are the keys of the results. Block kinds map to catalogue keys like this (`contract::UNITOP_KEYS`):

`source`, `sink`, `mixer`, `splitter`, `flash_tank`, `heater`, `cooler`, `heat_exchanger_2side`, `pump`, `compressor`,
`expander`, `valve_jt`, `column`, `reactor_conversion`, `recycle`, `solver`, `generic`.

The `column` object that the engine's stage E2 reads (`"column": {...}` on a block) **is written since round 7** for a column block
that has column settings (Shape Data > COLUMN SETTINGS): stages, condenser, reboiler, pressure (condenser, stage drop), feed stage and
the specifications of SimData SD-18. A column without settings exports its flat parameters only. Side draws, pumparounds and efficiencies
are not written.

## What FlowDraft runs

```
<engine> solve <model.json> <results.json> --events ndjson [--scope project|flowsheet|block --target ID]
```

The user's command is whatever they typed in Solver settings, with `{model}` and `{results}` replaced by quoted file
paths; FlowDraft appends `--events ndjson` (and `--scope` / `--target`) if the command does not have them. FlowDraft
starts the process itself (no shell), with a pipe on standard input, output and error.

| Exit code | Meaning |
|---|---|
| 0 | finished: converged or not, see the results |
| 2 | bad input (the log shows "exit code 2: bad input"; put the reason on standard error, it appears in the log) |
| 3 | crash (print the traceback on standard error) |

**Events** (standard output, one JSON object per line): `solve.started {runId, scope, objectCount}`,
`solve.block.started {blockId, index}`, `solve.block.finished {blockId, status, evaluations, wallTimeMs}`,
`solve.recycle.iteration {blockId, iteration, residual}`, `solve.warning {code, object, message, severity}`,
`solve.results.patch {patches: [{object, property, value, siValue, state}]}` (optional), `solve.finished {runId,
converged, totalTimeMs, warningCount, aborted?}`. Extra event types are fine (the engine's `solve.column.iteration` is
logged as text); lines that are not JSON are logged too. Block statuses `failed` and `approximate` / `skipped` show as an
error / warning in the log.

**Control** (standard input, one JSON object per line): `{"type":"abort"}`, `{"type":"pause"}`, `{"type":"continue"}`.
Read standard input on its own thread; FlowDraft never closes it before the end.

## When the results are read

After the process has **exited with code 0** and `solve.finished` was seen. So write the results file completely before you
exit; it does not have to exist when `solve.finished` is printed (the engine's current order, finished event then file, is
fine). The run summary FlowDraft shows comes from `run` in the results file and the events: `converged`, `iterations`,
`wallTimeMs`, `warnings[]`.

## What FlowDraft expects when a run is aborted

1. FlowDraft writes `{"type":"abort"}` to standard input and waits (it ends the process after 10 seconds if the engine has
   not exited; the same happens at the `timeoutSeconds` of the solver options, which FlowDraft enforces itself).
2. The engine stops at the next block or iteration boundary, writes the results file for what it has solved with
   `run.aborted: true` and `run.converged: false`, prints `solve.finished {..., converged: false, aborted: true}` and exits
   with code **0**.
3. FlowDraft shows "Run aborted" in the log and applies **nothing**: the diagram keeps the results it had before. (If the
   engine exits without `solve.finished` after an abort request, FlowDraft treats it as aborted too.)

The engine's stage E1 already behaves this way (`engine/risol/cli.py`, `events.py`); `flowdraft --fake-engine` is a stand-in
that does, for testing FlowDraft without Python.

## Open points for the engine side

* `engine/contract/*.v2.results.json` shows `molecular_weight` as 26431 (unit `kg/kmol`) for a 26.4 g/mol mixture: the
  stage E2 unit layer applies the molecular-weight factor twice. FlowDraft keeps the number as sent.
* FlowDraft writes `role: ""`, `multi: false` and `required` = "material inlet or outlet" for ports until the stencil
  sidecars carry the catalogue's values.
* FlowDraft sends the `column` object for a column with settings (round 7); it does not send `customUnits`.
* The default solver command is now RiSol's launcher, `engine\bin\risol.cmd run {model} --out {results}` (round 7, `docs/risol-frontend.md`);
  `solve MODEL RESULTS` still works if a command uses it. FlowDraft appends `--events ndjson` as before and, to show an engine message on the
  object it is about, matches a warning's `object` (the block tag or the stream name) and a failed block's `messages` to FlowDraft's ids.
