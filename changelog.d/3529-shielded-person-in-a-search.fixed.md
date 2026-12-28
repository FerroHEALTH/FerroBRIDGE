- A search for persons no longer ends when the CDR refuses the caller one of the persons that match. The search gives
  the others, and one warning that this is not all there is, so that nobody registers the shielded person a second
  time. When it has nobody to give at all, it is a `403` that says the same, since a program would take an empty answer
  for "not known here". Neither says who it is. This holds where the bridge calls the CDR on behalf of the caller. A
  refusal of the bridge's own credential still fails the search (#3529).
  This is a known problem of v0.0.45, solved.
