- **A message whose answer was lost is taken when it is sent again, also after another message
  stored a part of it.** It was answered `AR` each time, so a sender that keeps its order stopped
  at that message. The bridge now finds in the CDR what the first delivery stored, stores nothing
  again and answers `AA`. When a composition of it stands beside one of another message, the
  sender is warned at MSH-10 and the failures queue lists it as `may-stand-twice`. What the first
  delivery was stored without is told at its field and listed as `left-out-at-first-delivery`.
