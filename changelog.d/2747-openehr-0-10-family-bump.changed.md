- The workspace moves to the `openehr-*` crates 0.10.0 and takes
  `ferrohealth-smart` 0.41.4. The `openehr-*` types are part of the public
  API of `openehr-mapping-core` and `fhirconnect`, so they move to 0.13.0
  and 0.25.0, and `ferrobridge-hl7v2`, which requires `fhirconnect`, moves to
  0.53.0. A dependant moves the `openehr-*` crates to 0.10 with them.
