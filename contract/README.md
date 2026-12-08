# Contract fixtures (FlowDraft <-> RiSol, version 2)

These files are **copied from `engine/contract/`** (the RiSol engine's stage E1 fixtures). They are the engine's
source of truth: **re-copy them, do not edit them.** The schemas they validate against are in `docs/schema/`
(copied from `engine/contract/schema/`).

| File | What it is |
|---|---|
| `feed-pump-heater-flash.flowdraft.json` | the worked example drawn in FlowDraft (Feed, pump, heater, flash drum, two products; water + ethanol) |
| `feed-pump-heater-flash.v2.model.json` | the `risol-model` v2 file FlowDraft must export for that drawing |
| `feed-pump-heater-flash.v2.results.json` | the `risol-results` v2 answer from the engine |
| `feed-pump-heater-flash.model.json`, `.results.json` | the same in the old v1 dialect (`flowdraft-model` / `flowdraft-results`), for the migration tests |
| `feed-pump-heater-flash-hc.*` | the same flowsheet with propane / butane / pentane, where the flash really splits |

`tests/contract.rs` checks that the drawing exports the v2 model exactly, that the v1 model migrates to the same
thing, that the results apply (every stream and block gets its values), that all files validate against the
schemas, and (when the `engine/` folder is next to `app/`) that these copies are identical to the engine's files.
The depropanizer fixture and the scenario schema of engine stage E2 are not copied: FlowDraft does not use them yet.
