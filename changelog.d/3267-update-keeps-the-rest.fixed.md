- An update of a `Patient`, a `Practitioner`, a `RelatedPerson` or an `Organization`
  over FHIR changes what the client changed and keeps the rest of the record. It wrote a
  new version of only what FHIR shows, so the reference to the person's health record,
  their care relationships and what an address is used for were lost. When a change
  cannot be told to belong to one address of several, or a changed address stands in a
  contact with a period FHIR does not show, the answer is a `422` that names the place
  and says how to write it. It concerns a site that set `[cdr] demographic = true` (#3267).
