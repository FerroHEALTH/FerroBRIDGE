- The console's Overview draws the HL7 v2 messages accepted per hour beside
  the records mapped to FHIR and to the OMOP CDM, and its Lanes card lists
  the FHIR facade, the OMOP ETL, the HL7 v2 listener and the change feed,
  with the change feed's consumers following and its parked events, each
  linking to its page. `GET /operator/overview` gives each hour an `hl7v2`
  count and carries the change feed's `consumers`, `following` and `parked`
  counts.
