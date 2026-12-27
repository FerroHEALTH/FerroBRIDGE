- **A result the bridge cannot find again is told.** When a mapping of your own puts a
  laboratory result where FerroBRIDGE does not find it again, the `AA` has a warning at its
  OBX, and a later correction is refused with `AE` and `correction-original-unfound`. It was
  stored beside the original. A result of another patient or another time under the same
  order number is still corrected. A withdrawal (OBX-11 `D` or `W`) that can mean such a result is
  refused with `AE` and `withdrawal-original-unfound`, and takes no other result out of the record,
  also when another result of the test was taken back before.
  A correction whose own result is not found again has the same warning when it is sent again (#3348)
