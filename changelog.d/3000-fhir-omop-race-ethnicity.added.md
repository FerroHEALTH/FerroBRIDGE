- `etl fhir` writes race and ethnicity from the US Core extensions, by the rules of the
  HL7 FHIR to OMOP guide. A person with several races gets the concept "More than one
  race" and an `OBSERVATION` row for each, dated by the last visit in the input. The
  FHIR package `terminology/omop-values/` moves to 0.2.0 with the two maps this
  needs: load it into the terminology server again, since `etl fhir` refuses to start
  without them (#3000).
