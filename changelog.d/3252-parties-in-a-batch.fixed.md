- An entry of a `batch` Bundle that creates a `Patient`, a `Practitioner`, a
  `PractitionerRole`, a `RelatedPerson` or an `Organization` is processed as the same
  request on its own. It answered `404`, while its read and its update worked. The same
  holds for creating, reading and searching an access directive (`Consent`), and for
  reading and searching a `DocumentReference`, a `List` and an `Endpoint` (#3252).
