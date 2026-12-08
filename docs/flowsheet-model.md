# FlowDraft <-> RiSol exchange format (version 2)

FlowDraft is the editor; **RiSol** is the process engine that solves what FlowDraft draws. They talk through two
JSON files, frozen by round 3d (spec §10.10):

* **model file** (`risol-model`, version 2): FlowDraft writes it, the engine reads it;
* **results file** (`risol-results`, version 2): the engine writes it, FlowDraft reads it.

Both are plain UTF-8 JSON. Neither contains thermodynamic data: components are only names, and the engine brings its
own properties. Results are stored in the drawing in a separate section and never overwrite the inputs.
The engine defines the same files with draft-07 JSON Schemas; copies are in `docs/schema/` and the engine's own
fixtures in `contract/` (see "Schemas and fixtures"). Where this text and a schema differ, the schema wins.

The two examples in this file are checked by a unit test: the model example is exactly what the exporter writes,
and the results example is parsed by the importer (and validated against the schema by `tests/contract.rs`).

## Ids

Every shape and connector in a FlowDraft document has a number that is unique in the document and never
changes. The files write it as text (`"id": "5"`). **Blocks** are shapes, **streams** are connectors.
Results refer to blocks and streams by these ids only; names and tags are for people. Copying a shape
gives the copy a new id.

## Units

Every number in the exchange files is SI. Inside a FlowDraft document, numbers are kept in the unit
the person typed (`value` + `unit`), and the exporter converts them (`value` and `siValue` of a UnitValue are then equal,
and `unit` is the SI symbol; readers use `siValue`):

| Quantity | SI unit in the files | Units FlowDraft converts |
|---|---|---|
| Temperature | `K` | `K`, `°C`, `°F` |
| Temperature difference | `K` | `delta_K`, `delta_C`, `delta_F` |
| Pressure (absolute) | `Pa` | `Pa`, `kPa(a)`, `kPa(g)`, `MPa`, `bar(a)`, `bar(g)`, `psi(a)`, `psi(g)`, `atm` |
| Pressure difference | `Pa` | `delta_Pa`, `delta_kPa`, `delta_bar`, `delta_psi` |
| Mass flow | `kg/s` | `kg/s`, `kg/h`, `t/h`, `t/d`, `lb/h` |
| Molar flow | `mol/s` | `mol/s`, `kmol/s`, `kmol/h`, `mol/h` |
| Power, duty | `W` | `W`, `kW`, `MW`, `MMBtu/h`, `Btu/h` |
| Length, area, volume | `m`, `m2`, `m3` | `m`, `mm`, `cm`, `in`, `ft`, `m2`, `m3`, `L` |
| Fraction | `-` | `-`, `%` |

* Plain `bar`, `kPa` and `psi` mean **absolute**. Gauge units `(g)` add one standard atmosphere
  (101 325 Pa). A pressure *drop* uses the `delta_` units, which have no offset.
* In the model file temperatures and pressures are always **absolute** (K, Pa).
* A block parameter in a unit FlowDraft does not know is passed through unchanged (value and unit as typed).
  A stream spec in a wrong or unknown unit stops the export with an error naming the stream.
* Results use the same SI units. Heat added to a stream and shaft power put into a stream are positive.

## Model file (`risol-model` v2)

```
{
  "format": "risol-model",
  "version": 2,
  "components":    [ { "id", "name", "cas"? } ],
  "environment":   { "id", "name", "propertyPackage", "packageMode", "customModels"?, "options": { ... } },
  "unitSet":       "SI" | "Metric" | "US" | "Custom",
  "solverOptions": { "maxIterations", "tolerance", "recycleAcceleration", "timeoutSeconds" },
  "blocks":  [ { "id", "tag", "unitOp", "params": { name: UnitValue }, "ports": [ ... ] } ],
  "streams": [ { "id", "name", "role", "from", "to", "spec": { ... } } ]
}
```

### UnitValue

Every parameter and every stream spec is `{ "value", "siValue", "unit", "state" }`. FlowDraft writes SI (`value ==
siValue`, `unit` the SI symbol); a reader takes `siValue` and falls back to `value`. `value` and `siValue` are `null` when
nothing is given. A parameter the person typed as text instead of a number also carries `"text"`.

| `state` | Meaning | Where it comes from |
|---|---|---|
| `empty` | no value | FlowDraft: a specified parameter left blank |
| `user_specified` | the person's input | FlowDraft: a specified parameter with a value; every stream spec |
| `calculated_overwritable` | a value the engine calculates; the person may override it | FlowDraft: a parameter marked calculated |
| `calculated_locked` | a result | engine |
| `solver_driven`, `failed`, `extrapolated`, `out_of_range` | engine states | engine |

