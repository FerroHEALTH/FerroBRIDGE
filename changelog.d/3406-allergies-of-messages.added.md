- An allergy in an HL7 v2 message (`AL1`, `IAM`) is stored in the record, with no mapping of
  your own, and goes out over FHIR as an `AllergyIntolerance`. The patient summary lists one
  of an `AL1`. It quotes one of an `IAM` in words, with the clinical status, the severity and
  the reaction as sent, since no published map gives that status a code. A list that repeats
  every allergy stores each one once, a changed one becomes a new version, and IAM-6 `D`
  deletes that one alone. An allergy a list leaves out stays in the record, a list never
  writes over what an `IAM` stated, and one a clinician changed is never overwritten: the
  sender is told, and the failures queue lists it with the sender to ask (#3406).
  "No known allergies" can be sent as an allergy too. So one with neither a severity nor a
  reaction is stored only when the terminology server knows its code. Any other goes to a
  person: without RxNorm or SNOMED CT on that server, a bare code of these is not stored.
  The template `ferrobridge_patient_summary.v1.1.0` has to be in the CDR.
  `[mappings] store_templates = true` puts it there. Without it the rest of a message is
  stored as before, and the sender and the failures queue are told that the allergy is not:
  the sender has to state it again in a new message once the template is there, which closes
  the entry. The new set `hl7v2-allergy` runs when `[mappings]` names nothing. `annex-x` holds
  the same mapping, so name one of the two.
