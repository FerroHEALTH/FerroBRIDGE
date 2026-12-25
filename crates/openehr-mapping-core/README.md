<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# openehr-mapping-core

The shared foundation of the FerroBRIDGE mapping languages. FHIRconnect and
OMOCL are two languages over one header, so this crate models the header once
and both language crates build on it:

- **The header:** `grammar` (the language and its version), `type`,
  `metadata.name`, `metadata.version`, and `spec` with
  `spec.openEhrConfig.archetype`. Each identifier is its own type, and
  everything a language adds under `spec` stays an opaque positioned node.
- **The YAML loader:** one file into a header plus a value tree where every
  node carries its line and column, with anchors, aliases and merge keys
  resolved. A duplicate key, an alias with no anchor, and a tab used for
  indentation are refusals, never silent repairs.
- **The merge:** an update of a record keeps what its sender was never shown, from
  the standing version, the one shown and the one sent.
- **The registry:** loaded files indexed by mapping name and by archetype id. A
  second file declaring a name already loaded is refused naming both files.
- **The diagnostic:** file, position, mapping name, model path, severity, code
  and message, rendered as `file:line:col: severity[code]: message (name)`.
- **The path model:** an openEHR RM path parsed by `openehr-rm`, plus the `../`
  parent step and the `$name` variables the mapping languages add. Resolution
  against an anchor refuses a step above its root, and a resolved path carries
  no `..`.

Part of [FerroBRIDGE](https://ferrobridge.eu), a pure-Rust bridge between
openEHR and two interoperability targets: HL7 FHIR through the FHIRconnect
specification, and the OMOP Common Data Model through the OMOCL specification.

The crate is on FerroBRIDGE's crate line, the version line `fhir-types`
carries, and builds on the `openehr-*` 0.0.86 crates. Take the same
`openehr-*` release in your own manifest: Cargo treats every `0.0.x` release
as incompatible with the next, so a different one gives you a second copy of
the openEHR types this crate takes and returns.

openEHR is a registered trademark of the openEHR Foundation. This crate is not
endorsed by the openEHR Foundation.

## Requiring the crate

The crate follows Cargo's SemVer rules: a compatible change moves the patch,
and a breaking change moves the minor while the crate is 0.x. Require it with a
caret range on its line, so one release serves every crate in your build that
uses it:

```toml
[dependencies]
openehr-mapping-core = "0.16"
```

Name a patch (`"0.16.N"`) when you need the first release that carries what
you use; the range is the same caret range.

## Licence

Licensed under either of the Apache License, Version 2.0 (`LICENSE-APACHE`)
or the MIT License (`LICENSE-MIT`), at your option, from version 0.13.1 on;
earlier versions keep the Business Source License 1.1 they were published
under. A contribution to this crate is licensed under the same terms.
