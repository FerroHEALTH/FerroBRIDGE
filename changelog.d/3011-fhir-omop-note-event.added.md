- A `NOTE` that `etl fhir` writes for a long text result names the observation or
  measurement it belongs to in `note_event_id` and `note_event_field_concept_id`,
  when the loaded vocabulary holds the vocabulary `CDM`. The run report counts the
  notes that could not name their row (#3011).
