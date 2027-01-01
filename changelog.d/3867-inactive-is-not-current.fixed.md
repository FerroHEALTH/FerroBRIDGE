- A document that is marked `inactive` in the record, so no longer valid for use, no longer goes out as a
  current one. A read answers `404` with the reason. A search, a patient summary, a list of documents and the
  OMOP load leave it out and count it, and an outgoing feed takes back what it sent. It goes out again once a
  later version is complete.
