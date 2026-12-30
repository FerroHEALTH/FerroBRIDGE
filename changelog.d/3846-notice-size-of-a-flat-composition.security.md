- **A small FLAT composition sent to `$tofhir` could stop the server** (GHSA-p7qw-65m4-2vf3, medium, 0.0.3 to 0.0.49).
  Repaired in 0.0.50, which refuses a FLAT composition of more than 250,000 nodes, or with a key of more than 128 segments (#3846).
