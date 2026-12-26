- **A vaccination dated after its own message, or before the birth of the patient, is refused.** It is
  answered `AE` at RXA-3 and nothing of the message is stored, and so is a letter whose activity
  (TXA-4) is dated after its message. A year or a month alone counts too, for a result (OBX-14)
  as well. Clocks may differ by 15 minutes, for a result too, which was refused from the first second
  on. A date alone may differ by one day, since a message can name its time in UTC and a dose its
  local date. Earlier versions stored such a date as given, and a schedule counts that dose, so look
  for vaccinations dated in the future (#3385)
- A list of undated vaccinations that comes again gives one warning that names each RXA-3, and no
  longer one for each (#3385)
