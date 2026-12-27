- **One person who cannot be given no longer ends a search or a history.** A search for
  patients, professionals or organisations, or the history of one, answered an error when a
  single record in it could not be given, for example one with a date that is no date. It now
  gives the others and names that one in an `OperationOutcome`, with what to do and no value of
  the record. The history of a person who was deleted answered `410`; it now lists the versions,
  with the deletion as a `DELETE`. When the CDR or the terminology server does not answer, the
  whole search still fails. This concerns a site that set `[cdr] demographic = true`, which is
  off by default (#3493).
