- **A merge that comes right behind the registrations of its two patients is applied.** An `A40` or `A47` that arrived before the
  bridge had fed the registrations was refused by the identity source for good, although the sender had read `AA`, as when an
  interface engine sends what it kept during an outage. A merge now waits for what came before it about its two numbers and for
  no other patient. After `[inbound]` `max_attempts` tries it is parked as `merge-awaits-registration` (#3813).
- **A later message about the old number no longer takes the place of a merge that waits.** The merge was then never done, and
  nobody was told. Every waiting merge is now applied, in the order of the messages (#3813).
- **A correction frees what waits behind a refused registration.** It is applied in the place of the refused message, and the merges
  behind it follow (#3813).
- **A discard drops one message and no merge.** The entry says how many messages wait behind it and how many are merges, and a merge
  stays listed on its own after the discard. A message that is refused after a discard about the same patient is listed again: it was
  parked and nobody was told (#3813).
