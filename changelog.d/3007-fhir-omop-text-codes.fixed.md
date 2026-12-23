- `etl fhir` loads a resource coded by text alone, with concept 0 and the text as
  its source value, and an allergy keeps the text of its substance. It refused
  the first and lost the second. The run report counts these rows (#3007).