Reading: `user_specified` and `empty` are inputs; every other state means "calculated".

### environment, unitSet, solverOptions

`environment` is the property environment: `propertyPackage` (a package id; free text is allowed with
`packageMode: "custom"`, optionally with `customModels`), and `options`: `checkFreezeOut`, `freezeOutDelta_K`,
`phaseTolerancePct`, `emulsionEnabled`. A new document has one environment, `Environment 1`, with
`Peng-Robinson`. The package ids FlowDraft offers (spec §10.6, public methods) are in `contract::PACKAGES`; the engine
implements Peng-Robinson and SRK today and answers the others with a warning.

`unitSet` names the active set (`SI`, `Metric`, `US`, `Custom`). It is a display setting of the editor; **numbers in the
files stay SI**. The engine echoes it in its results and shows its own result values in it.

`solverOptions`: `maxIterations` (default 100), `tolerance` (1e-6), `recycleAcceleration` (`wegstein`, `direct` or
`broyden`; default `wegstein`), `timeoutSeconds` (600).

### components

The chemical components of the flowsheet. `id` is what compositions use ("water"); `name` is for display;
`cas` is optional. Nothing else: no properties.

### blocks

One block per shape that has a unit operation. Shapes without one (titles, notes, plain boxes) are not
exported.

| Field | Meaning |
|---|---|
| `id` | shape id (text) |
| `tag` | the tag written on the drawing (Shape Data "Tag", else the first line of the shape's text) |
| `unitOp` | the SimData catalogue key of the unit operation (`catalog/unitops.yaml`), see the table below |
| `params` | parameters by name, each a UnitValue |
| `ports` | the block's connection points, in drawing order |
| `catalog` | optional: the exact SimData catalogue key of the symbol (`"compressor"`, `"separator_2phase_vertical"`); written only for Process Blocks symbols (`blk/*`). `unitOp` stays the FlowDraft kind's key |

Each port of a block that has a `catalog` also gets `catalog_port`: the catalogue port it is a slot of. Slots of a multi port are called
`<port>.<n>` (`inlet.2`, `feed.3`, `side_draw.1`); `catalog_port` is the text before the first dot (`inlet`, `feed`, `side_draw`), `slot` 1
is the one that is required. Readers that do not know the fields ignore them; results are matched by block id as before.

```json
{ "id": "7", "tag": "M-101", "unitOp": "mixer", "catalog": "mixer",
  "ports": [ { "id": "inlet.2", "direction": "inlet", "kind": "material", "label": "Inlet 2", "role": "", "multi": false, "required": false, "catalog_port": "inlet" } ] }
```

**`unitOp` keys.** FlowDraft's block kinds map to the catalogue like this (`contract::UNITOP_KEYS`; a reader maps an
unknown key to the generic block):

| FlowDraft kind | `unitOp` | | FlowDraft kind | `unitOp` |
|---|---|---|---|---|
| `source` | `source` | | `compressor` | `compressor` |
| `sink` | `sink` | | `expander` | `expander` |
| `mixer` | `mixer` | | `valve` | `valve_jt` |
| `splitter` | `splitter` | | `column` | `column` |
| `flash` | `flash_tank` | | `reactor` | `reactor_conversion` |
| `heater` | `heater` | | `recycle` | `recycle` |
| `cooler` | `cooler` | | `adjust` | `solver` |
| `heat_exchanger` | `heat_exchanger_2side` | | `generic` | `generic` |
| `pump` | `pump` | | | |

**Parameters.** The names are free; FlowDraft suggests these when a block of a kind is created:

| Kind | Suggested parameters |
|---|---|
| `splitter` | `split_fraction` |
| `flash` | `pressure`, `temperature`, `duty` |
| `heater`, `cooler` | `outlet_temperature`, `duty`, `pressure_drop` |
| `heat_exchanger` | `duty`, `pressure_drop_hot`, `pressure_drop_cold` |
| `pump`, `compressor`, `expander` | `outlet_pressure`, `efficiency` |
| `valve` | `outlet_pressure`, `pressure_drop` |
| `column` | `stages`, `reflux_ratio`, `pressure` |
| `reactor` | `temperature`, `pressure`, `volume` |
| `adjust` | `target`, `tolerance` |

**Column settings (round 7).** A `column` block may carry the structured settings of RiSol's column engine (SimData SD-18
`catalog/column_settings.csv`): FlowDraft writes them as the block's `column` object, in SI, next to `params`. Shape Data >
COLUMN SETTINGS edits them; a column without them exports its flat parameters only.

