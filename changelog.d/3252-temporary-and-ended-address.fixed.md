- **A temporary address and an address that has ended say so.** An address FerroEHR holds as
  temporary accommodation was given without its `use`, and an address or a number whose time
  was over without its `period`, so both read as the current one. The address now has the
  `use` `temp`, in both directions, and an address or a number has the `period` its contact is
  valid.
- **An address or a number that has ended is refused when you send it.** A `Patient` with a
  `period` that is over, on an address or a number, was stored as if it were the current one.
  A create or an update with one now answers `422` and stores nothing, and `$validate` says
  the same. Leave out an address or a number that has ended: an update without it takes it
  out of the record. A `Patient` you read and send back unchanged is still accepted. A
  sender that always sends old addresses gets nothing of that patient stored until it leaves
  them out. An address that ended cannot be corrected over FHIR. A `period`
  that ends later, or that only has a start, is not stored, and the answer names it with
  `Prefer: return=OperationOutcome`. Both points concern a site that set
  `[cdr] demographic = true`, which is off by default (#3252).
