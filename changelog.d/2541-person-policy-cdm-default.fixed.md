- `[cdm] person_policy` defaults to `existing`, the OMOP CDM v5.4 convention
  for a person with no year of birth ("all the person's data should be
  dropped from the CDM instance", `person.year_of_birth`): a composition
  whose EHR has no `PERSON` row is refused and counted in the run report.
  `create_on_first_sight`, which writes a placeholder `PERSON` row with
  `year_of_birth` 0, stays as an opt-in departure from the convention; set it
  in `[cdm]` to keep the earlier behaviour.
