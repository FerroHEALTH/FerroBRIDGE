- A message sent again for a missing allergy no longer closes the `allergy-refused` or
  `allergy-without-template` entry because somebody else, who has its patient number now, has the
  same allergy. The entry closes when the allergy is in the record the first delivery went into.
  Until then the answer is `AE`, and the failures queue lists the message as
  `number-names-another-record`.
