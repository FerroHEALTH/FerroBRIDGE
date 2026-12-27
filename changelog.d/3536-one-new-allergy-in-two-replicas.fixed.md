- **A new allergy that two replicas take at the same moment is stored once.** Two messages of
  one patient on two connections could store it twice, and the second one was known to nobody:
  a later change or deletion (IAM) reached one of the two. A visit is never refused for it. When
  an earlier message with the same allergen got no answer, the visit is stored and the allergy is
  not, since the record may hold it already: the sender is warned, and the failures queue lists it
  as `allergy-awaits-earlier-message` until a later message finds or stores it.
