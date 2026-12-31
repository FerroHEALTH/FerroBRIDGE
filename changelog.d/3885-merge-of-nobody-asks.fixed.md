- A merge that waited is no longer applied by itself when somebody who differs in the given name or the
  birth date was sent to the patient index under the number it goes into meanwhile, or a message that
  leaves out one of the two. An operator is asked, under the reason `merge-number-changed-since`. A
  merge that names its patient in full goes on when the patient index has the same name and birth
  date. Such a registration that comes from another source while the merge is being applied waits for
  it. With `offers_patient_search = false` the bridge sees no difference, so only a registration
  without a name or a birth date has an operator asked.
- The retry of a message in front of such a merge no longer counts as an answer about the merge.
