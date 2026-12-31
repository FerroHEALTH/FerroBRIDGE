- A result, or a FHIR write that carries its `Patient`, is no longer stored in the record of one of two patients when the patient index names two
  active patients for its number, as around the day on which a number is handed on. It is refused (`AE` at PID-3, `409`
  over FHIR) and listed as `number-of-two-patients`, unless the two are one patient who stands there twice: with the same whole birth date and given name and no other sex, and nothing in the message differs from them.
  Before, it was stored when it shared the given name or the birth date with each of them, or stated only one of the
  two. While a registration under the number is open, it is listed as that too, and no operator can say that it is one patient. A message without a given name or a birth date therefore asks the index who has the number (one ITI-78 query) (#3819).
- A message with several patients (PID) of which a later one is not surely the holder of the number is no longer stored when
  a registration under that number was waited for. Before, only the first one was compared again after the wait (#3819).