```json
"column": {
  "stages": 20, "condenser": "total", "reboiler": true,
  "pressure": { "condenser": 1600000.0, "stage_drop": 1000.0 },
  "feeds": [ { "stage": 10 } ],
  "specs": [ { "kind": "overhead_purity", "component": "propane", "value": 0.92 }, { "kind": "reflux_ratio", "value": 2.5 } ]
}
```

`condenser` is `total`, `partial` or `none`; `specs[].kind` is one of the 14 SD-18 kinds (reflux ratio, reflux or distillate rate,
condenser duty, overhead purity or recovery, top temperature, boil-up ratio or rate, bottoms rate, reboiler duty, bottoms purity or
recovery, bottom temperature); a purity or recovery names a `component`. Side draws, pumparounds and efficiencies are not edited in
FlowDraft yet.

A parameter in a unit FlowDraft does not know is passed through unchanged (value and unit as typed).

**Ports.** `{ "id", "direction", "kind", "label"?, "role", "multi", "required" }`. `id` is stable within the block
("feed", "vapour"; untyped points are `p0`, `p1`, ... by position). `direction` is `inlet`, `outlet` or
`bidirectional`; `kind` is `material`, `energy`, `signal` or `any`. A port the drawing never typed is
`bidirectional` / `any`. `role` is what the port is for ("" when the stencil does not say), `multi` says that several
streams may connect, `required` that a stream must (default: a material inlet or outlet is required, everything else is
optional). The defaults come from the stencil sidecar; files without these keys get the defaults.

### streams

One stream per connector that carries a `material`, `energy` or `signal` stream. Plain drawn lines
(role `line`) are not exported.

| Field | Meaning |
|---|---|
| `id` | connector id (text) |
| `name` | stream name, unique in the document ("1", "2", ... or typed text) |
| `role` | `material`, `energy` or `signal` |
| `from`, `to` | `{ "block": id, "port": port id }`; `port` is `null` when the line is glued to the whole shape; the whole object is `null` when the end is free or on a shape that is not a block |
| `spec` | what is known about the stream (below) |

**Connection rules** (checked by FlowDraft; the engine can rely on them for valid files): a stream goes
from an `outlet` (or `bidirectional`) port to an `inlet` (or `bidirectional`) port. A `material` stream
joins `material` or `any` ports, an `energy` stream `energy` or `any`, a `signal` stream `signal` or `any`.

**spec** (every field optional, UnitValues in SI):

| Field | Meaning |
|---|---|
| `temperature` | K |
| `pressure` | absolute, Pa |
| `molarFlow` | mol/s |
| `massFlow` | kg/s |
| `vapourFraction` | 0 to 1, molar |
| `composition` | component id to a UnitValue fraction (`-`) |
| `basis` | `mole` or `mass`; only present with `composition` |

## Results file (`risol-results` v2)

```
{
  "format": "risol-results",
  "version": 2,
  "unitSet"?: "SI",
  "run": { "converged", "iterations", "wallTimeMs", "aborted"?, "warnings": [ { "code", "object", "message", "severity" } ] },
  "streams": { stream id: { "temperature"?, "pressure"?, "molarFlow"?, "massFlow"?, "vapourFraction"?, "composition"?,
                            ...extras, "status", "messages": [ text ] } },
  "blocks":  { block id:  { "duty"?, "power"?, ...extras, "status", "messages": [ text ] } }
}
```

* `run.warnings[].severity` is `info`, `warning` or `error`; `object` names what the warning is about (a tag, a stream
  name, `environment`). FlowDraft shows them in the message list and derives the overall status: any `error` = error;
  otherwise not converged or any `warning` = warning; else converged.
* Stream results use the same names as the stream spec; every number is a UnitValue (`siValue` is SI; the engine may
  show `value` in the `unitSet`). Extra fields (`enthalpy_flow`, `phases`, ...) are kept; a UnitValue extra is stored as its
  SI number, text stays text.
* Stream `status`: `solved`, `approximate`, `failed`, `empty`. Block `status`: `solved`, `approximate`, `failed`, `skipped`;
  `duty` (W, heat added is positive) and `power` (W, shaft power in is positive).
* `messages` are short texts about that object. Ids that are not in the model are ignored with a warning.
  Missing fields mean "not calculated". A block with column results may carry a `stages` table; FlowDraft keeps it.

## Migrating v1 files

