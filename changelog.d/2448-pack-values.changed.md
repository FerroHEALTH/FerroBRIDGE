- `scripts/terminology/pack-values.sh <package> <out>` packs any value
  package under `terminology/` into a FHIR package, with its CodeSystems,
  ValueSets and ConceptMaps, and replaces `pack-hl7v2-values.sh`. Pack the
  HL7 v2 value maps with `pack-values.sh hl7v2-values` and the Nedap Ons
  gender maps with `pack-values.sh nedap-ons-values`.
