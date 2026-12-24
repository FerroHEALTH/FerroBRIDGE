- In a FHIRconnect mapping, a path below a value of several possible types now means the type
  that the enclosing mapping converts, and a `manual` can set the kind of a `DV_PROPORTION`
  (#3079).
- A result with no value whose element allows several types keeps the reason as a null flavour
  (#3079).
- A FHIR concept with no code is stored as a text where the template allows a coded text or a
  text (#3079).
