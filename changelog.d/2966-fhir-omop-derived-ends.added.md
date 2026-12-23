- `etl fhir` writes the visit of a patient still admitted and the exposure of a
  medication still taken up to the day of the extract, and other visits and
  statements with no end by the rules of the CDM, THEMIS and FHIR R4. The run
  report counts each derived end. `--extracted` names the day of an older
  export (#2966, #2971).
