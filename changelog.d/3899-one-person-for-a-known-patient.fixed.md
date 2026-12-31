- A `POST Patient` no longer stores a second `PERSON` for a patient the CDR holds already, as FerroEHR
  does when the patient index announces somebody. The bridge asks the CDR for the number first. A
  person with numbers and nothing else gets what was sent. For a person who has a name, for several
  persons with the number, and for a number that is somebody else's to the patient index, the answer is
  a `409`, and nothing is stored. When the CDR does not answer the question, nothing is stored either.
  This concerns a site that set `[cdr] demographic = true`, which is off by default, and it needs a
  `system_query` under `[facade.party_search.types.Patient]`. Without one the bridge cannot ask, stores
  as before, and warns of it at its start.
