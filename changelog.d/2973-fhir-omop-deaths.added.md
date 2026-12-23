- `etl fhir` writes a `DEATH` row for a patient with a date of death; a month or a
  year alone is written on its last day, as THEMIS asks. The run report counts the
  deaths with no date, the patient records no longer in use and the conditions that
  are over with no end date. An allergy keeps its clinical status in
  `qualifier_source_value` (#2973).
