- **A prescription of several medicines is received as HL7 Europe MPD 1.0.0 publishes it.** Each `MedicationRequest`
  becomes an order of its own in one entry, whether a `RequestGroup` joins them or one `groupIdentifier`. The number of
  the prescription is stored and comes back on each medicine. The number of one line and the group itself have no place in
  the record and are named in the answer. The orders stand in the order of the group. What the group says in words of a
  medicine, or of all, is stored in the comment of each order it concerns, behind a sentence that names the prescription,
  which of its medicines this is, the others and the author of the note. The answer says that these words stand in a
  comment alone. A group that says how its medicines depend on each other, such as a choice or an order in time, is refused with the name of that element, and nothing is stored (#3765).
- **An order with refills that does not say how many are left can be read over FHIR again.** The extension for the
  remaining dispensations was written without a value, which R4 forbids (`ext-1`), so the read was refused (#3765).
