- The failures queue also holds each FHIR facade write the mapping refused
  and each HL7 v2 message the face answered `AE` or `AR`, named by the
  resource or by sender and MSH-10, never by a value. A retry of one
  answers `sender-resends`, since only the sender holds the record.
