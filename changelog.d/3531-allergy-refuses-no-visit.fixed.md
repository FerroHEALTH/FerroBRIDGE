- An ADT with a changed allergy that stands in the other record of a merged patient, that waits for a
  decision after an undone merge, or whose change is refused: the visit is stored in the right
  record and the answer is `AA`. The allergy stays as it is, the sender is told, and the failures
  queue lists it (`allergy-in-other-record`, `allergy-awaits-decision`, `allergy-not-changed`). The
  whole message was refused, or the new visit was stored in the old record.
