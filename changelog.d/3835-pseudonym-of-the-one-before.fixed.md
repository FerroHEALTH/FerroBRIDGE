- With `[identity_source.cache]`, a message of the patient who has a number now no longer goes to the record of the one
  before when the patient index itself gave the number on and its announcement (ITI-93) is late or lost. The bridge keeps
  beside each pseudonym whom the index named for the number, and asks for the pseudonym again (ITI-83) when the index
  names somebody else. For a message whose patient has no given name or no birth date, it asks for a kept pseudonym once
  more before it stores anything. A patient counts as confirmed
  after two messages with the same answers, so the second message about a number is asked about as well. A merge that the
  index did not confirm empties the cache too, since the index can have applied it. One message can still go to the
  record of the other patient when the number is given on between the two answers about it. A FHIR write that names its
  patient by a number alone can still go to the record of the one before, and a read by the number can show it, for at
  most `max_age`, 5 minutes by default (#3835).
