- A document that is marked `inactive` in the record, so no longer valid for use, is not made current again by a
  change any more. An update over FHIR answers `409`. An HL7 v2 message that corrects it or takes a part of it
  back is answered `AE` and stands under Failures as `marked-inactive`, as one that needs a decision. It is not
  moved to another record either. Store it as `complete` when it holds after all, and send the change again. A
  message that takes the whole document back deletes it, except a laboratory report that somebody else stored in
  between: that message is answered `AE`.
