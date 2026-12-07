- FHIRPath evaluation is bounded (GHSA-w8vm-4wgx-6977, CWE-400, CWE-674).
  Through `ferrobridge-fhirpath` 0.11.0 an expression ran without limit: an
  endless `repeat()`, a `select()` chain building hundreds of millions of
  items, or brackets nested thousands deep could stall a worker or overflow
  the stack and abort the bridge. Structure-map rules over inbound data,
  facade search includes and package invariants all reach the evaluator.
  `ferrobridge-fhirpath` 0.12.0 evaluates within `eval::limits::Limits`
  (10 million operations, a million items, 10 MB strings, 1000 `repeat()`
  rounds, 1024 nested evaluations) and ends past one with
  `EvalError::Limit`. The parser refuses brackets nested deeper than 100 and
  more than 1000 operators (`ParseError::Nesting`, `ParseError::Operators`).
  The new `[fhirpath]` section sets the bounds for the bridge, and
  `Environment::with_limits` and `Validator::with_limits` set them for a
  library caller. A consumer that matches `EvalError` or `ParseError`
  exhaustively adds the new variants; `ferrobridge-validator` moves to 0.36
  and `eehrxf` to 0.66 with it.
