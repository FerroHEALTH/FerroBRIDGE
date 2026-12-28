- **A write to the FHIR address of a merged patient goes to the survivor's record.** Where
  `Patient/<id>` is the pseudonym itself (no `Patient` party context), the bridge kept writing
  into the EHR of the merged person. It now asks the patient index which pseudonym the person has,
  in each request, so after an undone merge the address stands for its own person again. FerroPIX
  answers this from v0.0.74. A write is refused with `422` when the index knows nobody by the
  pseudonym, and when it names several and marks none as `old`, since the bridge cannot tell who
  survived.
