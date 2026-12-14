- The HL7 v2 inverse mapping writes back the v2 code of a reverse
  `$translate` match only when the match carries a coding in the v2 table
  it asked for: `match.concept`, the translation outcome R4 names, or
  `sourceConcept` where the server states the match as the map states it.
  Against FerroTERM 0.4.9 and later it wrote the FHIR code back unchanged
  (`mobile` in place of `PRS`); a match that hands back only the sent code
  is now counted as untranslated.
