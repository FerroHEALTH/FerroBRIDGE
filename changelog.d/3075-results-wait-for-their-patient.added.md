- **A result, letter or vaccination that comes before its patient is
  registered is no longer lost.** With `[identity_source] pdqm = true` the
  bridge keeps the message, sealed, and stores it once the patient index knows
  the number and the patient has the birth date, the name and the sex of the
  message. Accent marks, hyphens, apostrophes, a further given name and a sex that is not
  stated do not count as a difference. Anything else is for a person in the
  failures queue (`patient-differs`): retry stores the message, one at a time,
  and dismiss deletes it. Until it is stored the sender is answered `AE` with a
  text that says the message is kept and not in the record, also when it sends
  the message again. A correction of a kept message is kept and stored
  by itself, and the first one goes to a person. When a later message withdraws
  a kept one, neither is stored and a person decides. A message is kept for seven days, and
  at most 1000 are kept, of which one sender takes a quarter at most:
  `[hl7v2.waiting] retention` and `messages` change that. Without `pdqm` nothing
  is kept and the answers are as before.
- **Rotate a key of `[state.seal]` in two steps.** List the new key behind the
  current one on every replica first, and move it to the front after that. A start
  without a key that a kept message needs is refused, with the id of the key.
