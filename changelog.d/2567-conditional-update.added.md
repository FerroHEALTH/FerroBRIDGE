- The FHIR facade serves the conditional update, `PUT [base]/{type}?[search
  parameters]`, as FHIR R4 defines it (http.html §3.1.0.4.3), with the `_id`
  and `identifier` search the conditional create takes: one match is updated,
  no match and no body `id` creates, no match with a body `id` is `404`
  (`updateCreate` is false), another body `id` than the match is `400`, and
  several matches are `412`. A `batch` entry takes the same form, as a
  transaction entry already did, and the `CapabilityStatement` declares
  `conditionalUpdate: true`.
