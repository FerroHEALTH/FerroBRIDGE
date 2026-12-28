- **An update over FHIR keeps what the entry holds and no read shows**, such as the cause of a diagnosis that another
  application stored. The update wrote the entry without it, and the answer said nothing. When the update takes out the
  part it belonged to, or gives its place another value, the answer names it with
  `Prefer: return=OperationOutcome`. When the update does not tell which of several parts it is about, or makes the
  entry one about something else, it is refused with `422` and names what the record holds (#3262).
