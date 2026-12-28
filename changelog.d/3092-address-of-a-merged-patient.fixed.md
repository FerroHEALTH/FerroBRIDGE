- **A write to the FHIR address of a merged patient goes to the survivor's record.** Where
  `Patient/<id>` is the pseudonym itself (no `Patient` party context), the bridge kept writing
  into the EHR of the merged person. It now asks the patient index which pseudonym the person has,
  in each request, so after an undone merge the address stands for its own person again. FerroPIX
  answers this from v0.0.74. An index that names several pseudonyms and marks none as `old` gets the
  write refused with `422`, since the bridge cannot tell who survived.
