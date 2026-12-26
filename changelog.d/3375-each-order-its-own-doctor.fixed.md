- **Each order and report of an HL7 v2 message names its own doctor.** Every composition of a
  message had the first clinician the message names. A second report now names its own responsible
  observer (OBX-16) and a second order who ordered it (ORC-12, OBR-16). One whose own order names
  nobody has no author, and takes no name from another order. When the results of one report name
  more than one observer, the first is its author, and the answer has a warning for each place whose
  name is not stored (#3375). A record stored before keeps the name it has, so look at messages with
  several orders.
- **A corrected report by specimen (`OUL^R22` to `OUL^R24`) finds the report it corrects.** Its ORC
  stands after the OBR, and the results behind it were read as those of no order (#3375). A new report
  has the time of its own OBR-7 or SPM-17 now. FerroBRIDGE does not know the reports by specimen that an
  earlier version stored: a correction of one of those still stands beside it, so look for them.
