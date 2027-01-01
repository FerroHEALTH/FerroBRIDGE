- Two merges of a webhook source that go into each other are parked at once, as
  `merges-into-each-other`. The entry of a merge of such a source shows both numbers, and a retry asks
  for a confirmation that somebody compared them. A merge that the recovery poll found before an
  operator dismissed the question about its number waits for a decision of its own.
