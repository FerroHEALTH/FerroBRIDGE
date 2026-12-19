- `GET /operator/omop`, `/operator/omop/tables` and
  `/operator/omop/vocabulary` answer the OMOP CDM the ETL writes: the rows
  of each table and its rows at concept 0, the newest run's rows, the
  vocabularies loaded with their versions and concepts, and the release.
  The counts come from `omop_cdm::catalogue` and never carry a row.
