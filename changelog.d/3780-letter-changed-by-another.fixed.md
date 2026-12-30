- **A letter that replaces what somebody else changed says so.** A new version of a letter (MDM, the same TXA-12) took the
  place of a change that another application had made in the record, and nobody heard of it. The sender gets a warning at
  TXA-12 now, and the failures queue lists it as `changed-document-replaced` with the version that held the change. A
  letter that nobody changed goes on without a word. **To do:** stop every older replica before you start this release, since
  one of 0.0.49 cannot read what this release remembers of a letter and answers its next version with `AR`
  ([the steps](https://ferrobridge.eu/docs/operate/upgrades.html#stop-every-older-replica-0050)) (#3780).
