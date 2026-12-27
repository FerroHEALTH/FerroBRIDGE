- **A laboratory result that is taken back leaves the record.** A result sent again with
  OBX-11 `D` (deleted) or `W` (wrong, such as one sent for the wrong patient) goes from its
  report in a new version, and a report with no result left is withdrawn as a whole. The
  versions before stay readable. The bridge does it only when the message says for certain
  which result it means and nobody else changed the composition: otherwise it answers `AE`,
  the result still stands, and the reason says what to do. The old message that comes late
  does not bring the result back. The `AA` and the failures queue (`result-taken-back`) say
  what was done, and a comment on such a result (`NTE`), which the record does not take in,
  is named in the `AA`. **At the upgrade:** when your CDR has its sign-in on, give the bridge the
  right to delete a composition as well (`system/composition-*.crud`) (#3073)
