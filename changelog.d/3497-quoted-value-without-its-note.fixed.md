- A value that FerroBRIDGE quotes in a note, since FHIR has no code for it, now stays in the record when an update
  leaves the note out or changes the line. An application that shows no notes took such values out without a word: a
  refuted allergy then stood as one that nobody doubts, and an illness that ended in 2004 as one that may still be
  there. Another status or another date in its own element still replaces the value, and a new `clinicalStatus`
  `active` takes the date of resolution out and names it in the answer (#3497).
  This is a known problem of v0.0.45, solved.
- A quoted value with a line break is recognised when the note comes back, and is no longer stored as a comment
  (#3497).
