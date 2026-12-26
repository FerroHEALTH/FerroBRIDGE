- A prescription sent without a `requester` no longer reads back as requested by who sent it. The
  record still names the sender, or FerroBRIDGE, as its composer, since openEHR requires one, and the
  `feeder_audit` says that nobody stated them. The answer gives the `requester` as `unknown`, a
  dispense has no `performer`, and a laboratory report has an `unknown` author. This also holds for a
  signed-in professional: a resource has to name its requester. A clinician an HL7 v2 message names is
  still answered.
- In a record of an earlier release that lists its composer as filled in, no answer names them as the
  author, because those releases did not record whether somebody stated them.
