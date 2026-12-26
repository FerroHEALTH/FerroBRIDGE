- A prescription sent without a `requester` no longer reads back as requested by who sent it. The
  record still names the sender, or FerroBRIDGE, as its composer, since openEHR requires one, and the
  `feeder_audit` says that nobody stated them. The answer gives the `requester` as `unknown`, as does
  a medicine in a discharge report, a dispense has no `performer`, and a laboratory report has an
  `unknown` author. This also holds for a signed-in professional: a resource has to name its
  requester. The outcome of the write says so.
- An HL7 v2 message names its author in OBX-16, or an order in ORC-12 or OBR-16. Who ordered a
  result, a letter or a vaccination and the operator who keyed in the event (EVN-5) still become the
  composer when nobody else is named, but no answer names them as the author. EVN-5 is read last.
- In a record of an earlier release that lists its composer as filled in, no answer names them as the
  author, because those releases did not record whether somebody stated them. This includes the
  clinicians of HL7 v2 messages stored by release 0.0.43 or earlier.
