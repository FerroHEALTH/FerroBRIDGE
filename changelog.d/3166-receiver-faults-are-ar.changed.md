- An HL7 v2 message is answered `AR` and no longer `AE` when the bridge cannot read its
  routes or its own store, or when the same message is still being stored. A sender that
  repeats after `AR` and sets an `AE` aside for a person now sends these again by itself
  (#3166).
