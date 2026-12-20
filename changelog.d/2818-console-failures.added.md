- The console's Failures page lists the failures queue by tab (open,
  resolved and dismissed, each with its count), filters it by lane and open
  state, and retries, assigns or dismisses the selected failures with a
  notice of how many the bridge reached. A failure's page shows why it
  failed and what to do, where it failed, the record by id only, the
  diagnostic, the similar open failures, its history and a note; Retry,
  Assign and Dismiss act on it. Every action reaches the bridge, which
  records it in its audit trail.
