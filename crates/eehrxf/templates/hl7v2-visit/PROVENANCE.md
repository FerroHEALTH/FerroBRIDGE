<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

# Provenance: the visit template for HL7 v2

`ferrobridge_visit.opt` is FerroBRIDGE's operational template for a visit that
HL7 v2 messages tell of, in OPT 1.4 and English. The mappings of
`crates/eehrxf/mappings/hl7v2-visit/` write compositions of it, so a CDR needs
it before the first visit.

- Written by: `cargo run -p hl7v2-templates`, from the definition in
  `tools/hl7v2-templates/src/visit.rs`. Never edit it by hand: a test fails
  when it differs from its definition.
- Adapted from: three published archetypes of the international openEHR Clinical
  Knowledge Manager, © openEHR Foundation, vendored unchanged under
  `crates/eehrxf/templates/ckm/hl7v2-xml/` with their revisions and sources in
  its `PROVENANCE.md`.
- Changed: the reason for the encounter and the death are placed in the open content of the
  encounter, and only the English terms are kept. No node, code or meaning is
  changed.
- Licence: Creative Commons Attribution-ShareAlike 4.0 International. The encounter
  and the death archetypes are under it, and the reason for the encounter under 3.0, whose section
  4(b) admits an adaptation under a later version. The text is `LICENSE` beside this
  file. The mapping files are FerroBRIDGE's own work under MIT or Apache-2.0.
