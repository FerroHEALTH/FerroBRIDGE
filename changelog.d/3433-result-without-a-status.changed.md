- **`etl run` leaves out a laboratory result that does not say it is final.** A result
  without a status, or with one in words or a code of your own, was written to `MEASUREMENT`,
  where it reads as final. It is now counted by its reason in the report of the run. Have your
  system write the status of the archetype (Final, Corrected, Amended or Appended), and run
  the ETL again. A final status is no longer listed among the fields that no mapping reads.
