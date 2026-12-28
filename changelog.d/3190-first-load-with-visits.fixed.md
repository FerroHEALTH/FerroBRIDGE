- **A first `etl run` with visits no longer breaks off.** With `[etl.visits]` and `[cdm]
  person_policy = "existing"`, the run into an empty CDM stopped at the first visit, since no
  person was written yet, and so did every run after it. The visits now follow the person. A
  composition that is read before the one that writes its person is read again in the same run
  and no longer refused. A visit whose person has no source is not written: the report of the
  run lists it.
