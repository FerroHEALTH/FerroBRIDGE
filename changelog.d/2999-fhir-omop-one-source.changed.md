- `etl fhir` needs the new key `[etl] source`, the name of the system whose
  resources it loads, and refuses to start without it. The database remembers
  the name, and a load from another source is refused before it writes a row,
  since two systems can both hold a `Patient/1`. The bridge schema's
  `resource_origin` table has a new `source` column: make a CDM that `etl fhir`
  filled before, and its bridge schema, again (#2999).
