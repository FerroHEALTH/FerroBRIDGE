- **A result whose time cannot be read is refused, and does not take the time of its order.** An
  OBX-14, OBR-7, OBR-8 or SPM-17 that holds no date or time that exists, such as a month 13, is
  answered `AE` at that field and listed as `time-unreadable`. Nothing of the message is
  stored. An empty OBX-14 still takes the time of the order. The same holds for
  the time of a vaccination (RXA-3) and of a document (TXA-4, TXA-6) (#3369)
