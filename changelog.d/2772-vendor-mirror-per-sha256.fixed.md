- A fresh fetch of a pinned artefact that its publisher rebuilt in place
  reads the pinned bytes from a mirror release of their own, tagged
  `vendor-mirror-<sha256>`, so a re-pin adds a release and never changes
  one while the repository keeps its releases immutable. The three
  re-pinned MyHealth@EU builds and the four pinned FHIR R4 pages are
  mirrored, and CI holds every mirror a provenance file names to its
  sha256.
