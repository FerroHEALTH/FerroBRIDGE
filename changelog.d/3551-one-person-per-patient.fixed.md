- One patient is stored as one person, whatever creates arrive. Two creates of one patient at the same moment, at one
  replica or at several, and a create that was sent again because its answer was lost, stored two persons on one
  health record. The second one now stores nobody: it is a `409` that names the `Patient`, or a `200` with the one that
  exists when it carries an `If-None-Exist` that finds them (#3551).
- A create that the CDR gave no answer to is looked for before the next create of that patient is stored, by the search
  by `identifier` of `[facade.party_search]`. Without that search the failures queue asks a person, as
  `a-create-got-no-answer` (#3551).
- A create goes on to its end when the client hangs up, so a patient is not left without the record of who they are
  (#3551).
- A patient who was deleted can be stored again. The create stored the person and then failed with a `500` (#3551).
