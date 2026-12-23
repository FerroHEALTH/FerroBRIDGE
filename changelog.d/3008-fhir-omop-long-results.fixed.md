- `etl fhir` loads an observation whose text result is longer than its CDM column.
  The whole text goes to a `NOTE` row of the same person, visit and time, and the
  value column stays empty, since a cut result can say the opposite of the whole
  one. It refused such an observation. The run report counts the notes (#3008).
