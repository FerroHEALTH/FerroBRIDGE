<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

# Provenance: the vaccination template for HL7 v2

`ferrobridge_vaccination.opt` is FerroBRIDGE's operational template for a
vaccination that came in over HL7 v2, in OPT 1.4 and English. The mappings of
`crates/eehrxf/mappings/hl7v2-vaccination/` write compositions of it, so a CDR needs
it before the first vaccination.

- Written by: `cargo run -p hl7v2-templates`, from the definition in
  `tools/hl7v2-templates/src/vaccination.rs`. Never edit it by hand: a test fails
  when it differs from its definition.
- Adapted from: four published archetypes of the international openEHR Clinical
  Knowledge Manager, © openEHR Foundation, vendored unchanged under
  `crates/eehrxf/templates/ckm/hl7v2-xml/` with their revisions and sources in
  its `PROVENANCE.md`.
- Changed: the action is the one entry of the report, the medication and dosage
  clusters are placed in its slots, the vaccine, the comment, the reason, the
  indication, the route and the body site may also be coded
  (`DV_CODED_TEXT`), and only the English terms are kept. No node, code or meaning is changed.
- Licence: Creative Commons Attribution-ShareAlike 4.0 International, the licence
  of the archetypes; its text is `LICENSE` beside this file. The mapping files are
  FerroBRIDGE's own work under MIT or Apache-2.0.
