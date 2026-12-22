- The OMOP CDM writer resolves `person_id`, `visit_occurrence_id`,
  `visit_detail_id` and `provider_id` to a row another mapping writes, such
  as the `VISIT_OCCURRENCE` row of a FHIR `Encounter`, by that row's natural
  key, and refuses the commit with a typed error when no commit wrote it.
