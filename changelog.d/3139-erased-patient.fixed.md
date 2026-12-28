- **What the bridge holds of an erased patient goes with the record (GDPR Art. 17).** When the CDR
  reports over its change feed that it erased a composition or an EHR, the bridge removed only the
  patient numbers. It now also removes the ids and identifiers of the resources, whose EHR it was,
  what HL7 v2 messages told of the visits, results, letters, vaccinations and allergies, the
  claims of messages and the entries in the failures queue. What is known of a death and the patient
  events go when the patient index deletes the patient. The migration builds indexes over the identity
  map, so the first start after the upgrade takes longer on a large store. The book has the order of an
  erasure, and what stays.
- **`ferrobridge forget` removes what the bridge holds of one erased EHR, composition or patient.** It
  is for a deployment that does not follow the change feed, for a restored backup, and for what was
  erased before this release. It asks the CDR or the patient index first and stops while they still
  hold the record. It also stops when the CDR holds no other EHR of the bridge, since it may then
  be the wrong CDR. It says what it removes, removes it with `--confirm`, and records who asked and why.
