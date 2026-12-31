- A FHIR write that names its patient by a number alone goes to the record of the patient who has the number now. With
  `[identity_source.cache]` it could go to the record of the patient before, for at most `max_age`, when the index gave
  the number to somebody else and its announcement was late or lost. The bridge now asks the index who has the number
  before each such write (one ITI-78 query) and refuses the write with `503` when the index does not answer, and with
  `409` when the number has two active patients. Reads and searches use what is kept, as before (#3865).
