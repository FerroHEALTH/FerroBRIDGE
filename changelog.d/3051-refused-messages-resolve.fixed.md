- The failures queue closes the entry of a refused HL7 v2 message by itself once the
  sender sends the same message again and it is taken. A refused message without a message
  number (MSH-10) is in the queue too (#3051).
