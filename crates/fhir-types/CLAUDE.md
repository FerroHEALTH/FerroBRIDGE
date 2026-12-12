# fhir-types

The generated FHIR layer. Every `.rs` file here is produced by
`tools/fhir-codegen` from the vendored FHIR packages and is off-limits
to hand edits; the only hand-maintained files are `Cargo.toml` and this
`CLAUDE.md`. Full discipline: `.claude/rules/codegen.md`.

- To change anything under `src/`, change the emitter or its inputs, then run
  `cargo run -p fhir-codegen -- emit` and commit the regenerated tree.
  `cargo run -p fhir-codegen -- emit --check` is the CI drift check and
  fails on any difference.
- The emission scope is per feature, over one emitted tree. `terminology` is
  the first declared root set (Bundle, CapabilityStatement, CodeSystem,
  ConceptMap, NamingSystem, OperationOutcome, Parameters, Provenance,
  TerminologyCapabilities, ValueSet, and the terminology
  OperationDefinitions); `resources` widens it to every
  concrete `kind: resource` StructureDefinition of the package, in every
  enabled version, and `<version>-resources` widens one version alone (a
  resource-scope item carries `any(feature = "resources", feature =
  "<version>-resources")`). Each carries
  the complete closure of every type its roots reference, per version, and each
  emitted item carries the `cfg` of the narrowest feature that selects it.
  Never trim inside a closure.
- The five version modules are behind `stu3`, `r4`, `r4b`, `r5` and `r6`; the
  default feature set is every version plus `terminology`, which is the
  surface the sibling terminology server consumes. STU3 has no
  `TerminologyCapabilities`, so its terminology root set is the other nine,
  and the terminology ecosystem overlay is not applied to it.
- The operation contracts stay the terminology set.
- `schema::SCHEMAS` is the one element table per version: the XML codec and the
  path model read the same statics, so cardinality, the element path, the type
  codes and `contentReference` are never copied into a second table.
  `TypeSchema::member` resolves a JSON member name (a choice form, a `_`
  sibling) to its element and the type code it selects, and
  `FieldSchema::choices` lists a choice's alternatives, so a consumer walking
  JSON never re-derives the choice matching. Its `primitives` list names each
  primitive's `baseDefinition`, so a consumer walks `code` to `string` without
  a constant of its own.
- `definition::ElementDefinitionRead` is the release-neutral read of
  `ElementDefinition` (#836), implemented per version in `<version>/definition`
  from that version's package: STU3's single `type.profile` and
  `targetProfile` read as lists and its `valueSetUri` or `valueSetReference`
  as the value set's URL, so a validator reads every release through one
  trait and never through a model of its own. It also reads `isModifier` and
  the three facts core extensions carry: a binding's `maxValueSet`, a
  constraint's best-practice flag and a type's `regex` (#859), the last from
  R4's `regex` or STU3's `structuredefinition-regex` extension (#875).
  `definition::StructureDefinitionRead` is the same for the definition around
  the elements (#859): url, version, type, base, kind, `abstract`,
  derivation, the snapshot, and the context, where STU3's `contextType` with
  its list of strings reads in the shape of R4's `type` and `expression`
  entries, each release's codes kept. `definition::ValueSetRead` and
  `definition::CodeSystemRead` (#876) read the composition, the expansion
  and the concepts a binding is decided from, a nested concept or expansion
  entry through the same trait as its parent (`ConceptRead`,
  `ContainsRead`) and a concept property value in its JSON form; STU3's
  `uri` imports read as R4's canonicals.
- `search_parameters::SEARCH_PARAMETERS` is the one search parameter registry
  per version, behind `resources`: a consumer checks a search parameter code,
  type or canonical against it and never keeps its own copy of the
  specification's parameters.
- A string-valued primitive is held to its lexical form on decode: the emitter
  reads the `regex` extension of that version's `<primitive>.value` element,
  writes it anchored behind a `LazyLock` in the version's `primitives` module,
  and a value outside it is `DecodeErrorKind::BadValue` with the element path.
  The forms are XML Schema patterns, so they compile with Unicode mode off and
  match over the value's bytes; with it on, `\S` would exclude every Unicode
  space and refuse the non-breaking spaces the packages publish themselves.
  An element typed with a `FHIRPath` system type (`Resource.id`,
  `Extension.url`) keeps the form of the FHIR type its own
  `structuredefinition-fhir-type` extension names, which differs per package.
  Two ids follow the published definitions over that extension: `Element.id`
  and its copies take `string`, and `Resource.id` and its copies take `id` in
  every version (R4 resource-definitions.html#Resource.id), where 4.0.1 and
  6.0.0-snapshot1 state `string`.
  A primitive carried as a JSON number or a boolean keeps its scalar parse.
  STU3 states a primitive value's type in its `_code` JSON-type extension and
  its form in `structuredefinition-regex`; the emitter reads both.
  Each string primitive's form is public as `<Primitive>::check(text)`,
  answering a `codec::LexicalError`, and each version's
  `primitives::check_value(code, value)` decodes a JSON value as the
  primitive a type code names, so a consumer never decodes a probe resource
  to check a value before writing it.
- A repeating element whose `min` is above 0 is refused when absent
  (`MissingProperty`) or short (`WrongCardinality`) at its own path, and an
  empty array (`Empty`) at its own path too (json.html §2.6.2: arrays are
  never empty). A `Path::lenient` reader keeps the items it finds.
- `codec::Value` converts to `serde_json::Value` only when every number comes
  back in the text the document carried, and otherwise reports a
  `ValueConversionError` with the element path; `Value::from_serde_json` is the
  infallible other direction for the HTTP edge and for fixtures. The lexical
  `Value` stays the crate's own document model, and nothing here depends on the
  dependant's `serde_json` feature set.
- `Resource`-typed elements (`Bundle.entry.resource`, `contained`) hold the
  `Resource` enum over the root set plus `UnknownResource`, which keeps any
  other resource's JSON body so a Bundle round-trips.
- `doctest = false` is deliberate: generated doc text is not a curated
  example set. The crate-level `#![allow]` list in the generated `lib.rs`
  names the pedantic lints the specification's own text and shapes trip.
- The crate is MIT OR Apache-2.0, one of the open library crates (owner
  decision 2026-12-12); the emitter writes that SPDX tag into every generated
  file, and `scripts/checks/versions.sh` holds it.
- The move the crate arrived by is finished: the generator, the feature table,
  the element table and the `serde_json::Value` conversion all landed. What the
  crate does next is whatever the tracker files for it.
