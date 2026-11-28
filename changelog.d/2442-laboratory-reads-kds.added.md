- `eehrxf` 0.52.1: `Mapping::reading` lets a mapping also read compositions
  of a template that its project's template specialises
  (`Project::parents`). With it, the laboratory project sends laboratory
  reports that a CDR holds under the unmodified `KDS_Laborbericht`, as it
  sends reports of `ferrobridge_laborbericht.v1.0.0`. A received report is
  still written under the project's own template.
- `fhirconnect` 0.16.1: `resolve::compile::compile_for_parent` compiles a
  context against a template that the template the context names
  specialises. The program is bound to that parent template.
- `ferrobridge-hl7v2` 0.41.1 requires `fhirconnect` 0.16.1.
