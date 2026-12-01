- An incremental `etl run --since` no longer reads every unchanged
  composition from the CDR: it sweeps for no deletions, and the run report
  says so (`deletions.mode`, `skipped_incremental`). A full run asks the CDR
  one AQL query per batch of up to 100 compositions which of them it still
  holds, selecting only their ids, and reads only the ones it does not
  answer, which a deletion answers `204` with no body. A composition the
  query misses and the CDR still holds is listed as extant but unqueried
  (`deletions.extant_unqueried`) and never removed.
