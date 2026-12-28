- **One stored value that FHIR has no form for no longer hides a whole report or ends a search.** A
  laboratory report with a bleeding time stored as a duration, a potassium of "about 4.2" or a range
  without its lower limit could not be read at all. Now the result goes out with the
  `dataAbsentReason` `unsupported`, which quotes the value, and the other results stay. Another
  optional element, such as the severity of a diagnosis, is left out and a `note` says so, to a reader
  and to a server that FerroBRIDGE sends to. Where the rest would say something else without the
  value, such as a status, the end of an illness or the conclusion of a report, the resource is still
  refused, now with a `422` that names the place, and a search gives the other hits.
- **An update over FHIR no longer takes such a value out of the record.** Whatever a client sends in
  its place, the value stays until the client sends another one. A corrected value of a result with
  several no longer stands beside the old one.
