- `GET /operator/mappings/{path}` serves each file under the media type of
  its root and extension. A FHIR Mapping Language map is
  `text/fhir-mapping; charset=utf-8` (FHIR R5 mapping-language.html), a
  logical model is `application/json`, and a FHIRconnect or OMOCL file stays
  `application/yaml`; before this, every file was served as
  `application/yaml`. The operator console asks for and sends the same type
  for each file.
