- The operator API lists the connections, one per readiness indicator,
  with their address, direction, lanes and last check
  (`GET /operator/connections`), answers one with its last six checks, and
  runs a check on demand (`POST /operator/connections/{id}/check` and
  `POST /operator/connections/check`). Every check readiness runs is kept
  too.
