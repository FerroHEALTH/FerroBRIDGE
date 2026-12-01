- The FHIR facade's create (`POST [base]/{type}`, and a `POST` entry of a
  `batch`) ignores the body's `id`, `meta.versionId` and `meta.lastUpdated`,
  as FHIR R4 requires ("If an id is provided, the server SHALL ignore it",
  http.html §3.1.0.8). Every create commits a new composition and answers
  `201 Created`; a re-sent create no longer answers `200 OK` as a replay or
  revises the composition an earlier create produced. A client that must not
  duplicate a record sends `If-None-Exist` (§3.1.0.8.1); a change to a
  resource the facade holds is an update, `PUT [base]/{type}/{id}`.
