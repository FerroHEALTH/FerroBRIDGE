- **Breaking:** Set a key in `[[state.numbers.keys]]` before you upgrade:
  the FHIR facade and the HL7 v2 face refuse to start without one, and
  `openssl rand -base64 32` makes it. FerroBRIDGE now keeps under which patient
  number each composition came in, sealed under that key, so a result can be
  found again after a merge of two persons is undone. The book says what is kept,
  why, and when it is gone.
