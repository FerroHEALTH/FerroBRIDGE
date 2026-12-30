- **A patient whom a webhook source removed keeps what is known of them in the identity source.** The bridge
  fed a `Patient` with the number and `active` false alone. That replaced the whole record: the name, the birth date and
  the sex went, and the feed left out the other numbers such as the BSN, the death and the multiple birth. It feeds
  nothing now, and the failures queue asks a person to look, as `patient-removed-at-source`. A retry or a replay after a
  removal reads the source again. The upgrade notes say how to find and repair the patients of earlier releases (#3784).
- **A told removal is checked at the source.** The reconciliation reads the deletions last, so a client who was removed and
  restored while the bridge was away counted as removed. A source that declares `removed_on` is now read when it tells a
  removal. While it still has the patient, the bridge registers nobody and reads again, and then the failures queue says
  that the source still has them. A retry registers a patient who is back (#3784).
- **A dismissed failure opens again for another reason.** It stays dismissed only while its reason code is the same
  (#3784).
