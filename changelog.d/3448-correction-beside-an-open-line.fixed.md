- **A correction without its value is refused, also beside a line that is not verified.** A
  laboratory that sent OBX-11 `C` and `R` for one result, both with an empty OBX-5, was answered
  `AA` and told that the result is stored without a value, while the old value still stood. The
  message is now `AE` under `result-value-left-out`. A final result without a value that is passed
  over, because a newer message set the result, is no longer said to be stored.
