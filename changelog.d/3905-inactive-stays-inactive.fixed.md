- A document that is marked `inactive` in the record, so no longer valid for use, is not made current again by a
  change any more. An update over FHIR answers `409`. An HL7 v2 message that changes or withdraws it is answered
  `AE` and stands under Failures as `marked-inactive`. It is not moved to another record either. Store it as
  `complete` when it holds after all, and send the change again.
