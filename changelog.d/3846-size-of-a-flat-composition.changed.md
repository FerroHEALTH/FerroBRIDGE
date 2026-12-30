- **`$tofhir` takes a FLAT composition of at most 250,000 nodes,** the empty places below an index included, and a key of at most 128
  segments. A larger one is refused with `400` and the issue code `too-costly`.
