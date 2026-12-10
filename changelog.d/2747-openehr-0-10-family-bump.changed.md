- The workspace moves to the `openehr-*` crates 0.10.0, `ferrohealth-server`
  0.16.5, `ferrohealth-telemetry` 0.6.4, `ferrohealth-usage-report` 0.9.1,
  `ferrohealth-config` 0.5.3 and `ferrohealth-smart` 0.41.4. The `openehr-*`
  types are part of the public API of `openehr-mapping-core` and
  `fhirconnect`, so they move to 0.13.0 and 0.25.0, and `ferrobridge-hl7v2`,
  which requires `fhirconnect`, moves to 0.53.0. A dependant moves the
  `openehr-*` crates to 0.10 with them.
