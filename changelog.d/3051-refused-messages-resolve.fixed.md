- The failures queue closes the entry of a refused HL7 v2 message by itself once the
  sender sends the same message again and it is taken. A refused message without a message
  number (MSH-10) is in the queue too. An entry of a refused message from before this
  version does not close by itself: dismiss it once the message is in the record (#3051).
