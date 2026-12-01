- `etl run` no longer skips a row when the CDR deletes a composition during
  the run. The composition and visit queries are paged by keyset: each page
  after the first runs the query with its `ORDER BY` keys compared to the last
  row's values, bound as `keyset_N` query parameters, in place of an `offset`
  that a deletion shifted. A configured `[etl]` query must now select every
  `ORDER BY` key under an alias and name no parameter starting `keyset_`, and
  a row with no value in an `ORDER BY` key stops the run with an error naming
  the key and the version uid.
