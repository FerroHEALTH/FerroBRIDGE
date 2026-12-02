- A `POST` entry of a FHIR transaction Bundle ignores the resource `id` and
  `meta.versionId`, as FHIR R4 requires (http.html §3.1.0.11.2: the id "is
  ignored; the server generates an id"): it always creates, and a re-sent
  transaction no longer answers `200 OK` as a replay or revises a composition
  an earlier delivery produced. An entry's `request.ifNoneExist` is the
  conditional create of §3.1.0.8.1: one match creates nothing for that entry
  and answers `200 OK` with the found resource as `location`, several refuse
  the Bundle with `412`. An HL7 v2 message is still recognised when it is
  delivered again.
