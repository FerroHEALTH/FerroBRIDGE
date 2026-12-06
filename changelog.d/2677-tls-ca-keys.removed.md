- `[cdm] tls_ca`, `[cdm] tls_ca_file`, `[state] tls_ca` and
  `[state] tls_ca_file`, with their `FERROBRIDGE__CDM__TLS_CA`,
  `FERROBRIDGE__CDM__TLS_CA_FILE`, `FERROBRIDGE__STATE__TLS_CA` and
  `FERROBRIDGE__STATE__TLS_CA_FILE` variables: name the CA file in the URL's
  `sslrootcert` instead. A configuration that still sets one is refused at
  start as an unknown key.
