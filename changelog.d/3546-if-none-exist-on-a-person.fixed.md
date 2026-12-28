- A create of a patient, a professional or an organisation with `If-None-Exist` now looks for the person first, alone
  and in a `batch`. One match answers `200` with the one that exists and several answer `412`. A match that the CDR does
  not let the caller see answers `403`, and nobody is stored a second time. The header was ignored without a word.
  It takes an `identifier` or an `_id`, and no `name`, since a name does not tell one person from another. It needs
  `[facade.party_search]` for the type, and is refused without (#3546).
  This is a known problem of v0.0.45, solved.
