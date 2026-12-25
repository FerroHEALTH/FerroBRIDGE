- A FHIR read of a `Patient` that the patient index merged into another one now says
  so: `active` is false and `Patient.link` names the survivor with `replaced-by`. Turn
  it on with `[identity_source] pdqm = true` when your patient index answers PDQm
  (ITI-78) under the same base, as FerroPIX does.
