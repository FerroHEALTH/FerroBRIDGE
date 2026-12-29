- `Patient` over FHIR works beside FerroEHR 6.0.0-rc19. That release adds terminology bindings to
  its patient definition, and the bridge took it for another template and answered `503`. A
  template in the CDR now counts as the shipped one when its definition, its rules and the
  meaning of its codes are the same. When they differ, the log and
  `GET /operator/templates` name the first difference. This concerned sites with `annex-x`
  and `[cdr] demographic` on.
