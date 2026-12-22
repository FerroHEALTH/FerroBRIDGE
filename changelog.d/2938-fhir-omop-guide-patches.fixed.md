- The bridge corrects four defects in the R4 maps of the HL7 FHIR to OMOP
  guide 2.0.0 with zero-context patches, applied only to its build copy.
  Every type concept column the maps leave unwritten gets the guide's EHR
  type concept, race and ethnicity get concept 0, and both vital signs
  maps read the subject (#2938). ObservationV4 selects its categories
  with `intersect` (#2939). medicationV4 no longer writes the reason a
  medicine was taken as its stop reason (#2940). ProcedureV4 writes the end
  of a performed period into `procedure_end_datetime` (#2941).
