- A patient number whose authority has a name and an OID, as most hospital systems send it
  (`123^^^HOSPITAL&2.999.1.1&ISO`), is read by the OID, so the name no longer has to be registered. The same holds
  for the numbers of a merge, a visit, an order and a clinician. A name that is registered for another system is told
  in a warning. Look at the upgrade notes when your terminology server has a `NamingSystem` for such a name (#3658).