`flowdraft-model` / `flowdraft-results` version 1 files are still read (`--apply-results`, the model importer, the MCP
`apply_results` tool). A v1 model becomes a v2 model in memory: `kind` stays the same kind (written as its `unitOp` key
on export), `spec: true` becomes `user_specified` (or `empty` without a value), `spec: false` becomes
`calculated_overwritable`, `specs` becomes `spec`, ports get the default `role` / `multi` / `required`, and the
environment, unit set and solver options take their defaults. A v1 results file keeps its flat SI numbers, its
`status` and its messages (it has no `run`). Nothing writes v1.

## Monikers

`contract::moniker(flowsheet, object, section, property)` builds `risol://<flowsheet>/<object>/<section>/<property>`
(segments percent-encoded), the scheme of spec §10.1, for display and logs. Files and events carry `object` and
`property` as separate fields; the moniker is never parsed.

## Running the engine (live run protocol)

The engine is a child process. FlowDraft starts it, reads events from its standard output, and can send control
messages on its standard input. Process tab, group **RiSol**: **Run RiSol** starts a run, **Abort** stops it; the **Message Log** pane shows
the events live and the block being solved carries a spinner on its badge. The default command runs RiSol's launcher
(`engine\bin\risol.cmd run {model} --out {results}`); `docs/risol-frontend.md` says where to set the path.

**Command line** the engine must support (this is what `Solver settings` runs; `{model}` and `{results}` are filled in
with the paths of the two files, and `--events ndjson` and the scope are added unless the command already has them):

```
<engine> solve <model.json> <results.json> --events ndjson [--scope project|flowsheet|block --target ID]
```

| Exit code | Meaning |
|---|---|
| 0 | the run finished (converged or not: read the results) |
| 2 | bad input: the model was not accepted |
| 3 | the engine crashed |

**Events**, one JSON object per line on standard output, field `type`:

| Event | Fields |
|---|---|
| `solve.started` | `runId`, `scope`, `objectCount` |
| `solve.block.started` | `blockId`, `index` |
| `solve.block.finished` | `blockId`, `status` (`solved`, `approximate`, `failed`, `skipped`), `evaluations`, `wallTimeMs` |
| `solve.recycle.iteration` | `blockId`, `iteration`, `residual` |
| `solve.warning` | `code`, `object`, `message`, `severity` (`info`, `warning`, `error`) |
| `solve.results.patch` (optional) | `patches`: `[{object, property, value, siValue, state}]` |
| `solve.finished` | `runId`, `converged`, `totalTimeMs`, `warningCount`, `aborted`? |

Event types FlowDraft does not know (the engine has `solve.column.iteration`, for instance) are kept in the log and
never stop a run; so are lines that are not JSON. Anything on standard error goes to the log as a warning.

**Control messages**, one per line on the engine's standard input: `{"type":"abort"}`, `{"type":"pause"}`,
`{"type":"continue"}`.

**What FlowDraft does at the end.** When the process has exited with code 0 after `solve.finished`, FlowDraft reads the
results file and applies it **once** (one undo step). The results file is therefore read after the exit, not at
`solve.finished`. If the run was aborted (`solve.finished` has `aborted: true`, or the results say `run.aborted`) nothing
is applied and the log says so. An exit code other than 0, or an exit without `solve.finished`, is an error line in the
log and nothing is applied. The `timeoutSeconds` of the solver options ends a run that takes longer (the process is
stopped and the log says so); an engine that has not stopped 10 seconds after an abort request is ended.

**Fake engine.** `flowdraft --fake-engine solve MODEL RESULTS [--events ndjson] [--scope S --target ID] [--delay-ms N]` is a
stand-in that speaks the same protocol, prints a canned transcript with short delays, writes made-up results for any
model and honours `abort`. It is what the tests and the self-test use; no Python is needed. Set the solver command to
`"C:\path\flowdraft.exe" --fake-engine solve {model} {results}` to try the window.

## Worked example: Feed, Pump, Heater, Flash, Vapour / Liquid

A water-ethanol feed (1000 kg/h, 25 °C, 1.01325 bar(a), 70 / 30 mole %) is pumped to 5 bar(g), heated to
80 °C, and flashed at 1.5 bar(a) into a vapour and a liquid product. FlowDraft wrote this model
(`flowdraft --export-model`) from `process_example_document()`:

