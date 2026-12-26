- A resource sent without its date no longer reads back with the moment the bridge received it. The
  time openEHR requires is still filled in, and the record names it as filled in its `FEEDER_AUDIT`:
  the start of the composition, the origin of a history, the time of an event and the time of an
  action. The FHIR answer and the OMOP load leave such a time out. A prescription, a procedure and a
  result whose profile requires the date are refused without it, and the refusal names the element.
  A visit query that aliases `visit_handled` opens no visit from a filled start. A search by date
  still compares the time the record holds, so it finds such a record by the moment of receipt.
