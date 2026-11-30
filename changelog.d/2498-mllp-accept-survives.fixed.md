- The MLLP listener survives a failed accept: an aborted, refused or reset
  connection is skipped, and any other failure, such as the process reaching
  its file-descriptor limit, is logged and the listener accepts again after a
  one-second pause, where one such failure used to stop the bridge. The new
  `[hl7v2] max_connections` (default `256`) bounds the open MLLP connections
  across the TLS and the plain listener; a connection holds its place from
  before its TLS handshake, and one accepted past the limit is closed
  unanswered. In `ferrobridge-hl7v2` 0.45.0, `serve_with` and `serve_tls`
  take the connection semaphore and the `serve` functions return `()`.
