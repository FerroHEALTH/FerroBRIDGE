- **A patient who is admitted from the emergency department (A06), or becomes an outpatient again
  (A07), changes class and place in the record.** The visit stays one and begins at the arrival,
  whatever order the messages come in and however often PV1-44 repeats the time of admission. That
  time and its corrections stand in the audit of the visit, and the sender is told. A length of stay
  counted from the start includes the hours in the emergency department. What is entered after a
  downtime counts from when it happened, so a transfer of before the admission moves nobody. A
  discharge (A03) is refused only when it lies before an arrival or an admission whose time a message
  states. One before a time of entry (EVN-2) is taken, and listed as `visit-begins-at-its-end`.
