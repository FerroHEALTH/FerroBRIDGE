- **An update over FHIR keeps what the entry holds and no read shows**, such as the cause of a diagnosis that another
  application stored. The update wrote the entry without it, and the answer said nothing. With
  `Prefer: return=OperationOutcome` the answer now names in one line what stays beside a change, so that somebody can
  check it. A resource that is sent back as it was read changes none of it.
  It also names what goes: all that was said of a reaction that is taken out, of a diagnosis or a medicine that is
  replaced by another one, and the old amount of a day beside a new dosage. Only an update that may be about two parts
  of one entry is refused, with `422`, and nothing is saved (#3262).
- An update of a `MedicationStatement` that leaves out `basedOn` names the number of the order that it takes out, and a
  `basedOn` that only names the record it was read from is no longer stored as the number of the order (#3262).
