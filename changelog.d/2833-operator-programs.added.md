- `GET /operator/programs/{path}` answers what one mapping file compiled to
  in the running load, step by step (select, read, look up, set, check,
  write) with its source and target paths and its reads, writes and
  look-ups, and `GET /operator/programs/{path}/graph` answers the program as
  nodes and edges from its templates through its mappings to its FHIR
  resource types or CDM tables, each node with its count, its open failures
  and its load diagnostics. `GET /operator/mappings` names each file's
  state in the running load, its templates, its targets, the contexts that
  run it, today's records for a FHIRconnect file and the newest ETL run's
  rows for an OMOCL file. No answer carries a value of a record.
