- **A laboratory result stands at the time it was measured.** A result with a time of its own
  (OBX-14) is stored at that time, where it had the time of its order, and an order without a
  time takes that of its one specimen (SPM-17). An order with several times, such as a glucose
  curve, becomes a report for each. A collection over a period (OBR-7 to OBR-8) keeps its end.
  A result whose time nobody states had the moment of receipt as its time. The record, the
  FHIR report and the answer to the sender now say that the time is not stated. No patient
  summary, document description or OMOP load takes the time in that record for a stated one. A
  report sent as FHIR under the profile `hl7v2-laboratory-report` with no time is still refused.
  The time of the analysis (OBX-19) is never taken for it (#3272)
- **A result never takes the place of another measurement.** A final result of nine o'clock
  leaves the preliminary one of eight o'clock standing at its own time. A correction that names
  another specimen (SPM-2) than the result, and not its time, is refused with `AE` (#3272)
