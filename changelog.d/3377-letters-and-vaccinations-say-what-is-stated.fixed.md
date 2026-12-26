- **A letter and a vaccination say what nobody stated.** The author of a letter is who wrote it
  (TXA-9), and that of a vaccination who gave it (RXA-10), each from its own order. Who performed
  the activity (TXA-5), who ordered it (ORC-12, OBR-16), who keyed it in (EVN-5) and who gave a
  vaccination that is told from history only fill in the composer, and the `feeder_audit` says so. A
  letter without TXA-4 and TXA-6 and a vaccination without RXA-3 are stored, their times are named as
  filled in, and the `AA` warns at the field (#3375)
- **A vaccination without a day is never merged unseen.** Two that name no day (RXA-3), or a year or a
  month alone, and no order number (ORC-3) are both stored when a list has both. A list that comes
  again is recognised by how many there are, with a warning at RXA-3. One beside another of the same
  vaccine that may be on the same day is stored, and the sender is asked to look. The Comment of the
  report says when the time shown is the time of receipt, for who reads the record with AQL. A year
  such as `9999` in the time of a result, a vaccination or a letter is answered `AE`, as a month 13
  is (#3375)
- **A second vaccination (RXA) behind one ORC is no longer left out.** From HL7 v2.5 on such a message is
  answered `AE` at that RXA and nothing of it is stored. Before, it was answered `AA` without that
  vaccination, and its route and site stood with the one before. In v2.3, v2.3.1 and v2.4, where the
  ORC is optional, each RXA is stored as a vaccination of its own (#3375)
- **The answer about a letter names the field of the message.** An observer of a part of a letter
  (OBX-16) only fills in its composer, after TXA-5. A second person in TXA-9 is told with a warning
  there. A signed letter that leaves out the time of the dictated one is refused at TXA-4 (#3375)
