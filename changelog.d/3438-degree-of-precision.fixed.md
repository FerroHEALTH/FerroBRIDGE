- **A date is stored as precise as its sender says.** HL7 v2 up to v2.5.1 can state that only the year,
  the month or the day of a time is known, as in `19500101^Y`. FerroBRIDGE stored 1 January 1950 for it
  and now stores 1950. A precision it cannot read is named in the answer.
- **The time a report was issued (OBR-22) or a document was written (TXA-6) is stored when it is sent to
  the minute.** It was lost without a word. A time to the hour is stored as the full hour, and the answer
  says so. A date alone is stored for a document, and for a report the answer says that it is not.
