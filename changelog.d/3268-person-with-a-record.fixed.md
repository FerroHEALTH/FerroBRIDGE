- A `DELETE` of a `Patient` or a `Practitioner` over FHIR answers `409` when a health
  record is kept about that person. The person was deleted and the record stayed, with
  nobody's name. It concerns a site that set `[cdr] demographic = true` (#3268).
