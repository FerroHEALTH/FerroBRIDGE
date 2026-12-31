- A result or a FHIR write is no longer stored in the record of one of two patients when the patient index names two
  active patients for its number, as around the day on which a number is handed on. It is refused (`AE` at PID-3, `409`
  over FHIR) and listed as `number-of-two-patients`, unless it states the same given name, birth date and sex as both.
  Before, it was stored when it shared the given name or the birth date with each of them, or stated only one of the
  two. A message without a given name or a birth date therefore asks the index who has the number (one ITI-78 query) (#3819).
