- A day of resolution or remission that stands beside a problem that is active, relapsed or recurrent, or beside a
  refuted diagnosis, is now quoted in a note: "date of resolution in the record: 2004-05-10". FHIR has no place for it
  there, so it was not given, and the next update of anything took it out of the record without a word. It now stays.
  When such a problem gets the status `inactive`, `remission` or `resolved`, or its status is left out,
  that earlier day goes and the answer names it (#3554).
- When the record says in words how an illness stands, such as "Relapsed", and an update ends that illness, the
  answer now says that the earlier date of resolution stays, and that another day goes in `abatementDateTime` (#3554).
