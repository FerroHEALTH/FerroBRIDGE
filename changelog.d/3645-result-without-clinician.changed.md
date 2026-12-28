- **A laboratory result that names no clinician is stored, and no longer refused.** The system that
  sent it (MSH-3) stands in the place of its author, no clinician is made up, and the `AA` has one
  warning that says so. A CDR that asks for a professional, such as FerroEHR, needs a
  `commit_composition` grant with the origin `device`, and after it `device_identifier_issuer` in the
  source with the issuer of that grant. Make the grant before you upgrade. A letter or an order that names nobody is still refused.
- **Nobody stays the author of a laboratory value they did not report, with one exception.** A correction that names no
  clinician, or only who ordered the test, no longer leaves the earlier observer as the author of the
  new version. The version before keeps its own author. Who ordered the test only fills the place, and
  the sender is warned of it at OBR-16. One case is not repaired: when a correction of a part of the
  results names another observer, the report keeps its first author, also above the new value, and
  the sender is told (#3722).
- **Who interpreted a report (OBR-32) is its author,** before the observer of a single result
  (OBX-16) and who ordered it. An observer who is another person is named in a warning.
- **A result or a visit that names no clinician and that the CDR may not take (`403`) is answered
  `AE`,** so the sender does not repeat it without end. The answer names the grant and the setting,
  and the failures queue lists the message as `clinician-not-named`.