```json model
{
  "blocks": [
    {
      "id": "2",
      "params": {},
      "ports": [
        {
          "direction": "outlet",
          "id": "out",
          "kind": "material",
          "label": "Feed",
          "multi": false,
          "required": true,
          "role": ""
        }
      ],
      "tag": "Feed",
      "unitOp": "source"
    },
    {
      "id": "3",
      "params": {
        "efficiency": {
          "siValue": 0.75,
          "state": "user_specified",
          "unit": "-",
          "value": 0.75
        },
        "outlet_pressure": {
          "siValue": 601325.0,
          "state": "user_specified",
          "unit": "Pa",
          "value": 601325.0
        }
      },
      "ports": [
        {
          "direction": "inlet",
          "id": "suction",
          "kind": "material",
          "label": "Suction",
          "multi": false,
          "required": true,
          "role": ""
        },
        {
          "direction": "outlet",
          "id": "discharge",
          "kind": "material",
          "label": "Discharge",
          "multi": false,
          "required": true,
          "role": ""
        }
      ],
      "tag": "P-101",
      "unitOp": "pump"
    },
    {
      "id": "4",
      "params": {
        "duty": {
          "siValue": null,
          "state": "calculated_overwritable",
          "unit": "W",
          "value": null
        },
        "outlet_temperature": {
          "siValue": 353.15,
          "state": "user_specified",
          "unit": "K",
          "value": 353.15
        },
        "pressure_drop": {
          "siValue": 20000.0,
          "state": "user_specified",
          "unit": "Pa",
          "value": 20000.0
        }
      },
      "ports": [
        {
          "direction": "inlet",
          "id": "inlet",
          "kind": "material",
          "label": "Inlet",
          "multi": false,
          "required": true,
          "role": ""
        },
        {
          "direction": "outlet",
          "id": "outlet",
          "kind": "material",
          "label": "Outlet",
          "multi": false,
          "required": true,
          "role": ""
        },
        {
          "direction": "inlet",
          "id": "duty",
          "kind": "energy",
          "label": "Duty",
          "multi": false,
          "required": false,
          "role": ""
        }
      ],
      "tag": "E-101",
      "unitOp": "heater"
    },
    {
      "id": "5",
      "params": {
        "duty": {
          "siValue": 0.0,
          "state": "user_specified",
          "unit": "W",
          "value": 0.0
        },
        "pressure": {
          "siValue": 150000.0,
          "state": "user_specified",
          "unit": "Pa",
          "value": 150000.0
        }
      },
      "ports": [
        {
          "direction": "inlet",
          "id": "feed",
          "kind": "material",
          "label": "Feed",
          "multi": false,
          "required": true,
          "role": ""
        },
        {
          "direction": "outlet",
          "id": "vapour",
          "kind": "material",
          "label": "Vapour",
          "multi": false,
          "required": true,
          "role": ""
        },
        {
          "direction": "outlet",
          "id": "liquid",
          "kind": "material",
          "label": "Liquid",
          "multi": false,
          "required": true,
          "role": ""
        }
      ],
      "tag": "V-101",
      "unitOp": "flash_tank"
    },
    {
      "id": "6",
      "params": {},
      "ports": [
        {
          "direction": "inlet",
          "id": "in",
          "kind": "material",
          "label": "In",
          "multi": false,
          "required": true,
          "role": ""
        }
      ],
      "tag": "Vapour",
      "unitOp": "sink"
    },
    {
      "id": "7",
      "params": {},
      "ports": [
        {
          "direction": "inlet",
          "id": "in",
          "kind": "material",
          "label": "In",
          "multi": false,
          "required": true,
          "role": ""
        }
      ],
      "tag": "Liquid",
      "unitOp": "sink"
    }
  ],
  "components": [
    {
      "cas": "7732-18-5",
      "id": "water",
      "name": "Water"
    },
    {
      "cas": "64-17-5",
      "id": "ethanol",
      "name": "Ethanol"
    }
  ],
  "environment": {
    "id": "env-1",
    "name": "Environment 1",
    "options": {
      "checkFreezeOut": false,
      "emulsionEnabled": false,
      "freezeOutDelta_K": 5.0,
      "phaseTolerancePct": 0.1
    },
    "packageMode": "predefined",
    "propertyPackage": "Peng-Robinson"
  },
  "format": "risol-model",
  "solverOptions": {
    "maxIterations": 100,
    "recycleAcceleration": "wegstein",
    "timeoutSeconds": 600,
    "tolerance": 1e-6
  },
  "streams": [
    {
      "from": {
        "block": "2",
        "port": "out"
      },
      "id": "8",
      "name": "1",
      "role": "material",
      "spec": {
        "basis": "mole",
        "composition": {
          "ethanol": {
            "siValue": 0.3,
            "state": "user_specified",
            "unit": "-",
            "value": 0.3
          },
          "water": {
            "siValue": 0.7,
            "state": "user_specified",
            "unit": "-",
            "value": 0.7
          }
        },
        "massFlow": {
          "siValue": 0.2777777777777778,
          "state": "user_specified",
          "unit": "kg/s",
          "value": 0.2777777777777778
        },
        "pressure": {
          "siValue": 101325.0,
          "state": "user_specified",
          "unit": "Pa",
          "value": 101325.0
        },
        "temperature": {
          "siValue": 298.15,
          "state": "user_specified",
          "unit": "K",
          "value": 298.15
        }
      },
      "to": {
        "block": "3",
        "port": "suction"
      }
    },
    {
      "from": {
        "block": "3",
        "port": "discharge"
      },
      "id": "9",
      "name": "2",
      "role": "material",
      "spec": {},
      "to": {
        "block": "4",
        "port": "inlet"
      }
    },
    {
      "from": {
        "block": "4",
        "port": "outlet"
      },
      "id": "10",
      "name": "3",
      "role": "material",
      "spec": {},
      "to": {
        "block": "5",
        "port": "feed"
      }
    },
    {
      "from": {
        "block": "5",
        "port": "vapour"
      },
      "id": "11",
      "name": "4",
      "role": "material",
      "spec": {},
      "to": {
        "block": "6",
        "port": "in"
      }
    },
    {
      "from": {
        "block": "5",
        "port": "liquid"
      },
      "id": "12",
      "name": "5",
      "role": "material",
      "spec": {},
      "to": {
        "block": "7",
        "port": "in"
      }
    }
  ],
  "unitSet": "SI",
  "version": 2
}
```

