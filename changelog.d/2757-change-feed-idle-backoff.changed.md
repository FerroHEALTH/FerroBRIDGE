- The change-feed follower reads a quiet feed less often: each read that finds
  nothing doubles the wait from `[change_feed] poll_interval` up to the new
  `max_poll_interval` (30 s by default), and the first read that finds an
  event sets it back to `poll_interval`. An idle bridge no longer reads both
  outboxes of the reference CDR every second (#2757).
