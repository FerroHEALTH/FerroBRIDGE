- **An allergy of an HL7 v2 message that names nobody who recorded it has the system that sent it (MSH-3) in the
  place of its author,** as the visit of the same message has, and no longer FerroBRIDGE. No clinician is made up,
  the record says that nobody stated the author, and the sender gets a warning at EVN-5 for a new allergy.
  A FerroEHR that refused such allergies takes them with a `commit_composition` grant with the origin `device`,
  and after it `device_identifier_issuer` in the source.
