- `etl run` no longer writes a laboratory result that is pending, partial, preliminary,
  cancelled or entered in error as a measurement, nor any result of a report that was entered
  in error. It is left out and counted in the run report
  by its reason, as `etl fhir` does already. Fill your OMOP databases again to take the
  earlier rows out (#3074).
