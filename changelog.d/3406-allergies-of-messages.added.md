- An allergy in an HL7 v2 message (`AL1`, `IAM`) is stored in the record, with no mapping of
  your own. It goes out over FHIR as an `AllergyIntolerance`. The patient
  summary lists one of an `AL1`, and quotes one of an `IAM` in words with the clinical status,
  the severity and the reaction as sent, since no published map gives its status a code. A list that repeats every allergy stores each one once, a changed one becomes a new
  version, and IAM-6 `D` deletes that one alone. An allergy a list leaves out stays in the
  record, and one a clinician changed is never overwritten: the sender is told, and the
  failures queue lists it. A list (`AL1`) never writes over what an `IAM` stated. "No known
  allergies" is not stored as an allergy, whatever coding system it names (#3406).
  The template `ferrobridge_patient_summary.v1.1.0` has to be in the CDR.
  `[mappings] store_templates = true` puts it there. Without it, everything else
  of a message is stored as before, and the sender and the failures queue are told that the
  allergy is not: it has to be sent again in a new message once the template is there. The new set `hl7v2-allergy` runs when `[mappings]` names nothing. `annex-x`
  holds the same mapping, so name one of the two.
