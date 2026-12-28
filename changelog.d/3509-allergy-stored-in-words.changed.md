- An allergy of an HL7 v2 message that is stored for its severity or reaction, while its allergen is in words or in a
  code the terminology server does not know, is now told to the sender and listed in the failures queue as
  `allergy-stored-in-words`. The words can say "no known allergies". There is one entry for each sender and allergen,
  and dismissing it settles those words for every later patient. So dismiss it only when the words name an allergen,
  and leave it open when they say that there is none (#3509).
- An allergen that is nothing but words, `^Penicillin` in an HL7 v2 message or a `coding` with a `display` alone over
  FHIR, is stored as those words. It was refused, and an HL7 v2 message was stored without that allergy (#3509).
