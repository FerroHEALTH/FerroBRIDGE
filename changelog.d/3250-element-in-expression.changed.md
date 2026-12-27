- An `OperationOutcome` of the facade names an element in `issue.expression`, in a refusal
  as in a warning. A refusal named it in `issue.location`, which FHIR R4 deprecates for an
  element. `issue.location` keeps the name of a search parameter and the `fullUrl` of an
  entry. A client that reads the element of a refusal reads `issue.expression` (#3250).
