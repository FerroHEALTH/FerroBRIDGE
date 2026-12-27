- A route of an HL7 v2 source can leave `sending_facility` out, for an analyser that sends
  no facility (MSH-4). The spelling `^^` is refused when you save a source; a source that
  has it keeps working until you change it (#3059).
