- **Still open: a death the record calls unknown reads as a living patient.** This concerns a site
  that set `[cdr] demographic = true`, which is off by default. A `Patient` whose record in the CDR
  says that a death is unknown is given without `deceased[x]`, which most systems take for a living
  person, and no answer says so. Read it in the CDR (#3501).
