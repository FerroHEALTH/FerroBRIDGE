- **A result, letter or vaccination that comes before its patient is
  registered is no longer lost.** The bridge keeps the message, sealed, and
  stores it by itself once the patient index knows the number and holds the same
  name, birth date and sex as the message. When one of these differs or is
  missing, a person decides in the failures queue: retry stores the message,
  dismiss deletes it. Until then the sender is answered `AE` with a text that says
  the message is kept and not in the record. A later message that withdraws or
  corrects a kept one takes it out, so a withdrawn result is never stored
  afterwards. Results of patients the index knows never wait. A message is kept
  for seven days; at most 1000 are kept, in 256 MiB, and one sender takes a
  quarter at most. `[hl7v2.waiting] retention`, `messages` and `size` change that,
  and a `retention` of `0s` keeps nothing more. The comparison needs
  `[identity_source] pdqm = true`; without it every kept message goes to a person.
- **Rotate a key of `[state.seal]` in two steps.** List the new key behind the
  current one on every replica first, and move it to the front after that. A start
  without a key that a kept message needs is refused, with the id of the key.
