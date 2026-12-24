- `compose.yaml` starts the FHIR facade: the `facade` profile adds the state store with
  its certificate, password and keys, and the header shows a complete configuration.
  The `summary` profile fetches the published FHIR packages the patient summary is
  checked against, each held to its sha256 (#3094).
