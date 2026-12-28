- A patient number whose authority has a name and an OID, as most hospital systems send it
  (`123^^^HOSPITAL&2.999.1.1&ISO`), is read by the OID, so the name no longer has to be registered. The same holds
  for the numbers of a merge, a visit, an order and a clinician. An OID whose type is not `ISO` is told in a warning.
  **Before you upgrade, read the upgrade notes when your terminology server has a `NamingSystem` for such a name:**
  without the OID in it, the messages of that sender are answered `AR` and wait (#3658).
