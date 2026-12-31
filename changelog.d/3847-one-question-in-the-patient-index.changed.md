- Whether two persons under one patient number are one patient is asked once, in FerroPIX, when it is v0.0.79 or later.
  The bridge sends it the whole registration and asks no operator of its own. The failures queue says that the entry waits
  for the answer in FerroPIX, under "Same patient?", and "One patient" is not accepted for it. Until it is answered, a
  message with another given name or another birth date than the patient who has the number is not stored, and a merge
  and a death wait. With an older FerroPIX or another patient index an operator of the bridge is asked as before. A result
  without a given name or a birth date is still compared with nobody. Upgrade FerroBRIDGE first, then FerroPIX (#3847).
- Initials with any mark between them, such as "J/M", count as the names they begin (#3847).
