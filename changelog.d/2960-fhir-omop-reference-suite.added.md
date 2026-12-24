- `etl fhir` is held to the reference test suite the HL7 FHIR to OMOP guide points
  to, at a pinned commit: 58 of its 68 applicable R4 assertions pass. Two of the
  others contradict the guide (#3023), and eight read an allergy that is no valid R4
  resource (#3044). The suite check names all ten with their issue (#2960).
