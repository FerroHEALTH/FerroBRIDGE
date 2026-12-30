- **A merge that comes right behind the registrations of its two patients is applied.** An `A40` or `A47` that arrived before the
  bridge had fed the registrations was refused by the identity source for good, although the sender had read `AA`, as when an
  interface engine sends what it kept during an outage. A merge now waits for what came before it about its two numbers and for
  no other patient. After `[inbound]` `max_attempts` tries it is parked as `merge-awaits-registration` (#3813).
- **A later message about the old number no longer takes the place of a merge that waits.** The merge was then never done, and
  nobody was told. Every waiting merge is now applied, in the order of the messages (#3813).
- **A correction frees what waits behind a refused registration.** It is applied in the place of the refused message, and the merges
  behind it follow. A message that leaves out the given name or the birth date the refused one stated corrects nothing and waits, and a
  correction may keep the time it had at first (#3813).
- **Nobody is merged into a number that is in question.** A merge waits while an operator is asked whose one of its two numbers is,
  and the correction starts it. It is parked when the patient index has another person under the number it goes into than the merge
  names (`merge-into-another-person`). The entry of a merge shows both numbers and what a retry does, and a retry of several entries leaves
  an HL7 v2 merge where it is (#3813).
- **An update that is older than what the bridge has of the patient is no longer left out without a word.** The sender reads a
  warning at EVN-2, or MSH-7 (#3813).
- **A replica whose lease ran out during a slow call feeds nothing more** of that patient once another replica took it over (#3813).
- **A discard drops one message and no merge.** The entry says how many messages wait behind it and how many are merges, and a merge
  stays listed on its own after the discard. When the discarded message asked whose a number is, a waiting message that leaves out the given
  name or the birth date is asked about, and a waiting merge into that number that names nobody is listed. A message that is refused after a discard about the same patient is listed again: it was
  parked and nobody was told (#3813).
- **The bridge refuses to start when `timeout` of `[identity_source]` `endpoint` is as long as `lease` of `[inbound]` or longer.** The shipped
  values are 10 seconds and 1 minute. A replica that lost a patient to another one could otherwise still send what is old by then (#3813).
