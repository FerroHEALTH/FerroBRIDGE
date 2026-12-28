- **What the bridge holds of an erased patient goes with the record (GDPR Art. 17).** When the CDR
  reports over its change feed that it erased a composition or an EHR, the bridge removed only the
  patient numbers. It now also removes the ids and identifiers of the resources, whose EHR it was,
  what HL7 v2 messages told of the visits, deaths, results, letters, vaccinations and allergies, the
  claims of messages, the entries in the failures queue and the patient events the index has taken. A
  patient the index deletes loses their numbers, death and events the same way. The migration
  builds indexes over the identity map, so the first start after the upgrade takes longer on a
  large store. The book has the order of an erasure, and what stays.
