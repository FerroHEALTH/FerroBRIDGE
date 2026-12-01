- The incremental OMOP load no longer rebuilds every derived table and reads
  every visit on each pass. It keeps the visits across passes and reads again
  only those of the EHRs a pass touched, with the visit query narrowed to
  them, retires only their visits, and derives the observation period and the
  eras for their persons alone, over a schema of views created and dropped in
  one transaction; a pass that touches no person reads and derives nothing.
  `omop-cdm` adds `derived::persons`, `CdmWriter::persons_of` and the
  `VisitScope` argument of `retire_visits`.