and the engine answered with this results file (a trimmed copy of the engine's own fixture
`feed-pump-heater-flash.v2.results.json`; the full file is in `contract/`):

```json results
{
  "format": "risol-results",
  "version": 2,
  "unitSet": "SI",
  "run": {
    "converged": true,
    "iterations": 0,
    "wallTimeMs": 0,
    "aborted": false,
    "warnings": [
      {
        "code": "W-RANGE",
        "object": "environment",
        "message": "package suitability = polar components (water) is outside the correlation range (Peng-Robinson with ChemSep kij; results are approximate)",
        "severity": "warning"
      }
    ]
  },
  "streams": {
    "8": {
      "temperature": {
        "value": 298.15,
        "siValue": 298.15,
        "unit": "K",
        "state": "calculated_locked"
      },
      "pressure": {
        "value": 101325.0,
        "siValue": 101325.0,
        "unit": "Pa",
        "state": "calculated_locked"
      },
      "molarFlow": {
        "value": 10.509454111544791,
        "siValue": 10.509454111544791,
        "unit": "mol/s",
        "state": "calculated_locked"
      },
      "massFlow": {
        "value": 0.2777777777777778,
        "siValue": 0.2777777777777778,
        "unit": "kg/s",
        "state": "calculated_locked"
      },
      "vapourFraction": {
        "value": 0.0,
        "siValue": 0.0,
        "unit": "-",
        "state": "calculated_locked"
      },
      "composition": {
        "water": {
          "value": 0.7,
          "siValue": 0.7,
          "unit": "-",
          "state": "calculated_locked"
        },
        "ethanol": {
          "value": 0.3,
          "siValue": 0.3,
          "unit": "-",
          "state": "calculated_locked"
        }
      },
      "enthalpy_flow": {
        "value": -441409.02315767604,
        "siValue": -441409.02315767604,
        "unit": "W",
        "state": "calculated_locked"
      },
      "status": "approximate",
      "messages": []
    },
    "11": {
      "temperature": {
        "value": 353.22188132246686,
        "siValue": 353.22188132246686,
        "unit": "K",
        "state": "calculated_locked"
      },
      "pressure": {
        "value": 150000.0,
        "siValue": 150000.0,
        "unit": "Pa",
        "state": "calculated_locked"
      },
      "molarFlow": {
        "value": 0.0,
        "siValue": 0.0,
        "unit": "mol/s",
        "state": "calculated_locked"
      },
      "massFlow": {
        "value": 0.0,
        "siValue": 0.0,
        "unit": "kg/s",
        "state": "calculated_locked"
      },
      "vapourFraction": {
        "value": 0.0,
        "siValue": 0.0,
        "unit": "-",
        "state": "calculated_locked"
      },
      "status": "approximate",
      "messages": [
        "zero flow"
      ]
    },
    "12": {
      "temperature": {
        "value": 353.22188132246686,
        "siValue": 353.22188132246686,
        "unit": "K",
        "state": "calculated_locked"
      },
      "pressure": {
        "value": 150000.0,
        "siValue": 150000.0,
        "unit": "Pa",
        "state": "calculated_locked"
      },
      "molarFlow": {
        "value": 10.509454111544791,
        "siValue": 10.509454111544791,
        "unit": "mol/s",
        "state": "calculated_locked"
      },
      "massFlow": {
        "value": 0.2777777777777778,
        "siValue": 0.2777777777777778,
        "unit": "kg/s",
        "state": "calculated_locked"
      },
      "vapourFraction": {
        "value": 0.0,
        "siValue": 0.0,
        "unit": "-",
        "state": "calculated_locked"
      },
      "composition": {
        "water": {
          "value": 0.7,
          "siValue": 0.7,
          "unit": "-",
          "state": "calculated_locked"
        },
        "ethanol": {
          "value": 0.3,
          "siValue": 0.3,
          "unit": "-",
          "state": "calculated_locked"
        }
      },
      "enthalpy_flow": {
        "value": -382598.49462592433,
        "siValue": -382598.49462592433,
        "unit": "W",
        "state": "calculated_locked"
      },
      "status": "approximate",
      "messages": []
    }
  },
  "blocks": {
    "3": {
      "power": {
        "value": 206.75968726481247,
        "siValue": 206.75968726481247,
        "unit": "W",
        "state": "calculated_locked"
      },
      "hydraulic_power": {
        "value": 155.06976544860936,
        "siValue": 155.06976544860936,
        "unit": "W",
        "state": "calculated_locked"
      },
      "efficiency": {
        "value": 0.75,
        "siValue": 0.75,
        "unit": "-",
        "state": "calculated_locked"
      },
      "outlet_temperature": {
        "value": 298.2427005375716,
        "siValue": 298.2427005375716,
        "unit": "K",
        "state": "calculated_locked"
      },
      "status": "approximate",
      "messages": []
    },
    "4": {
      "duty": {
        "value": 58603.76884448709,
        "siValue": 58603.76884448709,
        "unit": "W",
        "state": "calculated_locked"
      },
      "outlet_temperature": {
        "value": 353.15,
        "siValue": 353.15,
        "unit": "K",
        "state": "calculated_locked"
      },
      "status": "approximate",
      "messages": []
    },
    "5": {
      "duty": {
        "value": -5.820766091346741e-11,
        "siValue": -5.820766091346741e-11,
        "unit": "W",
        "state": "calculated_locked"
      },
      "temperature": {
        "value": 353.22188132246686,
        "siValue": 353.22188132246686,
        "unit": "K",
        "state": "calculated_locked"
      },
      "pressure": {
        "value": 150000.0,
        "siValue": 150000.0,
        "unit": "Pa",
        "state": "calculated_locked"
      },
      "vapour_fraction": {
        "value": 0.0,
        "siValue": 0.0,
        "unit": "-",
        "state": "calculated_locked"
      },
      "status": "approximate",
      "messages": [
        "single phase liquid: the vapour outlet has zero flow"
      ]
    }
  }
}
```

