- **A patient who has died is no longer stored as living.** This concerns a site that
  set `[cdr] demographic = true`, which is off by default. There, from v0.0.30 to
  v0.0.43, the facade answered `201` and dropped, without a word, what the record had no
  place for:
  - of a `Patient`: `deceased[x]`, and `link` to the record a patient was merged into
  - of a `Patient`, an `Organization` or a `RelatedPerson`: `active` `false`
  - of each of them and of a `Practitioner`: a `use` of `old`, `temp` or `maiden` on a
    name, an address or a number

  Such a write, and `$validate`, now answer `422` (`$validate` an error) with the
  element's name, and nothing is stored. `active` `true`, `deceasedBoolean` `false` and
  an ordinary `use` pass as before. A `Practitioner` or `PractitionerRole` with `active`
  `false` is still stored without it: R4 does not count it among the elements that
  change what those resources say. Look in your sending systems for patients who died or
  were merged since v0.0.30, and send a death through your visits or your patient index
  until the patient record holds it (#3250)
