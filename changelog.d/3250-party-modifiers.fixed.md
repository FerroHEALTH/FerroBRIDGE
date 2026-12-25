- **A patient who has died is no longer stored as living.** This concerns a site that
  set `[cdr] demographic = true`, which is off by default. There, from v0.0.30 to
  v0.0.43, the facade answered `201` to a `Patient`, `Practitioner`, `Organization` or
  `RelatedPerson` and dropped, without a word, what the record had no place for:
  `Patient.deceased[x]`, `active` `false`, `link` to the record a patient was merged
  into, and a `use` of `old`, `temp` or `maiden`. Such a write, and `$validate`, now
  answer `422` (`$validate` an error) with the element's name, and nothing is stored.
  `active` `true`, `deceasedBoolean` `false` and an ordinary `use` pass as before. Look
  in your sending systems for patients who died or were merged since v0.0.30, and send
  a death through your visits or your patient index until the patient record holds it
