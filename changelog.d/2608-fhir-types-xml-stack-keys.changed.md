- `fhir-types` 0.8.1: the XML codec joins each key it looks up on the stack, so
  `to_xml` and `from_xml` no longer allocate a string for every schema field and
  choice variant. A round trip of a three-parameter `Parameters` resource makes
  175 allocations where it made 754. The XML it writes and the JSON it reads
  back are unchanged.
