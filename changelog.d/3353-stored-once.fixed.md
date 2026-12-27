- **A letter or a vaccination is no longer stored twice when the answer of the CDR is
  lost, or when two replicas take it at the same moment.** Each HL7 v2 message names the
  CONTRIBUTION it is stored in, so a message that is sent again is found in the CDR and
  finished. While a document or the vaccinations of a patient are stored, every replica
  waits for it. Another message about the same thing is answered `AR` with
  `an-earlier-message-is-not-finished` when an earlier one is in the CDR and was never
  acknowledged: send that one again first. The bridge asks for it in the
  record it was written to. `[cdr.endpoint] timeout` may be two minutes at most now, and the
  server does not start with a longer one.
