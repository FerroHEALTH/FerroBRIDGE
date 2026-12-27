- An admission (A01 or A04) that is sent again after an A08 named another place no longer
  moves the patient back to the admission ward. The sender gets a warning at PV1-3 and the
  message is listed as `visit-place-differs`, as after a transfer. The same holds for a visit
  whose first message was no admission, such as a stay that was running when the site connected.
- A transfer from before the first admission that arrives late no longer moves a patient who
  was admitted at the place they arrived at.
- An event time that names its hour alone (EVN-2 or EVN-6 `2026030114`) gives a warning when
  the visit takes it as its start, its end or the time of a move: it is stored as the full hour.
- Closing a `visit-place-differs` of an admission sent again no longer hides one of a cancelled
  transfer of the same visit.
- A new admission (ADT^A01) that says when it took place and names the first ward again, after an
  update (A08) had named another: the record shows the patient at that ward. They stayed at the ward
  of the update, and nobody was told.
