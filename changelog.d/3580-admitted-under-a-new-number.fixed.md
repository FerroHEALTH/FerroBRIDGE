- **A patient who is admitted under a new visit number (A06 with MRG-5) is on the ward.** The message
  was refused, so the record kept the patient in the emergency department. It now opens the new visit
  at the time of admission. The visit before is not changed: the sender is told, and the failures queue
  lists it as `visit-to-be-ended` until its A03 comes.
