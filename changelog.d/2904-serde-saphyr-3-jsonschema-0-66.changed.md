- The mapping crates move to `serde-saphyr` 3 and `jsonschema` 0.66, which
  their public APIs name: `openehr-mapping-core` 0.16.0 and `fhirconnect`
  0.30.0, with `ferrobridge-hl7v2` 0.61.0 and `eehrxf` 0.74.0 on them. A
  dependant that names a `serde-saphyr` or `jsonschema` type moves with them.
  Under `serde-saphyr` 3 a quoted or block scalar in a mapping file is a
  string unless a `!!` tag types it, and `!int` and `!str` are application
  tags; the mapping files this repository ships load unchanged.