## Schemas and fixtures

* `docs/schema/risol-model.v2.schema.json`, `risol-results.v2.schema.json`, `flowdraft-model.v1.schema.json`,
  `flowdraft-results.v1.schema.json`: draft-07 schemas, **copied from the engine** (`engine/contract/schema/`). Re-copy
  them, do not edit them.
* `contract/`: the engine's fixtures (`feed-pump-heater-flash.flowdraft.json` is the drawing,
  `*.v2.model.json` the model FlowDraft must export for it, `*.v2.results.json` the answer). `tests/contract.rs` exports the
  model from the drawing, compares it with the fixture, applies the results, and validates every file against the schemas.

## Checking a flowsheet

`flowdraft --check IN.json [--page N]` (and `check_flowsheet()` in the library) lists what is wrong or
unfinished. Each issue names the block or stream it is about. Plain lines and shapes without a unit
operation are ignored.

| Problem | Severity |
|---|---|
| A material inlet or outlet of a block has no stream glued to it (energy and signal ports are optional) | error |
| A stream does not start at a block, or does not end at one (free end, or glued to a shape without a unit operation) | error |
| A stream starts at an inlet or ends at an outlet | error |
| A stream's role does not fit the port's kind (an energy stream on a material port ...) | error |
| Two streams share a name, or a stream has no name (names are unique across all pages) | error |
| A required parameter is missing: a block's kind lists what must be given as a number and not marked calculated (pump: `outlet_pressure` or `pressure_rise` or `pressure_ratio`; heater and cooler: `outlet_temperature` or `duty`; flash: `pressure` and one of `temperature`, `duty`, `vapour_fraction`; valve; splitter; column; reactor; heat exchanger; adjust) | error |
| A stream leaving a source block lacks temperature, pressure, a flow or a composition | error |
| A composition that does not add up to 1, names a component that is not in the component list, or has a fraction outside 0..1; a vapour fraction outside 0..1; a negative flow | error |
| Two ports of one block with the same id | error |
| A stream glued to the whole shape instead of one of its ports | warning |
| Two blocks with the same tag | warning |

