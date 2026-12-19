- `GET /operator/templates` lists every operational template of the
  running set and every one a FHIRconnect context names: where it came
  from (the CDR or the template directory, with its file), the archetypes
  it holds, the contexts and OMOCL files that map it, and its state
  (`compiled`, `warnings`, `errors`, or `unavailable` when the load could
  not read it). Fetching the templates from the CDR again is a reload,
  which reads every template a context names afresh.
