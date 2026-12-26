<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

# Provenance: the laboratory report template for HL7 v2

`ferrobridge_laboratory_report.opt` is FerroBRIDGE's operational template for a
laboratory report that came in over HL7 v2, in OPT 1.4 and English. The mappings
of `crates/eehrxf/mappings/hl7v2-laboratory/` write compositions of it, so a CDR
needs it before the first result.

- Written by: `cargo run -p hl7v2-templates`, from the definition in
  `tools/hl7v2-templates/src/laboratory.rs`. Never edit it by hand: a test
  fails when it differs from its definition.
- Adapted from: six published archetypes of the international openEHR Clinical
  Knowledge Manager, © openEHR Foundation, vendored unchanged under
  `crates/eehrxf/templates/ckm/hl7v2-xml/` with their revisions and
  sources in its `PROVENANCE.md`.
- Changed: the archetypes are placed in one another's slots, the classes of a
  result's value and of a method are named where the archetype leaves them open,
  a name, a type or a flag may be a coded text as well as a text,
  the value of a result has a copy named "Analyte result (one of several)" and its
  comment one named "Reference range", and only the English terms are kept. No node, code or meaning is changed.
- Licence: Creative Commons Attribution-ShareAlike 4.0 International, the
  licence of the archetypes; its text is `LICENSE` beside this file. The mapping
  files are FerroBRIDGE's own work under MIT or Apache-2.0.
