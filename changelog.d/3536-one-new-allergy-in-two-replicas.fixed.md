- **A new allergy that two replicas take at the same moment is stored once.** Two messages of
  one patient on two connections could store it twice, and the second one was known to nobody:
  a later change or deletion (IAM) reached one of the two. When an earlier message with the same
  allergen got no answer and nobody knows whether it is stored, the allergy is stored: the sender
  is warned, and the failures queue lists its composition as `may-stand-twice`. When the CDR holds
  the earlier message, the visit is stored and the allergy is not, and the queue lists it as
  `allergy-awaits-earlier-message` until the record says what the message says.
  This is a known problem of v0.0.45, solved.
