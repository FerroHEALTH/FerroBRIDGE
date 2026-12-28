- **A patient who is admitted under a new visit number is on the ward.** An A06 with the visit before
  in MRG-5, or with the account before in MRG-3, was refused, so the record kept the patient in the
  emergency department. It now opens the new visit at the time of admission. The visit before is not
  changed: the sender is told, and with MRG-5 the failures queue lists it as `visit-to-be-ended` until
  its A03 comes. An A07 back to the visit before is taken while that one is open.
