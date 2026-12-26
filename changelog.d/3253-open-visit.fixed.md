- A visit that has not ended goes out as `in-progress`. Over FHIR every `Encounter` of the set `annex-x`
  was `finished`, so a patient who was still in hospital read as discharged, and an open visit could not be
  written. The end of the visit decides now, as for a visit from an ADT message. A visit sent as `finished`
  without a `period.end` is refused with `422`, since the record would say that it goes on. A record with no
  end and no class, such as a vaccination in the same template or a visit an earlier release stored, is
  `unknown`. **To check:** every release from v0.0.30 to v0.0.43 that serves the set `annex-x`. Ask again
  for each `Encounter` without a `period.end` (#3253).
