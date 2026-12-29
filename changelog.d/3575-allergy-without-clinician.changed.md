- **An allergy of an HL7 v2 message that names nobody who recorded it has the system that sent it (MSH-3) in the
  place of its author,** as the visit of the same message has, and no longer FerroBRIDGE. No clinician is made up,
  the record says that nobody stated the author, and the sender gets a warning at EVN-5 for each new or changed
  allergy. An allergy that a later message changes has the operator of that message (EVN-5), or its sending
  system, and no longer the person who recorded what it said before; the version before keeps that person.
  A FerroEHR that refused such allergies takes them with a `commit_composition` grant with the origin `device`,
  and after it `device_identifier_issuer` in the source.
