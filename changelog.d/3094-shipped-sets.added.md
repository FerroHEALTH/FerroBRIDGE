- `[mappings] shipped` names the mapping sets of FerroBRIDGE a deployment runs, more
  than one at a time and beside its own files. At the start the server puts the
  templates of those sets into the CDR over the published openEHR API when the CDR
  lacks them. It never replaces a template: when the CDR holds another one under the
  same id, no lane runs, readiness answers 503 with `shipped_templates` down, and the
  log names the template and what to do (#3094).