The command prints one line per issue and a summary, and exits with 0 (no issues), 1 (issues found) or
2 (the file could not be read).

While drawing, FlowDraft refuses glue that breaks the direction and kind rules for a stream (a message
appears in the status bar); the checker also catches the same mistakes in files edited elsewhere.

## Results in the diagram

`flowdraft --apply-results IN.json RESULTS.json OUT.json` stores a results file in a copy of the diagram,
under a separate top-level `results` key of the document. The inputs are never changed, and the
exported model is identical with or without results. Ids in the results file that are not a stream or
block of the diagram are dropped (and reported). A second apply replaces the first, and Clear results
removes the key again. Results are part of the undo history in the app.

`flowdraft --export-model IN.json OUT.model.json [--page N]` writes the model file: every drawing page
by default, or only page N.

## The example in the application

FlowDraft's built-in example diagram has a "PFD" page with this same flowsheet drawn from typed stencils
(`example::pfd_page`); it passes the check and exports exactly the structure described above.

## Versions

`format_version` of a FlowDraft *document* is now 2: it adds the optional process data (`port_info`,
`unit_op`, `stream`, `components`). Version 1 files open unchanged and are saved as version 2; drawings
without process data produce the same JSON as before apart from the version number.

The two exchange files have their own `version`, currently **2** (`risol-model` / `risol-results`). A reader must
refuse a higher version and ignore fields it does not know. FlowDraft writes v2 only and still reads the v1 files
(`flowdraft-model` / `flowdraft-results` version 1); see "Migrating v1 files". The document gained three optional
top-level keys, `environment`, `unit_set` and `solver_options`; they are written only when they differ from the defaults,
so `format_version` stays 2.

## Stencil sidecars

A stencil's JSON file can give its connection points a process meaning and a default unit operation:

```json
{
  "id": "pid/example-heater",
  "connection_points": [[0, 0.5], [1, 0.5], [0.5, 1]],
  "ports": [
    { "id": "inlet",  "direction": "inlet",  "kind": "material", "label": "Inlet" },
    { "id": "outlet", "direction": "outlet", "kind": "material", "label": "Outlet" },
    { "id": "duty",   "direction": "inlet",  "kind": "energy",   "label": "Duty" }
  ],
  "unit_op": { "kind": "heater", "params": [ { "name": "outlet_temperature", "unit": "°C" }, { "name": "duty", "unit": "kW", "calculated": true } ] }
}
```

`ports` must have exactly one entry per connection point (same order); ids must be unique within the
symbol. Both keys are optional: a symbol without them is an ordinary, untyped drawing symbol.

## Process Blocks (round R10)

The simulator's own block symbols are the 51 `blk/<catalogue key>` stencils in the library category **Process Blocks** (listed first; the four
early `process/*` symbols are in "Process Blocks (legacy)" and still open). They are generated from SimData `catalog/block_icons.yaml`
(`scripts/gen_block_icons.py --install`, spec 10.12); nothing in `stencils/Process Blocks/` is edited by hand.

* **State.** A block symbol shows its state: *Solved* (green), *Ready* (blue), *Needs data* (red: the flowsheet check found an error on the block),
  *Approximate* (orange), *Failed* (purple) or *No flow* (grey), by outline, body fill and a badge at the top right corner with a glyph that differs in
  shape per state. Colours are the spec 10.5 palette (`blocklook::BlockState`). Process > **State colours** turns it off (plain white body, the shape's own line).
* **Block style.** View > Block style: **Shaded** (default, a subtle top-to-bottom shading of the state colour) or **Flat**. Both settings are saved with the diagram
  (`state_colours`, `block_style` keys of the FlowDraft file; written only when not the default).
* **Ports.** Port markers appear on hover and on selection only: a filled square for material, an open square with a Q for energy, an open circle for signal.
  Optional ports without a stream and the extra slots of a multi port stay hidden until used (the first free slot of each group is shown).
* **Glue to the block.** A stream dropped on the body of a block glues to the first free port whose direction fits the stream end and whose kind fits the stream.
* **Column slots.** A stream on a column's `feed.n` / `side_draw.n` slot adds the Shape Data parameter `feed_stage.n` / `draw_stage.n`; the slot then shows F12 / D5.
