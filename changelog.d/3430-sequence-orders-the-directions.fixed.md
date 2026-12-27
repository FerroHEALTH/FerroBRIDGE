- The `Dosage.sequence` of a received prescription is stored as the number of its
  direction (`CLUSTER.therapeutic_direction.v1` `at0057`), where other applications
  look for the order in time. Prescriptions stored by v0.0.44 or earlier hold it as
  the number of the dosage (`CLUSTER.dosage.v2` `at0164`): find them as the
  `INSTRUCTION.medication_order.v3` whose directions have an `at0164` and no
  `at0057`. They go out with the same numbers, except when every number is 1; those
  now say that the order is not stated, and sending the prescription again stores
  it in the right place.
