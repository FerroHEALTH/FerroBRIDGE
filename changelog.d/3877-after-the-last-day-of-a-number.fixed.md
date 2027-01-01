- A result, or what a FHIR write with its `Patient` holds, that was taken before the first day on which the patient has the number, as the patient index states it, is
  no longer stored in their record when it states no given name or birth date to compare, or when one of them or the sex
  differs. It can be of the patient who had the number before. A time that is written in UTC counts as before when it was that day anywhere in the world. It is refused (`AE` at PID-3, `409` over FHIR) and listed
  as `number-of-another-person` (#3877).
- A registration that is applied because the last day of its number (CX-8) is over is listed under **Patients to look
  at** as `last-day`, a kind to pick there, so a mistyped last day can be found. Nothing is parked (#3877).
- The entry `patient-unknown` of an HL7 v2 message says how many resources of each kind the message holds, such as an
  allergy, and no value of them (#3877).
