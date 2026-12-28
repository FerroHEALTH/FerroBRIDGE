- **A message whose answer was lost is taken when it is sent again, also after another message
  stored a part of it.** It was answered `AR` each time, so a sender that keeps its order stopped
  at that message. The bridge now finds in the CDR what the first delivery stored, stores nothing
  again and answers `AA`. When a composition of it stands beside one of another message, the
  sender is warned at MSH-10 and the failures queue lists it as `may-stand-twice`. That holds for
  a visit alone too, which was taken without a word before and could then no longer be cancelled.
  What the first delivery did not store so is told at its field and listed as
  `left-out-at-first-delivery`, `differs-from-first-delivery` or `visit-not-withdrawn`.
