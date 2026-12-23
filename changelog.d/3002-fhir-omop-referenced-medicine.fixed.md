- `etl fhir` reads the code of a medicine a `MedicationStatement` names by
  reference, from its `contained` or from a `Medication` of the same input. It
  wrote drug concept 0 with the reference as the source value. A statement whose
  medicine is not in the input is refused and counted. The command takes several
  files and reads them as one input, so a Bulk Data export with a file per type
  loads whole (#3002).
