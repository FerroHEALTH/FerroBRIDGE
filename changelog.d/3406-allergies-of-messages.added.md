- An allergy in an HL7 v2 message (`AL1`, `IAM`) is stored in the record, with no mapping of
  your own. It goes out over FHIR as an `AllergyIntolerance` and stands in the patient
  summary. A list that repeats every allergy stores each one once, a changed one becomes a new
  version, and IAM-6 `D` deletes that one alone. An allergy a list leaves out stays in the
  record, and one a clinician changed is never overwritten: the sender is told, and the
  failures queue lists it. "No known allergies" is not stored as an allergy (#3406).
  The template `ferrobridge_patient_summary.v1.1.0` has to be in the CDR.
  `[mappings] store_templates = true` puts it there. Without it, a message with an allergy is
  answered `AR`. The new set `hl7v2-allergy` runs when `[mappings]` names nothing. `annex-x`
  holds the same mapping, so name one of the two.
