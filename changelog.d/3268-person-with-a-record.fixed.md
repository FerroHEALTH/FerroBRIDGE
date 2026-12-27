- A `DELETE` of a `Patient` or a `Practitioner` over FHIR answers `409` when a health
  record is kept about that person. The person was deleted and the record stayed, with
  nobody's name. When the patient index does not say who the patient is, the deletion is
  refused too, since a record may exist. It concerns a site that set
  `[cdr] demographic = true` (#3268).
