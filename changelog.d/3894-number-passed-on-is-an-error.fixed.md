- An HL7 v2 message that changes a visit or a report whose patient number is another patient's now is
  answered `AE`, so the sender goes on with its other messages. It was answered `AR` with the words that
  two patients were separated, also when nobody was. Nothing of it is stored, as before, and the failures
  queue lists it as `number-of-another-patient-now`. The bridge keeps no copy of the message: the sender
  sends it again when it is to be stored, and the console asks for that before the entry is closed. A letter, and a message
  with nothing but such vaccinations, is still answered `AR`.
