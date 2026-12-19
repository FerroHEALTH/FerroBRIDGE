- `POST /operator/etl/runs` starts the `etl run` job in the server's
  process, one run at a time (`409` while one goes on, and across replicas
  with `[state]`), and `POST /operator/etl/runs/{run_id}/retry` starts a
  run that maps again only the compositions that run refused. `GET
  /operator/etl/runs/{run_id}/report` serves a run's document as a file,
  and a retry names the run it `retries`.
