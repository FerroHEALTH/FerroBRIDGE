- `etl fhir` brings several FHIR sources together in one OMOP database. The name in
  `[etl] source` is part of the key of every row, so the `Patient/1` of two hospitals
  stays two people, each with their own visits and providers. Run the job once for
  each source. A second source was refused. A database filled by 0.0.43 or earlier has
  keys without the source and is refused: make the CDM and its bridge schema again and
  load it again (#3004).
