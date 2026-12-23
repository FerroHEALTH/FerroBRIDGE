- `etl run` and `etl fhir` no longer write concept 0 for a record that is older than
  the vocabulary's entry for its concept. The gender of a person born before 1970
  was lost on `etl fhir`, and so was the concept of an event dated before the
  vocabulary recorded the concept or its mapping, on both routes. A retired source
  code follows a "Maps to" that still holds. The run report counts the codes that
  got no standard concept, by the reason and the vocabulary. `etl run` has had
  this fault since v0.0.4. Load a database again to repair its rows (#3016).
