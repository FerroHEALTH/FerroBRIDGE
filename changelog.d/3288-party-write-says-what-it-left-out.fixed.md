- **A write of a person or an organisation says what it did not store.** A `Patient`,
  `Practitioner`, `PractitionerRole`, `Organization` or `RelatedPerson` could hold an
  element the record has no place for, such as the `gender` of a `Practitioner`, and the
  answer said nothing of it. With `Prefer: return=OperationOutcome` the answer now names
  each such element in a warning, as a write into a health record does, and `$validate`
  names the same ones (#3288).
