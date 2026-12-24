- A result with a bound, such as "< 5 mg/L", no longer reads as an exact 5.
  `etl fhir` lost it always, and `etl run` where the OMOCL mapping names no
  `operator_concept_id`. `MEASUREMENT` now always has the operator, and
  `OBSERVATION`, which has no column for it, holds the text `<5` and no number. A
  percentage keeps its bound between openEHR and FHIR, both ways. Fill your OMOP
  databases again to get the bounds; percentages that came in over FHIR or HL7 v2 have to
  be sent again too. The upgrade page of the book says how (#3027).
