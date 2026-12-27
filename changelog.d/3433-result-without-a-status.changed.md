- **`etl run` leaves out a laboratory result that nothing says is final.** A result without
  a status, or with one in words or a code of your own, was written to `MEASUREMENT`, where
  it reads as final. A result now counts by its own status, and where it has none by the
  overall status of its test. A word beside a final status changes nothing. What is left out
  is counted by its reason in the report of the run. Have your system write a status of the
  archetype (Final, Corrected, Amended or Appended). Run the whole ETL once after the
  upgrade, without `--resume` and `--since`, since rows of unchanged compositions stay as
  they are otherwise. A final status is no longer listed among the fields that no mapping
  reads.
