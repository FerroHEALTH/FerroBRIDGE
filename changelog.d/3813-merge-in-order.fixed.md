- **A merge that comes right behind the registrations of its two patients is applied.** An `A40` or `A47` that arrived before the
  bridge had fed the registrations was refused by the identity source for good, although the sender had read `AA`, as when an
  interface engine sends what it kept during an outage. A merge now waits for what came before it about its two numbers and for
  no other patient. After `[inbound]` `max_attempts` tries it is parked as `merge-awaits-registration` (#3813).
- **A later message about the old number no longer takes the place of a merge that waits.** The merge was then never done, and
  nobody was told. Every waiting merge is now applied, in the order of the messages (#3813).
