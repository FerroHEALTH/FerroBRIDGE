- A document that is marked `inactive` in the record, so no longer valid for use, no longer goes out as a
  current one. A read answers `404` with the reason. A search, a patient summary, a list of documents and the
  OMOP load leave it out, count it apart from the drafts and say so. Such a document can still hold a true
  allergy or medicine, for instance when it was closed at a discharge, so they say to look in the record
  itself. **Count these documents before you upgrade**
  ([the query](https://ferrobridge.eu/docs/operate/upgrades.html#documents-marked-inactive-0052)).
- The outgoing feed takes back what it sent of a document that is marked `inactive` after the upgrade, and
  sends it again once a later version is complete. What was marked before the upgrade **stays at the
  receiver** until you take it back ([how](https://ferrobridge.eu/docs/operate/upgrades.html#documents-marked-inactive-0052)).
- A vaccination that comes again over HL7 v2 while the one in the record is marked `inactive` is answered
  `AA` with a warning that it is given out nowhere.
