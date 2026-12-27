- **A result, letter or vaccination that comes before its patient is
  registered is no longer lost.** The bridge keeps the message, sealed, and
  stores it by itself once the patient is registered, by an ADT message, the
  patient index or FHIR, in the order the messages were made. Until then the
  sender is answered `AE` with a text that says the message is kept and not in
  the record, and the message stands in the failures queue with its reason. It
  is kept for seven days and at most 1000 wait; `[hl7v2.waiting] retention` and
  `messages` change that, and a `retention` of `0s` keeps nothing. The state
  store gets a new table.
