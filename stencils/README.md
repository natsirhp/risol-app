# FlowDraft stencils

Each symbol is an SVG file in a category folder, with an optional JSON sidecar
of the same name:

```
stencils/
  Valves/
    gate-valve.svg
    gate-valve.json
```

Sidecar (all fields optional):

```json
{
  "id": "pid/gate-valve",
  "name": "Gate valve",
  "category": "Valves",
  "default_size": [40, 20],
  "connection_points": [[0, 0.5], [1, 0.5]],
  "text": "below"
}
```

* `connection_points`: where pipes attach, as fractions of the symbol's box
  from its top-left corner (`[0, 0.5]` = middle of the left edge).
* `text`: `center` (inside), `below` (equipment tag under the symbol) or
  `instrument` (bubble: tag letters on top, loop number below).
* `ports` (optional, for flowsheets): what each connection point is, in
  the same order and number as `connection_points`:

  ```json
  "ports": [
    { "id": "inlet",  "direction": "inlet",  "kind": "material", "label": "Inlet" },
    { "id": "outlet", "direction": "outlet", "kind": "material", "label": "Outlet" }
  ]
  ```

  `direction` is `inlet`, `outlet` or `bidirectional`; `kind` is `material`,
  `energy`, `signal` or `any`; `id` is unique within the symbol (default
  `p0`, `p1`, ...); `label` is optional text ("Feed", "Vapour", "Duty").
  Leave `ports` out and every point is untyped (bidirectional, any), exactly
  as before.
* `unit_op` (optional): the unit operation a new shape of this symbol
  starts with, e.g.
  `{ "kind": "pump", "params": [ { "name": "outlet_pressure", "unit": "bar(g)" } ] }`.
  Kinds: source, sink, mixer, splitter, flash, heater, cooler,
  heat_exchanger, pump, compressor, expander, valve, column, reactor,
  recycle, adjust, generic. See `docs/flowsheet-model.md`.
* Without a sidecar the id is `<folder>/<file name>`, the size comes from the
  SVG, and the four edge midpoints are the connection points.

Drawing rules, so the app can recolour symbols with the shape's line colour
and width:

* Draw with `stroke="currentColor"` (black also works; it is converted).
* Don't set `stroke-width`; the shape's line width is used.
* Use `fill="none"` for outlines and `fill="currentColor"` for solid marks.
* Set a `viewBox`; the symbol is stretched to fill the shape's box.

Files that can't be read or drawn are skipped with a warning. After editing
files, use **Stencils → Reload stencil folder** in the app.
