- A resource of a FHIR transaction that is stored inside another one is now checked like every other: when the
  record has no place for something that changes its meaning, or for its security label, the Bundle is refused, and
  what is only left out is named in the answer. Before, both went unsaid.
