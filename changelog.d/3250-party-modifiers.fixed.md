- **A patient who has died is no longer stored as living.** This concerns a site that
  set `[cdr] demographic = true`, which is off by default. There, from v0.0.30 to
  v0.0.44, the facade answered `201` and dropped, without a word, what the record had no
  place for: of a `Patient`, `deceased[x]` and `link` to the record a patient was merged
  into; of a `Patient`, an `Organization` or a `RelatedPerson`, `active` `false`; and a
  `use` of `old` or `temp` on an address or a number. Such a write now answers `422` with
  the element's name and nothing is stored, and `$validate` says the same. `active`
  `true`, `deceasedBoolean` `false` and an ordinary `use` pass as before. A
  `Practitioner` or `PractitionerRole` with `active` `false` is still stored without it,
  and a warning says so: R4 does not count it among the elements that change what those
  resources say. Look in your sending systems for patients who died or were merged since
  v0.0.30, and send a death through your visits or your patient index until the patient
  record holds it (#3250).
