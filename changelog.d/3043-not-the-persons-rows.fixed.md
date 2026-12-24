- An OMOP database no longer gets a row for what did not happen to the person. `etl run`
  wrote an entry about someone else, such as a foetus or a donor, as the patient's own; a
  mean or a total of an interval as one measured value; and an action that was planned,
  cancelled or stopped as performed. `etl fhir` did not read `Observation.focus`, a subject
  that is no patient, or a component whose value is absent. Each is now left out and
  counted in the run report by its reason. Every release up to 0.0.43 wrote such rows, so
  fill your OMOP databases again: the upgrade page of the book says how (#3043).
