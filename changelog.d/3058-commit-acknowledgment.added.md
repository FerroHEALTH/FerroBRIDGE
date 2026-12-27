- An HL7 v2 sender that asks for a commit acknowledgment (MSH-15) gets `CA`, `CE` or `CR`,
  and one that asks for no answer gets none. A sender that fills neither MSH-15 nor MSH-16
  is answered as before (#3058).
