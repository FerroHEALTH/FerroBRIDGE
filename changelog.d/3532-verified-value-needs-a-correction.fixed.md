- A final result (OBX-11 `F`) with another value, over a result whose only value is final and has
  an empty line that is not verified (`R`) beside it: the old value stands and the message is
  answered `AE`, since HL7 table 0085 asks a correction (`C`). It was stored with a warning. A final
  `""` is now told as a deletion that needs a `C`, and no longer as "another value".
