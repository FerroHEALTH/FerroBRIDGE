- `[mappings] shipped` names the mapping sets of FerroBRIDGE a deployment runs, more
  than one at a time and beside its own files. The start and every reload check that
  the CDR serves their templates as shipped. With `[mappings] store_templates` the
  server stores one the CDR lacks over the published openEHR API; `ferrobridge
  mapping templates` writes them to files for the administrator of the CDR. A template
  the CDR holds is never replaced. Until the CDR serves one, only the mappings that
  need it wait: their requests may be repeated, and the log, readiness, the operator
  API and the console name it (#3094).
