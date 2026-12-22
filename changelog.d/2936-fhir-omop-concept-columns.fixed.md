- The FHIR to OMOP guide's Measurement, Observation, vital signs, blood
  pressure and medication maps write every `*_concept_id` through
  `translate`, so the OHDSI vocabulary answers it, through a zero-context
  patch. The vital signs and blood pressure maps write the measured concept
  into `measurement_concept_id` and the EHR type concept 32817 into
  `measurement_type_concept_id` (#2937), and ImmunizationMapV4 copies the
  lot number into `lot_number` (#2953).
