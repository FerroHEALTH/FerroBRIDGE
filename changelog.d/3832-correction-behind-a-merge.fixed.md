- A later registration is no longer taken as the correction of a refused one when a merge that ends
  the patient number came between them and the given name or the birth date differs, or the refused
  one left one of the two out: the number can be somebody else's by then, such as a twin's. The entry
  in the failures queue stays open for an operator. A correction is still applied by itself when both
  messages state EVN-2 and that of the correction is earlier.
- After an operator dismissed the question whose a patient number is, a registration without a given
  name or a birth date is asked about, also one that comes later, until one that states both is
  applied (#3832).
