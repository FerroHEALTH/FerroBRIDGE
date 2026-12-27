- **A `Patient` with a `gender` can be registered and changed over FHIR.** The set
  `annex-x` wrote the code of the sex without its words, which openEHR asks for, so each
  create of a `Patient` with a `gender`, and each update of a person whose record holds a
  sex, answered `422`. A `Patient` without a name is still refused, since openEHR holds
  nobody without one, and the answer now names `Patient.name`. It concerns a site that set
  `[cdr] demographic = true` (#3257).
