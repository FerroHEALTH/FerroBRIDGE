- `fhir-types` 0.8.2: the codec keeps the element path it reports errors at in
  one buffer, so the JSON and XML codecs no longer allocate a string for every
  element they enter. A round trip of a three-parameter `Parameters` resource
  makes 156 allocations where it made 175. Every error message and location is
  unchanged. The workspace crates that require
  `fhir-types` exactly take their next patch with it: `fhirconnect` 0.21.1,
  `ferrobridge-term` 0.31.1, `ferrobridge-fhirpath` 0.10.1,
  `ferrobridge-validator` 0.32.1, `ferrobridge-hl7v2` 0.48.1 and `eehrxf`
  0.61.1.
