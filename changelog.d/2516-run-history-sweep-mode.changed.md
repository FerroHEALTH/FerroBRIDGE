- The operator API's ETL run document carries the deletion sweep's mode
  (`deletions.mode`: `swept` or `skipped_incremental`) and the compositions
  the existence query missed while the CDR still holds them
  (`deletions.extant_unqueried`), and the console's run report draws both
  beside the deletion counts.
