- `fhir-types` 0.8.1: the codec keeps the element path it reports errors at in
  one buffer, so the JSON and XML codecs no longer allocate a string for every
  element they enter. A round trip of a three-parameter `Parameters` resource
  makes 156 allocations where it made 175. Every error message and location is
  unchanged.
