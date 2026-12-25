- The range of a numeric laboratory result (OBX-7) is stored as the bounds of its value when the
  sender writes numbers, such as `3.5-5.6`, `<5` or `>60`, in the unit of the result. A range in any
  other form stays the text it was, and the message's counts name it as `text-range` (#3169).
- The flag of a numeric laboratory result (OBX-8) is also its normal status when openEHR has the same
  flag: `HHH`, `HH`, `H`, `N`, `L`, `LL` and `LLL`. Every flag stays stored as it was sent (#3169).
- In a FHIRconnect mapping, a method of `type: NONE` below a method that chose the kind of a value
  keeps that kind for the paths under it, whatever FHIR element it names itself (#3169).
- A result whose value another mapping replaced in the composition counts as lost, so its message is
  refused. Before, both counted as stored (#3169).
