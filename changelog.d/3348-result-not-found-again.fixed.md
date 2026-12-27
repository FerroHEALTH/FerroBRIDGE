- **A result the bridge cannot find again is told.** When a mapping of your own puts a
  laboratory result where FerroBRIDGE does not find it again, the `AA` has a warning at its
  OBX, and a later correction is refused with `AE` and `correction-original-unfound`. It was
  stored beside the original. A result of another patient or another time under the same
  order number is still corrected (#3348)
