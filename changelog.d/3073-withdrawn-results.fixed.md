- **A withdrawn laboratory result leaves the record.** A result sent again with OBX-11 `D`
  (deleted) or `W` (wrong, such as one sent for the wrong patient) goes from its report in a
  new version, and a report none of whose results is left is deleted. It was stored as a
  result before. The versions before stay readable, and an older message that comes again
  does not bring the result back, nor does one that is not dated after the withdrawal. What is
  left of the report has the status corrected. A withdrawal the bridge cannot make for certain is refused
  with `AE`, and the reason says what to do. **At the upgrade:** when your CDR has its
  sign-in on, give the bridge the right to delete a composition as well
  (`system/composition-*.crud`) (#3073)
