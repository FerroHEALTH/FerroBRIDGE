- **A patient whom a webhook source removed keeps the name and the birth date in the identity source.** The bridge fed a
  `Patient` with the number and `active` false alone, which replaced the whole record. It feeds nothing now: number,
  demographics and EHR stay, and the removal waits in the failures queue as `patient-removed-at-source`
  (#3784).
