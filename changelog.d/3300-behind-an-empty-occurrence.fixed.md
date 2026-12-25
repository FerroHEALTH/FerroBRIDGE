- Of an element that repeats, the occurrences behind one without a value (a null flavour) go out over FHIR
  too. They were left out, and named as not read. Where FHIR has room for one value, the last one goes out
  and a warning says so, as for any element that repeats. A mapping of your own that reads two parts of one
  repeating cluster needs one row over the cluster above them, or the parts of two clusters can meet (#3300).
- An element that is recorded as not known, and that no mapping gives out, is named among what was not
  read. It was left out without a word (#3300).
