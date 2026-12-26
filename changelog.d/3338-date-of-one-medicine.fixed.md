- The date one medicine was asserted on (`MedicationStatement.dateAsserted`) is stored with that
  medicine. It was stored as the start of the whole patient summary, so every other medicine read
  back with it. A medicine recorded as an action has no place for such a date, and none is written.
  A summary written by an earlier release reads back without `dateAsserted`, and the date of the
  whole summary stays the date of the one medicine: it was stored there, and nothing in the record
  says so. A new version of the summary puts both right.
