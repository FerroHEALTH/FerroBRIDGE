- The vendor mirror is gone: no pinned artefact is published as a release of
  this repository any more, and `scripts/vendor/mirror.sh` and
  `scripts/vendor/profile-packages.sh --mirror-stage` are removed. When a
  pinned URL serves bytes of another sha256, the fetch fails, names the URL
  and both sha256 values, and the pin needs a re-pin.
