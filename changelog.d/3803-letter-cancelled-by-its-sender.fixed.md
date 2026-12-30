- **A letter that its sender cancels leaves the record.** A hospital that sent a letter again (`MDM^T02`, the same TXA-12)
  with `CA` in TXA-19 was answered `AE` with `document-number-reused`, and the letter stayed visible in the record and over
  FHIR. The bridge deletes the composition now, which keeps its versions in the CDR, and a read over FHIR is answered
  `410`. A letter made obsolete (`OB`) or unavailable (`UN`) gets a new version with that status and is no longer read
  over FHIR, and an unavailable one that becomes available (`AV`) is read again. A late copy brings no letter back. A
  cancel for a number the record of the patient does not hold is refused with `AE`, and nothing is stored for
  it. **To do:** look in the failures queue for `document-number-reused` entries of letters that were
  cancelled, and have the sender send those cancels again (#3803).
