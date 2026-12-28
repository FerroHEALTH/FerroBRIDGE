- **`etl run` leaves out every result of a laboratory test that was cancelled.** A result that
  said itself that it was final still wrote a row to `MEASUREMENT`, although its test was
  cancelled (Overall test status). It is counted in the report of the run as "the laboratory
  test was cancelled". Run the whole ETL once after the upgrade, without `--resume` and
  `--since`, since rows of unchanged compositions stay as they are otherwise.
