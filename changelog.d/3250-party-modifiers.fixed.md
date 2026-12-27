- **A patient who has died is no longer stored or given out as living.** This concerns a
  site that set `[cdr] demographic = true`, which is off by default. There, from v0.0.30 to
  v0.0.44, the facade answered `201` and dropped `deceased[x]` of a `Patient` without a
  word, and a read of a patient whose death FerroEHR holds did not say it. The death is now
  stored and given in both directions: `deceasedDateTime` with the precision it was sent
  with, `deceasedBoolean` where no exact date is known. Look in your sending systems for
  patients who died since v0.0.30, and send them again. A record that holds a date of death
  and says that the person lives is not given: a read says so, a search and a history give
  the others and name this one, and what the record holds about the patient, such as
  allergies, is still found (#3250).
- **A write that would change what a person's record says is refused by name.** The same
  site also lost, without a word, the `link` of a `Patient` to a merged record; the `active`
  `false` of a `Patient`, an `Organization` or a `RelatedPerson`; and a `use` of `old` on an
  address, or of `old` or `temp` on a number. The record has no place for them, so such a
  write now answers `422` with the element's name and what to do, nothing is stored, and
  `$validate` says the same. For a `link` that differs by its type. `replaced-by`: tell the
  patient index of the merge, and do not send this patient again without the link, since that
  registers them as a patient in use. `replaces`: tell the patient index of the merge, and
  send the living patient without the link. `active` `true` and an ordinary `use` pass as
  before. A `Practitioner` or `PractitionerRole` with `active` `false` is still stored
  without it, and a warning says so: R4 does not count it among the elements that change
  what those resources say (#3250).
