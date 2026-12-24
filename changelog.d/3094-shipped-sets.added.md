- `[mappings] shipped` names the mapping sets of FerroBRIDGE a deployment runs, more
  than one at a time and beside its own files. At the start the server puts the
  templates of those sets into the CDR over the published openEHR API when the CDR
  lacks them. It never replaces a template the CDR holds: one that differs stops the
  start and is named (#3094).
