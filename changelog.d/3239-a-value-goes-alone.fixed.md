- **One stored value that FHIR has no form for no longer makes a whole resource unreadable.** A
  laboratory report with a bleeding time stored as a duration could not be read at all. Now the
  result goes out with the `dataAbsentReason` `unsupported`, which quotes the duration, and the other
  results stay. Another optional element, such as the onset of a diagnosis, is left out and named by
  the tag `SUBSETTED`. Where the rest would say something else without the value, such as a status or
  the end of an illness, the resource is still refused, now with a `422` that names the place, and a
  search gives the other hits. An update that sends such a `dataAbsentReason` back is refused, since
  it would take the value out of the record.
