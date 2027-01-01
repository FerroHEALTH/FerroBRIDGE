<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Architecture

FerroBRIDGE is a standalone bridge between openEHR and two interoperability
targets: HL7 FHIR, driven by the FHIRconnect specification, and the OMOP Common
Data Model, driven by the OMOCL specification. It runs beside an openEHR CDR
that it reaches only over the openEHR ITS-REST API. This document is the design
of record. It is the output of three research passes over the primary sources,
on 2026-09-03, 2026-09-05 and 2026-09-12, whose full reports are recorded on
issue #1. Every decision below names its ground. Where a specification is
silent, the decision is labelled as FerroBRIDGE's own. Where a specification
contradicts itself or another specification, the contradiction is named and
carried as an `upstream-report` issue.

The third pass re-read every pin and both sibling servers a week after the
second, and changed seven things:

1. **The FHIR model move has not started, and its premise moved.** The
   sibling terminology server still generates and publishes `fhir-types`; the
   crate went from 0.1.43 to 0.1.97 in the week, has no cargo features, keeps
   a lexical-precision `Value` of its own instead of `serde_json::Value`, and
   its element table is an XML-codec input without cardinality. The decision
   to move stands; its scope is restated in section 4.1 and section 10, and
   the crate line floor is re-baselined.
2. **FHIRconnect has a REST API.** The REST API chapter (specification pull
   request #93, merged 2026-10-06) defines `$tofhir` and `$toopenehr` as FHIR
   operations, and the reference engine implements it (openFHIR 3.0.0,
   2026-09-04). FerroBRIDGE adopts it as its engine surface beside the facade
   (section 4.7), at the pinned specification commit.
3. **The identity recommendation is changing upstream.** Pull request #94
   replaces "a hash of the Composition UID and the Entry Path" with
   `LOCATABLE.uid` of the entries. Section 9 takes the entry `uid` first and
   keeps the hash as the fallback.
4. **The reference engine moved under the design.** openFHIR 3.0.0 rewrote
   condition evaluation (plural keys, OR semantics across target attributes),
   preserves time-zone offsets, always emits `Provenance`, reports partial
   results as `OperationOutcome` warnings, and invents two extension URLs for
   `DV_PROPORTION`. Section 4.4 records what FerroBRIDGE takes and what it
   refuses.
5. **The CDR's own FHIR connector is retiring into this project.** The
   reference CDR decided (its issue #3080) to remove its in-tree FHIR
   connector once FerroBRIDGE ships its first round trip. Section 12 is the
   carry-over register: every decided behaviour, test invariant and known
   defect of that connector, with a disposition, so nothing is lost silently
   and nothing wrong is copied.
6. **The profile targets have a name.** The EHDS regulation fixes six
   priority categories; the HL7 Europe implementation guides are the current
   proxy for their exchange format, all on FHIR R4, and the FHIRconnect
   library already carries one EEHRxF context. Section 4.8 sets the planned
   targets and their order; the reference CDR's decision to author no profile
   mapping (its issue #3206) is inherited here, where the mappings belong.
7. **The pins moved where the crates did.** The `openehr-*` crates are at
   0.0.130 (0.0.65 to 0.0.67 changed only the copyright holder in every
   source header; 0.0.68 split the Simplified Data Template engines out of
   `openehr-its` into `openehr-sdt`, 0.0.69 is the first lockstep publish
   of the nine, 0.0.71 adds the `rest` and `rest-client` features to
   `openehr-its`, and 0.0.72 gives that client the commit headers, the `4xx`
   error bodies and `SecretString` credentials; 0.0.87 is the line the
   federation gateway pinned when `fhirconnect` first published on it, and
   0.0.89 adds the `openehr-sdt` party builder, the caller's `rm_version`
   and the BASE 1.3.0 archetype id grammar; 0.0.90 is the line
   `ferrohealth-smart` 0.3.1 pins; 0.0.99 adds `FromStr` for `ArchetypeHrid`,
   `TerminologyId::new`, the named `openehr-term` change-type and lifecycle
   concepts, and the FLAT builder's `|raw` on the root attributes and the
   `_` families; 0.0.100 reads the ADL 1.4 term constraints of an
   archetype read in the ADL 1.4 dialect in the ADL 2 builder; 0.0.109 is the
   line `fhirconnect` 0.1.207 published on, 0.0.116 the newest on crates.io
   on 2026-11-02, and 0.0.128 tells same-archetype siblings of an ADL 2
   template apart by their fixed name, and 0.0.129 flattens an ADL 1.4
   specialised child once and writes the ADL 1.4 term constraints of an OPT2
   in their ADL 2 form, and 0.0.130 leaves `/context` out of the Web
   Template of a COMPOSITION whose OPT 1.4 prohibits its `context`); the specification corpora did not move (every pinned commit is
   still the head of its default branch); OMOP CDM v5.5.0 shipped and stays
   tracked, never assumed; Eos, the OMOCL reference engine, has had no commit
   since 2026-03-09.

Sections 2, 4, 6, 9, 10, 12, 13, 14 and 15 carry the changes.

## 0. The picture

The bridge is one process beside a CDR. Everything it reads or writes crosses
one of five edges, and no clinical data rests inside it.

```mermaid
flowchart LR
    subgraph clients["Callers"]
        FC["FHIR R4 client"]
        FF["External FHIR facade or harness"]
        OP["Operator: etl run, cdm init, vocab load"]
    end
    subgraph bridge["FerroBRIDGE, one binary"]
        FAC["FHIR facade<br/>create, read, update, transaction, $validate, metadata"]
        OPS["FHIRconnect operations<br/>$tofhir, $toopenehr"]
        ENG_F["fhirconnect engine<br/>one program per profile and template"]
        ENG_O["omocl engine<br/>record graph per composition"]
        CORE["openehr-mapping-core<br/>header, loader, registry, paths, Web Template index"]
        ID["Identity map (state store)<br/>FHIR ids, EHR ids, source ids"]
        ETL["ETL runner<br/>AQL stream, COPY, watermark"]
    end
    subgraph outside["Configured deployments, never compile-time dependencies"]
        CDR["openEHR CDR<br/>ITS-REST 1.1.0, canonical JSON"]
        TERM["FHIR terminology server<br/>$lookup, $translate, $validate-code"]
        CDM["OMOP CDM v5.4<br/>PostgreSQL"]
        VOC["OHDSI vocabulary<br/>licence-gated, loaded by the operator"]
        MAP["Mapping files<br/>FHIRconnect and OMOCL YAML"]
    end
    FC -->|"FHIR R4 REST"| FAC
    FF -->|"Parameters, Bundle"| OPS
    OP --> ETL
    FAC --> ENG_F
    OPS --> ENG_F
    FAC <--> ID
    ENG_F --> CORE
    ENG_O --> CORE
    ETL --> ENG_O
    MAP -->|"loaded, validated, compiled once"| CORE
    CORE -->|"OPT fetch, commit, read, AQL"| CDR
    ENG_F -->|"external code systems only"| TERM
    ETL -->|"typed rows, binary COPY"| CDM
    VOC -->|"vocab load"| CDM
    ENG_O -->|"concept resolution as SQL"| CDM
```

The change-feed adapter (section 5.1) is a sixth edge that arrives later, as
FerroBRIDGE's own extension.

## 1. The two specifications are two languages

FHIRconnect and OMOCL are written by the same author and share one header
(`grammar`, `type`, `metadata.name` and `metadata.version`, `spec` with
`spec.openEhrConfig.archetype`; the FHIRconnect header page states the header
"is standardized for both FHIRconnect and OMOCL"). Below the header they share
RM paths, archetype-keyed model files, an include mechanism (`slotArchetype`
in FHIRconnect, `Include` in OMOCL), an external-code escape hatch
(`mappingCode`, `CustomMapping`) and a code-translation concept (`conceptmap`,
`conceptMap`). Both also use a `../` parent step inside a path. That step is
the mapping languages' own operator: the openEHR path grammar (BASE Release
1.2.0 §Paths and Locators, <https://specifications.openehr.org/releases/BASE/Release-1.2.0/architecture_overview.html#_paths_and_locators>)
defines absolute paths, relative paths, predicates and the XPath `//` pattern,
and no parent step. FHIRconnect's claim that "`../` is used in openEHR" is
unsupported and is reported upstream. The engine resolves `../` against the
mapping's anchor before any path reaches a CDR.

Nothing else is common:

- **FHIRconnect** (<https://sevkohler.github.io/FHIRconnect-spec/build/site/FHIRconnect/v1.0.0/index.html>)
  is bidirectional. A mapping is a tree of entries pairing a FHIR path with an
  openEHR path (`with`), typed from the instances, with `followedBy` nesting
  that concatenates paths onto the parent, AND-combined conditions applied to
  the input side only, `manual` literals, `reference` resources, `hierarchy`
  realignment and `unidirectional` markers. Three file types: `model`
  (archetype to unprofiled resource, the shared layer), `extension`
  (profile and template adaptation, executed after the model), `context` (the
  entry point: profile, template, archetypes, extensions, `start`).
- **OMOCL** (<https://github.com/SevKohler/OMOCL>) is unidirectional openEHR to
  OMOP by construction. A mapping is a flat list of records, each keyed by a
  `type` naming a CDM target (`Measurement`, `ConditionOccurrence`, `Person`,
  seven more) or one of two structural types (`Include`, `CustomMapping`).
  A record's keys are OMOCL's own column vocabulary (`concept_id`, `value`,
  `unit`, `measurement_date`, `gender_concept`), each taking ordered
  `alternatives` of an RM `path`, a literal `code` (an OMOP `concept_id`; `0`
  is the CDM's "no matching concept"), an inline `conceptMap`, or a
  `multiplication`, plus `optional`. The projection from an OMOCL key to CDM
  columns (`value` to `value_as_number`, `unit` to `unit_concept_id`,
  `concept_id` to `measurement_concept_id` and `measurement_source_concept_id`)
  is stated nowhere in OMOCL; four of the ten targets have a published syntax
  table, and the library is the only evidence for the rest. The published
  files use YAML anchors and aliases (57 of 208 files define one).

**Decision:** one shared foundation, two interpreters, two sinks. A single
intermediate representation over both grammars would be the union of two
dissimilar languages and would be wrong the first time either specification
moved. The second pass confirmed the split from the other side: the OMOCL
library's semantics (ordered first-match alternatives, a five-attribute
projection out of one `DV_QUANTITY` node, dates taken from an enclosing
context) have no counterpart in FHIRconnect, and FHIRconnect's recurrence
model has none in OMOCL.

```mermaid
flowchart TB
    H["One shared header<br/>grammar, type, metadata, spec.openEhrConfig.archetype"]
    H --> FCF["FHIRconnect files<br/>model, extension, context"]
    H --> OMF["OMOCL files<br/>records keyed by CDM target"]
    subgraph core["openehr-mapping-core"]
        L["YAML loader with anchors and positions"]
        R["registry by metadata.name and archetype"]
        P["RM-path model, ../ resolved against the anchor"]
        W["Web Template index: node, RM type, occurrences"]
    end
    FCF --> core
    OMF --> core
    core --> FE["fhirconnect<br/>bidirectional interpreter over lenses"]
    core --> OE["omocl<br/>one-directional interpreter"]
    FE --> FS["FHIR sink<br/>R4 resources and Bundles"]
    OE --> OS["OMOP sink<br/>CDM rows and FACT_RELATIONSHIP links"]
```

## 2. Pinned versions

The pins live in `docs/VERSIONS.md`; this table records the ground for each.
A corpus is pinned by commit, never by a moving tag or a `latest` URL. Every
corpus commit below was re-checked on 2026-09-12 and is still the head of its
default branch.

| Component | Pin | Ground |
|---|---|---|
| FHIRconnect | v1.0.0 (specification source `SevKohler/FHIRconnect-spec` at `5046a6dd9ee34f5a1de152301778f302c55e3b7b` (2026-10-29); `model-mapping.schema.json` sha256 `f92c4902e6b779eecfd40ca4ea774441609db8ffb7163832efc99b562cdfeba4`; `contextual-mapping.schema.json` sha256 `0402888b08a1ddfd457eb0e3c3f6c4bdac7f2339762b9553fce4c096c88f25d2`) | the only released version; both published draft-07 schemas are the machine-readable half of the authority and are vendored verbatim from the rendered v1.0.0 site (`build/site/FHIRconnect/v1.0.0/_attachments/`, the bytes the hashes name); upstream re-rendered both after the release, adding `spec.unidirectional` to the model schema and `operational` to the context schema, two keys the prose already defined; the bridge adopts the new render, because the published v1.0.0 is what the site now serves, and records the in-place change as #856; the repository source at the same commit carries newer copies with the sub-context keys (`slotContext`, `scope`, `contexts`) and `hierarchy.split.openehr` moved inside `properties` (specification pull request #106), which are vendored beside them as evidence of movement, never as the pin; the published schemas are defective in seven places (section 4.2), so they are exercised as evidence, never as the sole validator |
| FHIRconnect REST API | the REST API chapter (`engine/rest-api.adoc`) and the `ToFhir` and `ToOpenEhr` FSH operation definitions (`rest/`) at the specification source commit above, merged as specification pull request #93 on 2026-10-06 | part of the specification source, no longer a pin of its own; the reference engine implements it (openFHIR 3.0.0), and FerroBRIDGE implements both operations and the direct form (section 4.7) |
| FHIRconnect mapping library | `SevKohler/FHIRconnect-mapping-lib` at `2ba7cf5dc9c37d135e06571ae0a8e58b702b3471` (2026-10-30), 129 YAML mapping files (61 `model`, 68 `projects`), vendored with its `LICENSE` and the two operational templates a test reads | the conformance corpus, never an oracle: 27 files fail the published schema, four cross-references name a `metadata.name` no file carries, 6 files share one `metadata.name`; the IPS root context enters four sub-contexts and is refused, because three section extensions write `$reference/items[...]` under a `reference`, as the specification's own sub-context example does against its Reference page; the 12 German KDS contexts pin profile version 2025.0.0 and every module has moved past it; the one EEHRxF context pins Laboratory 0.1.1 against a published 2.1.0 and declares a `sem_ver` its own OPT contradicts (section 4.8) |
| FHIR | R4 (4.0.1), package `hl7.fhir.r4.core` 4.0.1 (CC0) | the only value the FHIRconnect schemas admit for `spec.version`; the mapping library targets R4; every EHDS-category HL7 Europe guide has an R4 line (section 4.8) |
| FHIR STU3, the model only | 3.0.2, package `hl7.fhir.r3.core` 3.0.2 (CC0, registry shasum `173cc0eec749a68bff90cccae7631f2c72a4f2ac`) | the `stu3` module of `fhir-types` (section 4.1, #452); the facade and FHIRconnect stay on R4, because FHIRconnect v1.0.0 admits only R4 |
| OMOCL | v1.0.0 (grammar `OMOCL/v1.0.0`; corpus `SevKohler/OMOCL` at `cfb26bad3ad035f975736299b53a494696b2e604`, 2026-10-07, 208 files, Apache-2.0) | the only released grammar. The git tag `v1.0.0` carries pre-grammar files headed `engine: EOS/v0.0.62`; the grammar string first appears at tag `v1.0.1`, so the corpus is pinned by commit. No JSON schema is published; the grammar is two railroad images and four syntax tables |
| OMOP CDM | v5.4 (`OHDSI/CommonDataModel` tag `v5.5.0`, 2026-08-25, read at its v5.4 definitions and DDL, which carry the v5.4 corrections made after `v5.4.3` (the `TRUE` and `FALSE` casing of `OMOP_CDMv5.4_Table_Level.csv`, the guidance of `cdm_source.cdm_etl_reference`); the DDL is unchanged; licence Apache License 2.0 per `DESCRIPTION`, the repository has no `LICENSE` file) | the only version OMOCL files declare (`spec.system: OMOP`, `spec.version: 5.4`) and the only one the reference engine supports; the CSV table and field definitions and the rendered PostgreSQL DDL are the machine-readable input. The v5.5 model is tracked, never assumed: the pin stays on v5.4 while OMOCL declares 5.4 (owner decision 2026-11-02, #1403) |
| OHDSI Data Quality Dashboard | v2.9.0 (`OHDSI/DataQualityDashboard` tag `v2.9.0`, commit `b9d2a9b4a4736f7ea81415d974c72119b6f0bd11`, 2026-10-06; licence Apache License 2.0 per `DESCRIPTION`, the repository has no `LICENSE` file) | the newest release and the OMOP acceptance gate of section 11. Its CDM v5.4 check catalogue, thresholds and SQL templates are the oracle of the Rust port; the templates are SQL Server dialect, so their PostgreSQL form is FerroBRIDGE's own translation. Its v5.4 field thresholds disagree with the CDM v5.4 definitions on primary keys, foreign keys and concept domains, and the vendored CDM DDL sides with the CDM, so the field set comes from the CDM definitions and the thresholds from the Dashboard |
| HL7 v2-to-FHIR guide | `hl7.fhir.uv.v2mappings` 1.0.0 (FHIR 4.0.1; package CC0-1.0, repository `HL7/v2-to-fhir` Apache-2.0, tag `1.0.0` at `873b331b`) | the machine-readable v2-to-R4 corpus (263 ConceptMaps) the HL7 v2 face executes (#251); vendored as the sixth FHIR package (#252) |
| HL7 v2 definitions | `HL7/v2ig` `input/sourceOfTruth` at `3adcdbfff654ccbff5cd33aa34bd909a087e8e19` (1694 files, v2.9.1-derived logical StructureDefinitions; no LICENSE, the v2+ page licenses copying "for internal purposes only") | the generator input for the v2 message-structure table (#253); fetched at build time into an ignored directory and never committed, per the redistribution rule; the owner holds the HL7 membership condition |
| HL7 v2 legacy tables | `usnistgov/igamt-hl7Tools-service` `src/main/resources/hl7db` at `83322dffdac18cb129a1bd80149f5439cf5686fd` (169 files, the NIST IGAMT export of HL7's v2 database for versions 2.1 to 2.8.2; no LICENSE, HL7's content) | the generator input for the structures v2.9.1 withdrew (#303); fetched at build time into an ignored directory and never committed, on the same terms as the definitions |
| openEHR ITS-REST | 1.1.0 (OpenAPI at `openEHR/specifications-ITS-REST` tag `Release-1.1.0`, commit `24058992`; each document declares CC-BY-ND-3.0 in `info.license` while the repository's `LICENSE` file is Apache-2.0, both recorded in the provenance; modules Overview, System, EHR, Query and Definition, `STABLE`, and Demographic, `DEVELOPMENT`) | the released REST API a conformant CDR speaks; Admin and Demographic are `x-status: DEVELOPMENT` in the same release; the bridge reaches Demographic only behind `[cdr] demographic`, off by default and labelled DEVELOPMENT (section 15, #894), and does not vendor Admin; every tagged OAS file says `info.version: latest`, so provenance records tag and blob |
| openEHR RM | 1.1.0 (Release 1.1.0, <https://specifications.openehr.org/releases/RM/Release-1.1.0/>; the code compiles against the `openehr_rm::v1_2` development generation) | the newest published RM release and the conformance target; ITS-REST 1.1.0 links its RM types to `releases/RM/latest`. openEHR has published no Release 1.2.0, and `openehr-rm` documents `v1_2` as specification version 1.2.0, the development baseline (<https://specifications.openehr.org/releases/RM/development/>). The code compiles against `v1_2` because `openehr-sdt` builds only against it and the canonical codecs and ITS-REST types of `openehr-its` are generated over it; `scripts/checks/versions.sh` fails a hand-written `openehr_rm::v1_N` path that names another generation. Against Release 1.1.0, `v1_2` adds `EHR.tags`, widens `GENERIC_ENTRY.data` from `ITEM_TREE` to `ITEM` (SPECRM-18), and removes `PARTY.reverse_relationships` (SPECRM-124), so a Release 1.1.0 `PARTY` carrying that attribute is refused by the strict reader (#845). The `ARCHETYPED.rm_version` stamp names Release 1.1.0 wherever the object conforms to it (section 3, #844) |
| Standard Webhooks | v1.4.2 (<https://github.com/standard-webhooks/standard-webhooks/blob/v1.4.2/spec/standard-webhooks.md>) | the newest release; the inbound intake verifies its `v1` (HMAC-SHA-256) and `v1a` (Ed25519) schemes over `msg_id.timestamp.payload`, and its `v2a` scheme (Ed25519 over the SHA-256 of `endpoint_id.msg_id.timestamp.payload`), which 1.4.0 released and which deprecates `v1a`, where a source declares its endpoint id, by this text |
| `openehr-base` | 0.19.0 (minor line 0.6; Apache-2.0) | the RM foundation types, including partial ISO 8601 dates (section 3); the line moved from 0.0.61 to 0.0.64 between passes, to 0.0.69 on 2026-09-24, to 0.0.71 on 2026-09-25 and to 0.0.72 the same day, to 0.0.84 on 2026-10-05, to 0.0.86 on 2026-10-15, to 0.0.87 on 2026-10-16, the line the federation gateway pins, and to 0.0.89 on 2026-10-19, which adds the `v1_3` generation with its `Hrid` and the BASE 1.3.0 `ARCHETYPE_ID` grammar, and to 0.0.90 on 2026-10-20, and to 0.0.99 on 2026-10-25, and to 0.0.100 on 2026-10-26, and to 0.0.109 on 2026-10-27, and to 0.0.116 on 2026-11-02, and to 0.0.128 on 2026-11-04, and to 0.0.129 on 2026-11-05, and to 0.0.130 on 2026-11-08, and to 0.0.133 and 0.0.135 the same day, and to 0.0.136 on 2026-11-09, and to 0.1.0 on 2026-11-11, the first release FerroEHR cuts under the Cargo SemVer rules, and to 0.1.1 on 2026-11-12, and to 0.2.0 on 2026-11-14, whose `openehr-rm` carries the draft access control package behind its `draft` feature, and to 0.3.0, whose `openehr-sdt` publishes the `ARCHETYPE_SLOT` admission matcher `openehr-mapping-core` takes and whose draft access terminology moves to `openehr_access`, and to 0.5.0 on 2026-11-25, whose `openehr-adl` resolves an ADL 1.4 archetype by its full identifier (BASE `master07-referencing` §Referencing) and keeps its at-codes through the ADL 2 conversion, and whose RM boxes its single-valued complex attributes, and to 0.5.1 on 2026-11-26, whose `openehr-sdt` Web Template places `ACTION.time` and `HISTORY.origin`, and to 0.5.2 on 2026-11-28, whose crates no longer turn on `serde_json`'s `preserve_order` feature (#2308), and to 0.5.3 on 2026-11-30, whose `openehr-adl` moves to jiff 1.0 (#2487), and to 0.6.0 on 2026-12-01, whose ITS-REST client `Transport` carries its request and answer bodies as shared `Bytes` (#2506), and to 0.7.0 on 2026-12-04, whose `openehr-sdt` slot names the language its template was written in and reads an OPT2's lone `includes` or `excludes` as a recommendation (ADL 2 §Formal Semantics of include and exclude Constraints), and to 0.8.0 on 2026-12-05, whose `openehr-rm` takes `openehr-term` only behind its `terminology` feature, which `openehr-its` `json` and `openehr-sdt` `flat` turn on, and to 0.8.1 on 2026-12-06, whose crates require `logos` 0.16.2, and to 0.10.0 on 2026-12-10, past 0.9.0, whose public items break in `openehr-base`, `openehr-lang`, `openehr-am` and `openehr-sdt`, while 0.10.0 breaks only `openehr-cds`, which the bridge does not take, and to 0.11.0 the same day, the line FerroEHR v6.0.0-rc9 publishes, which the bridge takes with no code change, and to 0.19.0 on 2026-12-15, whose `openehr-sdt` example composition is a built tree that sets its own output `uid` (`example_composition_tree`) |
| `openehr-rm` | 0.19.0 (Apache-2.0) | the RM model in two generations, `v1_1` (Release 1.1.0) and `v1_2` (the development baseline the bridge compiles against, see the openEHR RM row), its canonical JSON codec and the BASE path parser |
| `openehr-its` | 0.19.0 (Apache-2.0) | the ITS wire layer: the OPT 1.4 codec, the canonical JSON and XML codecs, the ITS-REST 1.1.0 data types; the bridge takes `default-features = false` with `opt14`, `json` and `rest` (the DTOs without axum), and #285 adds `rest-client`, whose 0.0.72 commit headers, `4xx` error bodies and `SecretString` credentials the CDR client takes as they stand (#293) |
| `openehr-sdt` | 0.19.0 (BUSL-1.1) | the Simplified Data Template engines split out of `openehr-its` at 0.0.68: the Web Template builder, the FLAT and STRUCTURED codecs, the composition builder (`flat::build`) and the RM-instance validation (`rm_instance`); the bridge takes `default-features = false` with `flat`, leaving the `moka` cache out |
| `openehr-query` | 0.19.0 (Apache-2.0 from 0.0.116) | the AQL 1.1.0 parser and canonical printer. `openehr-lang` arrives transitively |
| `openehr-term` | 0.19.0 (Apache-2.0 AND CC-BY-SA-3.0) | the openEHR terminology; the server names its `audit_change_type` and `version_lifecycle_state` concepts (`codes`) for the `change_type` and `lifecycle_state` a commit carries |
| `openehr-am` | 0.19.0 (Apache-2.0) | the generated AM 2.4 model: the AOM2 `OPERATIONAL_TEMPLATE` and `ARCHETYPE_HRID` types an ADL 2 template decodes into (section 3); taken directly because the bridge names those types |
| `openehr-adl` | not taken in the first cut (0.1.1, BUSL-1.1) | the ADL 2 text parser, flattener and OPT2 generator; the bridge fetches an ADL 2 template as AOM2 canonical JSON, so it never parses ADL source (section 3); taken later only if a CDR serves ADL 2 templates as text alone |
| `fhir-types` | 0.10.0 (the line starts one patch above the sibling terminology server's 0.1.97 of 2026-09-12 and moves with every change to the packaged content) | the FHIR model, generated here by `tools/fhir-codegen` from the vendored HL7 packages (section 4.1); the crate and its generator now live here and the sibling consumes the crate from crates.io |
| openFHIR, the FHIRconnect reference engine | 3.0.1 (2026-09-09), read for behaviour only | never an oracle; section 4.4 records the 3.0.0 behaviour changes and what the bridge takes |
| Eos, the OMOCL reference engine | 0.0.62 (2024-03-20), last commit 2026-03-09 | never an oracle; dormant, so its behaviour is prior art with no expected movement |
| FHIR terminology operations | R4, R4B tolerant | `CodeSystem/$lookup`, `ConceptMap/$translate`, `ValueSet/$validate-code`, `ValueSet/$expand`, `CodeSystem/$subsumes`; a server may answer R4 or R4B; the reference server selects the version by path (section 6) |

**Profile packages, the mapping targets.** No profile package is pinned for
codegen; each is pinned as the target a context mapping names, and
`docs/VERSIONS.md` gains a row per package the moment a context targeting it
is authored. The candidates, read 2026-09-12, are in section 4.8. The R4
profile validator's package set is pinned apart from them, as validator input
and no mapping target (section 4.8, #435).

## 3. The openEHR side

FHIRconnect and OMOCL paths are RM and archetype paths
(`$archetype/data[at0001]/items[at0077]`), never FLAT paths. A path alone is
not executable: leaf RM types, occurrence limits and template node identifiers
come from the **Web Template** built from the template's OPT. The ordered
dependency is OPT, then Web Template, then path resolution, then composition.

```mermaid
flowchart LR
    OPT["OPT 1.4, canonical XML<br/>GET /definition/template/adl1.4/{id}"] -->|"opt14::from_xml, builder"| WT["Web Template<br/>one type, built locally"]
    OPT2["OPT2, AOM2 canonical JSON<br/>GET /definition/template/adl2/{hrid}"] -->|"from_canonical_json, builder_v2_4"| WT
    WT -->|"code space checked: at-codes only"| IDX["aqlPath index<br/>node, RM type, occurrences, node id"]
    MP["Mapping path<br/>$archetype/data[at0001]/items[at0077]"] --> IDX
    IDX --> RES["Resolved path<br/>leaf RM type, 1-based predicates"]
    RES -->|"flat::build"| CMP["Canonical composition"]
    CMP -->|"POST /ehr/{ehr_id}/composition"| CDR["CDR"]
    CDR -->|"GET, canonical JSON"| CMP2["Canonical composition"]
    CMP2 -->|"PATHABLE navigation"| RES
```

**What the openEHR crates provide, verified in the 0.0.64 sources and re-read at 0.0.72 and 0.0.84.**
`openehr-its` parses OPT 1.4 (`opt14`) and carries the canonical JSON and XML
codecs; `openehr-sdt` (split out of it at 0.0.68) builds the Web Template in
the Better and EHRbase shape (`tree`, `id`, `rmType`, `aqlPath`, `inputs`),
converts between FLAT, STRUCTURED and canonical JSON, and builds a canonical
composition from a set of path and value pairs (`flat::build`). `openehr-rm`
carries the RM model with its canonical JSON codec and the BASE path
parser with PATHABLE navigation (`v1_2::paths`); the bridge conforms to RM
Release 1.1.0 and compiles against the `v1_2` development generation
(section 2). `openehr-query` parses and
prints AQL 1.1.0. `openehr-its` also carries the ITS-REST 1.1.0 request and
response types generated from the vendored OpenAPI.

**The `ARCHETYPED.rm_version` stamp names the release the object conforms to.**
RM Common IM Release 1.1.0 §3.2.3 defines `rm_version` as the "Version of the
openEHR reference model used to create this object", as a release version
string. openEHR lists Releases 1.0.2 to 1.1.0 and a development line, and no
1.2.0 (<https://specifications.openehr.org/releases/RM/>). The composition
builder of `openehr-sdt` writes the release its caller names in
`BuildOptions` (0.0.89), and `openehr-mapping-core` builds naming 1.1.0
(`release::build`), asks `openehr_rm::Generation::earliest_for_composition`
for the oldest generation that decodes the result, and builds again naming
1.2.0 when only `v1_2` does (#901, #1710). Against `v1_1`, the field set of
`v1_2` differs where a composition can reach in one place today:
`GENERIC_ENTRY.data`, which Release 1.1.0 Integration IM §2.4.1 types
`ITEM_TREE` and the development line widens to `ITEM`. A composition with a
`GENERIC_ENTRY` over a `CLUSTER` or an `ELEMENT` names 1.2.0, because no
published release admits it, and one no generation decodes (a
`GENERIC_ENTRY` over an `ITEM_SINGLE`, which is no `ITEM`) is refused. The facade's `EHR_STATUS` carries no changed attribute and names
1.1.0 (#844).

**What the bridge writes itself.** Two things the crates do not export: an
`aqlPath` index over the Web Template with leaf RM type resolution, and the
parent-to-child relative path derivation (the crate keeps its own copy
private). The CDR client is built over the client `openehr-its` generates
from the ITS-REST 1.1.0 OpenAPI (its `rest-client` feature, #285): every
operation, its parameters, its outcome per status and its retry are the
generated ones, and the bridge adds only what they lack (the `X-Request-Id`
echo, the ids an `ETag` names, the two-route template fetch, the AQL paging
and the OAuth 2.0 token).

**Both template generations are supported: ADL 1.4 (OPT 1.4) and ADL 2 (the
AM 2.4 line: AOM2, OPT2).** Owner requirement, 2026-09-12. The ITS-REST 1.1.0
Definition API serves both (<https://specifications.openehr.org/releases/ITS-REST/Release-1.1.0/definition.html>),
and the Simplified Formats specification defines a Web Template as "a
processed representation of an openEHR Operational Template" without naming a
generation, which is the seam the design stands on. The two paths meet at one
type:

| Generation | Fetch | Body | Decode | Build |
|---|---|---|---|---|
| ADL 1.4 | `GET /definition/template/adl1.4/{template_id}` with `Accept: application/xml` | the canonical OPT 1.4 XML | `openehr_its::opt14::from_xml` | `openehr_its::flat::webtemplate::builder::build_web_template` |
| ADL 2 | `GET /definition/template/adl2/{template_id}` with `Accept: application/json` | `OperationalTemplateV2`, which the OpenAPI leaves as an empty object schema and the reference CDR fills with AOM2 canonical JSON (`_type: OPERATIONAL_TEMPLATE`) | `openehr_its::json::from_canonical_json` into `openehr_am::v2_4::aom2::archetype::operational_template::OperationalTemplate` | `openehr_its::flat::webtemplate::builder_v2_4::build_web_template_v2_4` |

Both builders return the same `WebTemplate` type and run the same compaction,
in-context synthesis and node-id passes, so everything downstream (the
`aqlPath` index, relative paths, composition build and read) is
generation-blind. The rules around the seam, each with its ground:

- **Resolution order is `adl1.4` then `adl2`, on the one `template_id` a
  composition carries.** A canonical composition's `archetype_details` names
  a template by string with no generation marker, and the reference CDR
  resolves the same way (its OPT 1.4 store first, its ADL 2 store on a miss).
  A `404` or `406` from one route means "try the other"; a miss on both is the
  typed unknown-template error.
- **The ADL 2 request never accepts `text/plain` and never sends
  `application/xml` alone.** The OpenAPI enumerates `application/json`,
  `application/xml` and `text/plain` in `Accept` but declares bodies only for
  `text/plain` (ADL 2 source) and `application/json`; the reference CDR lets
  `text/plain` win whenever it is acceptable and answers `406` to XML alone.
  Consuming ADL 2 source would cost the `openehr-adl` parser, its flattener
  and an archetype repository for `create_opt`; the JSON form is the OPT2 the
  server already compiled. A server whose `application/json` body is not AOM2
  canonical JSON is a typed refusal naming the body's `_type`, never a guess.
- **Identifiers.** An ADL 2 template is an `ARCHETYPE_HRID` with a full
  three-part version and an optional namespace
  (`org.highmed::openEHR-EHR-COMPOSITION.t_vital_signs.v1.0.0`); a partial
  id resolves to the latest matching major version, and the bridge caches
  under the resolved id, never under what it asked for: the `ETag` when it
  parses as an HRID (the reference CDR's behaviour), else the template's own
  `archetype_id` (the OpenAPI's `ETag` example is a UUID, reported on #104). The
  Web Template's `templateId` carries the full HRID with namespace, its root
  `nodeId` and every `aqlPath` predicate carry the interface form (`.v1`, no
  namespace), and `semVer` is the release version for ADL 2 and absent for
  ADL 1.4; the generation is decided by which fetch succeeded, never by that
  field. Mapping files that key on `$archetype` use the interface form.
- **A path names the node identifiers of its template.** ADL 2.4 admits two
  node identifier coding systems, at-codes and id-codes
  (<https://specifications.openehr.org/releases/AM/latest/ADL2.html>,
  §4.2.5 Node Identifier and Coding Systems), and asks openEHR RM systems for
  the at-code one; the reference CDR still serves id-coded definitions, its
  professional `PERSON` among them, on the `adl2` route alone. An archetype
  path predicate is a shortcut for `[@archetype_node_id = …]` (BASE Release
  1.2.0, Architecture Overview, §Paths and Locators), and FHIRconnect writes
  its paths as openEHR paths (`basics/body.adoc`), so a mapping over an
  id-coded template names its id-codes and one over an at-coded template its
  at-codes. The ADL 2 builder copies node ids verbatim, so the index keys each
  node by the code its template gives it and translates nothing: an at-coded
  path over an id-coded template names no node and the load refuses it as an
  unknown path (#1951).
- **Two deltas the engines must not trip over.** A term binding's `value` is
  a code for ADL 1.4 and a URI for ADL 2, and constraint (`ac`) bindings exist
  only on the 1.4 side, so the lens that reads bindings switches on the
  generation the Web Template records; and the ADL 2 builder's structural
  conformance walk is empty, so the bridge's own composition validation before
  commit (section 12) carries more weight for ADL 2 templates than for 1.4.
  ADL2 (AM Release 2.3.0,
  <https://specifications.openehr.org/releases/AM/Release-2.3.0/ADL2.html>)
  governs part of the reconciliation: §1.8.2.1 (Changes) records that id-codes
  replace at-codes as node identifiers, that every node carries one, and that
  value sets move from the definition into the terminology section, and
  §1.8.2.2 (Backward Compatibility) calls those changes syntactically breaking,
  so an ADL 1.4 archetype is converted to ADL 2 form, and says ADL 1.4 style
  paths are generatable from ADL 2 archetypes. The path rule above rests on
  those two sections. Neither says whether a bridge should translate one
  coding into the other, nor how a binding's `value` or a 1.4 `ac` binding
  reads on the ADL 2 side, so translating nothing, the lens switch and the
  weight given to the bridge's own validation are FerroBRIDGE's own design
  and are labelled so in code.

**The Web Template is built locally, never fetched.** The crate's builder-side
`WebTemplate` type serialises and does not deserialise (still true at 0.0.64;
the generated ITS-REST `definition::WebTemplate` type does deserialise, but it
is the OpenAPI schema shape, not the builder's model, and carries no `inputs`
resolution), and ITS-REST 1.1.0 defines a Web Template representation
(`application/openehr.wt+json`) for the `adl1.4` route only, none for `adl2`,
so a fetched Web Template could never cover both generations. This is also
the safer path: the FLAT node-id uniqueness rule in the Simplified Formats
specification does not fix sibling order, so two conformant servers can name
the same node differently, and a bridge that regenerated node ids against a
foreign Web Template would mis-key values. The reference CDR does serve
`application/openehr.wt+json` for ADL 1.4; the bridge does not depend on it.

**The wire is canonical JSON.** Canonical JSON is the mandatory composition
representation in ITS-REST 1.1.0; FLAT and STRUCTURED are optional. The
mapping engines resolve paths against the canonical RM tree (the approach the
OMOCL reference engine takes, in 56 lines against 534 for the FLAT route in the
FHIRconnect reference engine), build the composition with the crate's builder,
and commit and read canonical JSON. FLAT never crosses the CDR wire. The one
place FLAT appears is the FHIRconnect REST API (section 4.7), which requires an
engine to accept and emit both serialisations; the crate's converters cover
that at the edge. Two index bases meet here and must never be confused: RM
positional predicates are 1-based (BASE §Paths and Locators), FLAT `:n`
indices are 0-based.

**The ITS-REST surface the bridge consumes:** `POST /ehr`,
`GET /ehr?subject_id=&subject_namespace=`, `GET /ehr/{ehr_id}`;
`POST /ehr/{ehr_id}/composition`, `PUT /ehr/{ehr_id}/composition/{versioned_object_uid}`
with `If-Match`, `GET /ehr/{ehr_id}/composition/{uid_based_id}`;
`POST /ehr/{ehr_id}/contribution` for atomic multi-object commits;
`POST /query/aql`; `GET /definition/template/adl1.4/{template_id}` and
`GET /definition/template/adl2/{template_id}`
(<https://specifications.openehr.org/releases/ITS-REST/Release-1.1.0/ehr.html>,
<https://specifications.openehr.org/releases/ITS-REST/Release-1.1.0/query.html>,
<https://specifications.openehr.org/releases/ITS-REST/Release-1.1.0/definition.html>).
Four facts of that surface shape the client: `Prefer` is always sent
explicitly, because the specification warns its default may change;
`If-Match` carries the bare quoted `version_uid` and the `W/` the `ETag`
carries is stripped; `DELETE` reports a concurrency failure as `409` where
`PUT` reports `412`; and `GET …?version_at_time=` answers `204` for a deleted
composition, which the client surfaces as a typed "deleted" outcome, never as
an absent value. The commit metadata headers (`openehr-version`,
`openehr-audit-details`, `openehr-template-id`, the 1.1.0 names; the overview's
deprecation table maps the older `openEHR-VERSION`, `openEHR-AUDIT_DETAILS`
and `openEHR-TEMPLATE_ID` onto them) exist only in the prose and are absent
from the OpenAPI; the client sends them from the prose and the gap is reported
upstream. The reference CDR accepts both the 1.1.0 value-carrying form and the
deprecated path-in-name form; the client sends the 1.1.0 form only.

Composition-level fields have no FHIR counterpart. FHIRconnect requires the
`start` mapping to slot a reusable `COMPOSITION.<archetype>.<Resource>` mapping
in and recommends defaults for composer, `context/start_time`, `setting`,
`language`, `territory` and `category`
(<https://sevkohler.github.io/FHIRconnect-spec/build/site/FHIRconnect/v1.0.0/engine/defaults-for-fields.html>).
The defaults are deployment configuration, never engine constants (the
reference engine hard-codes `territory=DE`), and every defaulted value is
recorded in the composition's `FEEDER_AUDIT`, which the RM defines for exactly
this case (RM Common §FEEDER_AUDIT).

## 4. The FHIR side

The FHIR side is a pipeline with one compile step and one interpreter, and
two callers of that interpreter.

```mermaid
flowchart LR
    F["FHIRconnect YAML<br/>model, extension, context"] --> M
    subgraph M["fhirconnect::model"]
        M1["published schemas, exercised<br/>(rejection set pinned)"]
        M2["FerroBRIDGE strict schemas"]
        M3["semantic validation"]
        M1 --> M2 --> M3
    end
    M3 --> R["fhirconnect::resolve<br/>one immutable program per profile and template<br/>extension order pinned, paths pre-resolved"]
    R --> E["fhirconnect::engine<br/>one traversal, direction parameter<br/>data-type lenses (GetPut, PutGet)"]
    T["fhirconnect::tree<br/>bidirectional path model over the fhir-types Value tree<br/>guided by the element table"] --- E
    WT["Web Template index<br/>(openehr-mapping-core)"] --- R
    E --> O1["fhirconnect::operations<br/>$tofhir, $toopenehr"]
    E --> O2["The facade<br/>R4 REST over the CDR"]
    E -->|"external codes"| TS["Terminology client"]
```

### 4.1 The FHIR model

The first pass recorded that the published `fhir-types` crate "already carries
per-version FHIR types" for the facade. It does not. The crate carries the
terminology root set (`CodeSystem`, `ValueSet`, `ConceptMap`,
`TerminologyCapabilities`, `CapabilityStatement`, `Bundle`, `Parameters`,
`OperationOutcome`) and the closure of datatypes they reference, with a strict
codec (unknown properties refused, lexical primitives kept, choice types
handled). It has no `Condition`, `Observation`, `Patient` or any other clinical
resource.

**Decision (owner, 2026-09-05, re-baselined 2026-09-12): `fhir-types` and its
generator move into this repository, and the bridge generates the shared FHIR
model.** The third pass found the move not started on either side and the
crate's facts changed under the decision. The restated scope:

- **The crate line floor follows the sibling's latest release.** The sibling
  published nine releases after 0.1.43 and is at 0.1.97; the first publish
  from here is the next patch above whatever it last shipped, and the sibling
  freezes its `fhir-types` bumps the day this repository publishes (its issue
  #300 is the sibling's half of the move and is blocked on that first
  publish). Every day of delay widens the gap, so the move is the first unit
  of the foundation release (section 14).
- **Cargo features are new work, because the crate has none.** All four
  version modules (`r4`, `r4b`, `r5`, `r6`) compile unconditionally today.
  The move adds per-version features, a `terminology` feature that reproduces
  today's root set, and a `resources` feature that widens the declared root
  set to every `kind: resource` StructureDefinition per package (146 in R4)
  with its complete closure, default off, so the sibling's switch to
  `default-features = false` shrinks its build instead of growing it.
- **The element table is new work, because what exists serves the XML codec.**
  The crate exposes per-version `Schemas` (`TypeSchema`, `FieldSchema` with
  `name`, `kind`, `many: bool`) sorted by name for the XML codec. A
  path-driven engine needs `min` and `max`, the element path, the choice
  suffix table and `contentReference`. The generator already lowers a
  `Cardinality` and discards it at `many = card == Many`; the move emits it
  as public, documented API.
- **The `Value` entry point is an adapter, not a replacement.** The second
  pass asked for a `serde_json::Value` codec; the sibling has since moved the
  crate off `serde_json::Value` to its own lexical-precision `Value` (its
  issue #483: a decimal must round-trip byte-identically, and
  `arbitrary_precision` was being forced on every dependent). That reason is
  the bridge's reason too. The bridge's path model works over the crate's
  `Value`; a fallible `serde_json::Value` conversion exists at the HTTP edge
  only.
- **The licence boundary is recorded, not assumed.** The crate is Apache-2.0
  in the sibling (generated from CC0 packages) inside a BUSL-1.1 repository,
  and this repository's rule is that code is never copied between the
  siblings because each is its own Licensed Work. Moving the crate is the
  owner's decision and the moved crate keeps Apache-2.0; `docs/VERSIONS.md`
  and `NOTICE` record it, and `scripts/checks/versions.sh` is taught the
  exception in the same change. From 2026-12-12 the crate is MIT OR
  Apache-2.0 with the other open library crates (section 7).
- **The vendored packages cost 379 MB.** Five HL7 packages with provenance.
  They are fetched by a committed script with checksum verification; whether
  they are committed or fetched on demand in CI is decided in the move issue
  on the measured clone cost, never by leaving provenance out.

The ground for the move is unchanged: the bridge is the crate's widest
consumer and will drive its evolution from here on, the sibling's needs are
eight resources and a stable set of operation contracts, and the reference CDR
also plans to decode its terminology wire through the crate's R4B module (its
issue #3085), so three servers consume one generated model. Rejected: widening
the crate in place in the sibling (closed as not planned there); a separate
repository for the crate (refused by the owner); the `fhir` crate (146 R4
resources, one author, a five-way licence disjunction, and the owner's own
read of its code quality); `fhir-model` 0.13.0 (R4B and R5 oriented, no
element table; the reference CDR's connector used it and is dropping it);
`helios-fhir` 0.2.1; every FHIRPath evaluator as a model source.

**Decision (#452, 2026-10-15): `fhir-types` carries FHIR STU3 (3.0.2) as a
fifth version module, `stu3`, behind a feature of that name in the default
set.** HL7 names the release STU3 (<https://hl7.org/fhir/STU3/>), so the
module does too. The generator reads `hl7.fhir.r3.core` 3.0.2 like the other
core packages, and every shape 3.0.2 states differently from R4 is read from
the package, never assumed:

- 40 files begin with a UTF-8 byte order mark, which the loader strips on
  read. The JSON page says "The character encoding is always UTF-8"
  (<https://hl7.org/fhir/STU3/json.html>) and nothing about a mark, so this is
  our own design; the files stay verbatim on disk.
- `ElementDefinition.type.profile` and `targetProfile` are a single `uri`
  (<https://hl7.org/fhir/STU3/elementdefinition.html>), so a `Reference` to
  four targets is four type entries. Entries with one code merge into one
  carrying the union of their profiles, the shape R4 states directly, and
  entries whose codes differ on a non-choice element stay a refusal.
- A primitive's `value` carries no type code, only `_code` with the
  `structuredefinition-json-type` extension. That JSON type makes the value a
  scalar, and a type entry with neither a code nor that extension is a typed
  error, never a dropped element. The lexical form is read from
  `structuredefinition-regex` as well as R4's `regex`, and a binding from
  `valueSetReference` and `valueSetUri` as well as `valueSet`.
- `Element.id` and `Extension.url` are typed with the primitive codes
  `string` and `uri` and `representation: [xmlAttr]`. An attribute is a JSON
  member value ("Composites can have id attributes, which are converted to
  JSON member values", <https://hl7.org/fhir/STU3/json.html>), so it is a
  plain string, the Rust shape R4 gives the same elements.
- The Definition, Event and Request logical models omit
  `StructureDefinition.type`, which is 1..1
  (<https://hl7.org/fhir/STU3/structuredefinition.html>); none is a root, and
  resolving one is a typed error.
- STU3 has no `TerminologyCapabilities`, so the root sets are declared per
  version and the STU3 terminology set is the other seven. `ExpansionProfile`
  stays in the resource set: `$expand` names one by a `uri` parameter and no
  terminology operation exchanges the resource
  (<https://hl7.org/fhir/STU3/valueset-operations.html#expand>).
- The terminology ecosystem overlay is not applied to STU3. It pre-adopts R6
  parameters for the servers that consume the R4 to R5 models, its types
  include `canonical`, which STU3 lacks, and no consumer speaks STU3
  terminology through it. The STU3 contracts carry exactly what 3.0.2
  declares: `$validate-code` takes one `version`, `$expand` takes `profile`
  as a `uri`, and `$lookup` types `property.value` as `code`.

The STU3 examples package, `hl7.fhir.r3.examples` 3.0.2, runs as the
`fhir-stu3` conformance corpus beside the other four model corpora. The
terminology client speaking STU3 and the profile validator holding STU3
profiles are each their own issue. The facade and FHIRconnect stay R4,
because FHIRconnect v1.0.0 "was designed based on R4" and both schemas
restrict `spec.version` to `R4`; taking STU3 there needs a decision of its
own.

`fhir-terminology` is struck from the design. It is a terminology server over
a code-system provider seam and its manifest pulls in the SNOMED, ICD-11 and
RxNorm loaders and the concept store. The client contracts the bridge speaks
(`CodeSystemLookupRequest`, `ConceptMapTranslate*`, `ValueSetValidateCode*`,
with `from_parameters` and `to_parameters`) live in `fhir-types::r4::operations`.

### 4.2 The mapping files: how a FHIRconnect file is validated

The published schemas are defective in ways that matter. The model schema sets
`additionalProperties: false` on a mapping and omits `mappingCode`, `link`,
`participationsFunction` and mapping-level `conceptmap`, so three of the eight
concept-type mappings the prose defines (PROGRAMMED, LINKED, PARTICIPATION)
cannot appear in a schema-valid file, and 27 of the 129 library files fail
their own schema. `manual` is typed as an array with object `properties` and no
`items`, so it validates nothing. `hierarchy.split.openehr` sits outside
`properties` and is unvalidated (the repository source moves it inside at
`5046a6d`, specification pull request #106; the rendered v1.0.0 copy is
unchanged). The repository source also gains `slotContext` (pull request #100), so
the rendered v1.0.0 copy refuses the IPS composition of the library, which
enters four sub-contexts, and the source copy accepts it. The `type` enum sits at mapping level where no
file writes it; every file writes `type` inside `with`, where the schema leaves
it a free string. `operator` and `unidirectional` have no enum. Conditions are
documented as an array ("Notice that the condition is an array") and typed as
an object. The context schema makes `profile.url` and `profile.version`
optional strings with no format, while the prose calls the profile URL list
plural and the schema holds one. Each is an `upstream-report` issue.

**Decision:** the AST is hand-written Rust, and validation is three layers:

1. **The published schemas, vendored verbatim and exercised.** A test validates
   every corpus file against them and pins the exact set the schemas reject.
   That test is the durable record of the contradiction; it passes when the
   published schema still rejects what the prose allows, and it fails the day
   upstream fixes the schema, which is the signal to re-adjudicate.
2. **FerroBRIDGE's own strict schemas** for both file types, authored from the
   prose plus the published schema, closed (`additionalProperties: false` at
   every level, enums for `operator`, `unidirectional`, `extension`, the
   data-type `type` inside `with`), offered upstream. Every corpus file either
   validates or carries an adjudicated skip naming the defect.
3. **Semantic validation the schema cannot express:** `targetRoot` resolves to
   the same node as `with`; `criteria` is absent for `empty` and `not empty`
   and present otherwise; `slotArchetype`, `spec.extends`,
   `context.archetypes`, `context.extensions` and `context.start` each name a
   loaded `metadata.name`, and `appendTo` names a mapping of the extended
   model by its `name`, a dotted `parent.child` for a nested one
   (`extension-mapping.adoc` §Append); `metadata.name` is unique across the
   loaded set;
   `extension` methods appear only in `type: extension` files; `openehr:
   "$reference"` is mandatory on a `reference` mapping; `mappingCode` names a
   registered function; every path resolves against the Web Template or the
   FHIR element table at load. A file that fails any of these is refused with a
   diagnostic carrying file, YAML path, mapping name and model path.

Rejected: a schema-derived AST (the schema is too defective to derive from,
and it would inherit the `manual` and `hierarchy` holes); validating against
the published schema alone (22.4% of the corpus would be refused, including
the model mapping the first round trip uses).

**Keyword casing is an adjudication, recorded on the tracker.** The library
spells `unidirectional` values four ways (21 of 50 uses are not the documented
`openehr->fhir` and `fhir->openehr`) and the first-milestone model mapping
writes `$openEHRRoot` four times where the specification writes
`$openehrRoot`. The specification's own text is inconsistent in the same way
(`openEHRCondition` beside `openehrCondition`, `openEHR:` beside `openehr:`),
so "spec-exact case" is undefined by the source. YAML keys stay exact, because
the schema fixes them. Keyword values (variables, `unidirectional` values) are
compared case-insensitively, a value outside the documented set is refused, and
a test asserts both spellings pass and a third is refused. This is
FerroBRIDGE's own decision on a specification contradiction, reported upstream
with the library fixes it implies.

**Condition keys are plural, and the singular forms are accepted as aliases.**
The schema documents `targetAttributes` and `criterias` as arrays with OR
semantics across attributes; the reference engine evaluated only the first
attribute until 3.0.0 and carried singular `targetAttribute` and `criteria`
fields it has now removed, normalising the singular spelling at load. The
bridge's AST accepts both spellings, evaluates every attribute with OR, and a
test pins that a two-attribute condition matches on the second.

**A document-root `unidirectional` is refused; `spec.unidirectional` is the
documented form.** The published model schema defines `unidirectional` under
`spec` (`model-mapping.schema.json`, and `basics/main.adoc` §Direction), and
the bridge accepts it there as the file-wide default. The reference engine
also accepts the key at the document root (its 2.2.5 release); no pinned
schema defines that placement, and a closed root rejects it. The bridge
refuses it with a diagnostic naming the schema, so a corpus file that depends
on the engine extension is a recorded defect, never a silent pass.

### 4.3 Context resolution: one immutable program per (profile, template)

A context mapping plus its model mappings and extensions is compiled once into
an immutable program, validated in full at load, then interpreted per request.
The reference engine rebuilds its helper trees per composition and loads
extensions in database result order, so two runs can apply extensions in a
different order; nothing in the specification says which order is right. The
database literature (Kersten et al., PVLDB 2018, doi:10.14778/3275366.3284966)
finds neither compiled nor interpreted execution dominates, so the bridge takes
the separable win: lower once, interpret many.

**The ordering and collision rules, FerroBRIDGE's own where the specification
is silent:**

- Extensions apply in the order `context.extensions` declares them; within an
  extension, in file order. The compiler is a pure function of the file set.
- `add` appends to the model mapping. "Add methods can also overwrite prior
  methods to the same path" (`extension-methods.adoc` §Add) follows from that
  position and the top-down rule ("If two mappings are mapped to the same path
  with a cardinality of 0..1, the later one in the order will overwrite the
  first one", `basics/body.adoc` §Top down processing), so an `add` to the
  path of a model method loads and its value wins. An `add` whose name
  collides with an existing mapping is a load error, because `appendTo` and
  `overwrite` address a method by its name; the specification says nothing
  about a repeated name.
- `append` adds to the target's `followedBy`, which is the only thing the
  specification defines it to do ("To maintain readability the append is
  transformed into a followedBy"); an `append` carrying a `with` or a condition
  is a load error, never a silent replacement (the reference engine replaces a
  condition on append, which can widen a guard silently).
- `overwrite` replaces the mapping of that name; a missing name is a load
  error; two extensions overwriting the same name in one context is a load
  error.
- A duplicate `metadata.name` across the loaded set is a load error (the
  specification calls the name "a unique id"). The library's six files named
  `KDS_composition` cannot load together; the corpus test records that.
- `spec.extends`, `slotArchetype` and `context.start` resolve by
  `metadata.name` only, and `appendTo` by the mapping `name` inside the
  extended model. There is no directory scope in the specification and the
  bridge invents none.
- A `slotContext` (sub-contexts, #864) compiles the entered context's `start`
  into the parent program under that context's own extensions, against the
  parent's template, and skips a composition slot its `start` carries. A
  `scope: sub` context is never compiled as a program and its template is
  never fetched; the facade passes over, as a root, a Bundle entry a
  `slotContext` consumed through a `reference`.
  The entered context's `template.id` must be the template the parent's OPT
  1.4 states at the slot node (`C_ARCHETYPE_ROOT.template_id`); a different
  one is refused as a template mismatch, and a slot node that states none is a
  warning, because the rule cannot be decided there (#886).
- The `start` archetype is the one template node whose node id names it. A
  template specialises its root archetype and its operational template stays
  specialised (AM Release-2.3.0 AOM2, §3.6.4 `TEMPLATE` `Inv_is_specialised`,
  §3.6.6 `OPERATIONAL_TEMPLATE` `Specialisation_validity`), so the template
  root also carries every archetype its lineage names, and a composition
  model (`composition-element.adoc`) starts at it (#1550). An OPT 1.4 root
  carries the composition archetype as its own node id. An OPT2 root carries
  the template's own id (OPT2 master04 §Web Template Metadata), so
  `WebTemplateIndex` keeps the lineage beside it: the `parent_archetype_id`
  the OPT2 states, or the lineage a caller holding the template source passes
  (`WebTemplateIndex::with_root_lineage`), since `openehr-adl`'s `create_opt`
  writes an OPT that states no parent (master02). Ids are never rewritten.
  An OPT2 a CDR serves with no parent stated leaves a composition model
  unstartable there, refused as an unresolved archetype root. FHIRconnect
  v1.0.0 is silent on how a model's archetype matches a specialising root:
  our own design.
- A `slotArchetype` may name a model already on its chain (#1551): a CKM
  medication cluster's constituent is a medication cluster again
  (`CLUSTER.medication.v2` `at0138`). A program is compiled against the
  template's nodes, so the recursion is compiled along the template: it
  descends while the template carries a node, and inside a chain that has
  entered an archetype again a method whose first unreached step is an
  archetype root of the chain is left out, since no composition can hold a
  value there. Any other unreached place is refused. A re-entry at no place
  below the one the model was entered at can never end, and a chain that
  enters one model more than `SLOT_DEPTH_LIMIT` (8) times is refused
  (`fc-slot-depth`); the engine holds the same limit as a backstop.
  The template, never the mapping, sets the depth (coordinator ruling,
  2026-11-11): a method that slots an archetype the chain already holds is
  a recursion too, so the library's EEHRxF `eehrxf_lab_analyte`, which slots
  the analyte cluster into itself through `hasMember`, is left out at the
  first level a template such as `KDS_Laborbericht` does not nest the
  analyte, with no refusal. A path the template lacks at a level it does
  instantiate is still refused (`fc-unknown-template-node`).
  FHIRconnect v1.0.0 is silent on a recursive slot (`SlotArchetypes.adoc`):
  our own design.
- The version selectors the specification lacks (which `metadata.version` of a
  name loads; `spec.openEhrConfig.revision` against the OPT; `profile.version`
  against the instance; `template.sem_ver` against the OPT) are a refusal at
  load when they disagree, as the first pass decided. A missing `sem_ver` or
  `profile.version` is accepted, because the schema makes them optional, and
  the program records "unpinned". The library's own EEHRxF context declares
  `template.sem_ver: "0.1.0"` beside an OPT whose `sem_ver` is
  `9.0.0-alpha.1`; that file is a recorded load error, refused earlier at the
  dangling-reference rule (one of its extensions names no loaded mapping,
  #101), so compilation never reaches its selector, and the pair is pinned by
  an isolated test on the selector instead.
- A context is selected by the instance's `meta.profile` set membership on
  the FHIR side and by `template_id` on the openEHR side; `templateId` on the
  REST API (section 4.7) pins the choice when several contexts share a
  profile or a template, and an ambiguous selection without it is a refusal
  naming the candidates. A context whose resources another one creates over the
  same template is no candidate, and the outbound lane runs the enclosing one.

### 4.4 The interpreter: one engine, both directions

FHIRconnect declares its mappings bidirectional. Bidirectional transformation
theory gives the correctness property to build for: a lens is well behaved
when it satisfies GetPut (`put(source, get(source)) = source`) and PutGet
(`get(put(source, view)) = view`), and well-behaved lenses compose (Weber and
Ho, J Healthc Inform Res 2020, doi:10.1007/s41666-019-00065-0, applied to EMR
exchange). Two independently written direction functions are exactly the
duplicated logic that paper argues against.

**Decision:** one traversal engine with a direction parameter, over data-type
converters written once as lenses (`DV_QUANTITY` and `Quantity`,
`DV_CODED_TEXT` and `CodeableConcept`, `DV_DATE_TIME` and `dateTime` or
`Period`, the full matrix of the specification's data-type chapter). Direction
enters in three places only: conditions are evaluated on the input side only
(`fhirCondition` on FHIR to openEHR, `openehrCondition` on openEHR to FHIR, the
specification's rule); `unidirectional` markers skip a mapping in the other
direction; and the composition defaults apply inbound only. The data-type
matrix is where the cost is (the two value populators are 13% of the reference
engine), so it is table-driven and tested as a matrix, one case per cell per
direction.

The traversal rules, each pinned by the specification text or labelled as
ours:

- Top-down; a later mapping to the same `0..1` path overwrites an earlier one;
  a `0..n` path always appends; `0..n` into `0..1` takes the last element
  (<https://sevkohler.github.io/FHIRconnect-spec/build/site/FHIRconnect/v1.0.0/recurrence/main.html>).
- `followedBy` concatenates the child path onto the parent's and iterates once
  per parent occurrence. Occurrences are structured indices in the program,
  never a regular expression over a stringified path.
- `manual` paths inside one entry merge into one element; a `manual` entry and
  a `with` mapping writing the same `0..1` node follow the top-down rule
  (ours; the specification scopes the merge guarantee to "inside manual
  mapping method"). The reference engine's `manual` blocks with several
  nested paths overwrote themselves until 3.0.0; a test pins the merge.
- `../` and `^` are resolved at compile time against `$openehrRoot` and
  `$fhirRoot`. `^` is a prefix operator: `^` names the parent of the current
  FHIR anchor, `^^` its parent, and a `^` that would step above `$resource` is
  a load error. The reference engine does not implement `^` at all, so this is
  FerroBRIDGE's own pin of a one-sentence specification, and it is reported
  upstream as a request for a definition.
- `slotArchetype` recursion is cycle-checked over the whole chain, not one
  level.
- `hierarchy` `split` produces N resources from one archetype path; each
  further resource is bound as a created resource, whose id frames the
  occurrence positions (section 9).
- Type coercion is strict: a value that does not parse as the resolved RM leaf
  type or FHIR element type is a refusal, never a best-effort conversion (the
  specification delegates strictness to the vendor; this is the vendor's
  answer).
- **Date and time values keep their lexical form and offset in both
  directions.** openEHR partial dates stay lexical in `openehr-base`, FHIR
  primitives stay lexical in `fhir-types`, and the lens copies the offset it
  was given and never adds one. The reference engine re-rendered `dateTime`
  and `instant` in the server's zone and truncated fractional seconds until
  3.0.0 and 3.0.1; the matrix pins `Z`, `+00:00`, `+01:00` and sub-second
  precision as byte-identical round trips.
- **A pair the data-type chapter does not write is a load refusal.** An
  untyped mapping whose openEHR class has a row in the pair table and whose
  FHIR type that row does not hold is refused at load as
  `fc-unpaired-types`, naming file and line, and so is a data value mapped
  onto a resource root; a mapping that only runs out of openEHR may read a
  class through a row it inherits (`DV_CODED_TEXT.adoc`: "Inherits from
  DV_TEXT"). Each of these failed only on the first run that carried the
  element before (#1566).
- **A `reference` into a choice writes its `Reference` alternative.** A
  `reference` writes a FHIR `Reference` (`concept-type/Reference.adoc`), and
  FHIR names a choice by the type it holds
  (<https://hl7.org/fhir/R4/formats.html#choice>), so a `reference` whose
  `with.fhir` names a choice that admits `Reference` (`medication[x]`) writes
  `medicationReference`, as `as(Reference)` would. A choice that admits no
  `Reference` is refused at load as `fc-reference-into-choice` (coordinator
  ruling on #1546, 2026-11-10).
- **`$resource` in a slotted model is the root of the model's own
  `fhirConfig` type.** `basics/Variables.adoc` defines `$resource` as the
  "Path of the root resource", and `$archetype` names the root of the
  model's own archetype even when a slot enters it as a `CLUSTER`. So inside
  a slotted model whose `fhirConfig.structureDefinition` names no resource
  (a `BackboneElement` or a data type), `$resource` names the FHIR element
  the slot hands over, the slotting mapping's `$fhirRoot`; where it names a
  resource, `$resource` stays the enclosing resource. `$fhirRoot` stays the
  parent path of the previous mapping step (coordinator ruling on #1546,
  2026-11-10).
- **A slot the template leaves unfilled is ignored as an excluded node.**
  Model mappings "contain some mappings that are not part of the
  corresponding Profile/Templates", and "These are ignored and not executed"
  (`types-of-mapping-files/model-mappings.adoc` §Mapping 0..0 fields). A
  template that keeps an `ARCHETYPE_SLOT` open and fills it with no archetype
  of a given id holds no node of that archetype there. So a model mapping
  whose `with.openehr` names that archetype in the slot is left out with
  everything under it, with the same `fc-excluded-template-node` warning an
  excluded at-coded node gets (`person.v1.yml:20` and `:39` against
  `KDS_Person_Pseudonymisiert`). The slots come from the Web Template's
  closed attributes (`openehr-sdt`), and the slot admits the archetype by its
  reference-model class and its include and exclude patterns (AOM 1.4
  `ARCHETYPE_SLOT`). A path whose archetype no open slot there admits stays a
  refusal, and so does a method an extension contributes, since an extension
  is written for one template. A slot that re-enters an archetype on its
  chain ends silently where the template stops nesting it, as the recursive
  slot rule in section 15 says (coordinator ruling on #1546, 2026-11-11).
- **`instant` pairs with `DV_DATE_TIME`: our own design.** `DV_DATE_TIME.adoc`
  lists `dateTime` and `Period` and no `instant`. The R4 package's lexical
  form of `instant` is a strict subset of that of `dateTime`, so going into
  openEHR the value moves as a `dateTime` does, with no condition; going out
  of openEHR a `DV_DATE_TIME` that is not a valid `instant` is refused with
  the part it lacks (a full date and time of day, the seconds, or an
  offset). The specification is asked to list the pair.
- **`date` pairs with `DV_DATE_TIME`: our own design.** The page lists no `date`
  either. The lexical form of `date` is a strict subset of that of `dateTime`, so
  going into openEHR the value moves as it is. Going out, a value with a time of
  day is refused, since a `date` would lose it. The expiry of a medication
  (`CLUSTER.medication.v2`, `at0003`) is a `DV_DATE_TIME`, and FHIR gives a
  vaccine's as a `date` (#3088).
- **A `DV_PROPORTION` that is not a percentage is a refusal, not an invented
  extension.** FHIR `Quantity` cannot carry a denominator, so only a percent
  has a faithful representation. Its `magnitude_status` is the comparator, as
  `DV_QUANTITY.adoc` has it for a quantity, and `~` is refused. The reference engine now emits two extension
  URLs of its own (`proportion-denominator`, `proportion-kind`) and infers
  `|type` from the denominator on the way back. Neither URL is defined by any
  specification, so the bridge does not write them; a mapping that needs the
  ratio names a target that can carry it (`Ratio`, or a profile extension by
  canonical URL), and an unmapped non-percent proportion is a typed refusal
  naming the element. The gap is reported upstream (the specification's own
  open issue on date and proportion combinations is the place).
- **The identities of a record go out of openEHR: our own design (#2115).**
  The data-type chapter has no row for `LOCATABLE.uid` or
  `INSTRUCTION_DETAILS.instruction_id`, and no template node holds them, so
  the compiler admits `uid` below any `LOCATABLE` node (`$composition/uid`
  among them) and `instruction_details/instruction_id` below an `ACTION`
  (`rm::IDENTITIES`). A `UID_BASED_ID` reads as an `Identifier` that names
  the object across its versions: an `OBJECT_VERSION_ID` gives its
  `object_id`, a root with no extension is the `urn:uuid:` or `urn:oid:`
  value under the `urn:ietf:rfc:3986` system, a root with an extension is
  the extension's namespace, and an `INTERNET_ID` root, which has no URI
  form, is refused. A `LOCATABLE_REF` reads as a `Reference` of the one type
  the element admits, naming the version container by that identifier; its
  `path` has no counterpart. Both cells run out of openEHR only, since the
  CDR assigns the uids. The MPD project maps the composition uid to
  `MedicationRequest.groupIdentifier`, the `INSTRUCTION` uid to
  `MedicationRequest.identifier`, the `ACTION` uid to
  `MedicationDispense.identifier`, and the `ACTION`'s `instruction_id` to
  `MedicationDispense.authorizingPrescription`, which then names the
  prescription by the identifier its items share.
- PROGRAMMED mappings (`mappingCode`) are first-party Rust functions in a
  registry with a typed interface over the canonical model; an unknown code is
  a load error. The library depends on eight codes, six of them the Dosage and
  Timing gap the specification defers to its next version. **As built
  (#95):** `fhirconnect::engine::library::Library` is the registry. A
  function reads the whole FHIR element its mapping's `with.fhir` names and
  the canonical JSON at the openEHR ports it declares below the mapping's
  `with.openehr`; the compiler resolves every port against the template at
  load, so the engine parses no path for one, and a port onto a polymorphic
  `ELEMENT` holds one value node per admitted class. What each function reads
  and writes is our own design, since no specification defines the functions
  (`concept-mappings.adoc` §Programmed mappings leaves them to the vendor).
- **A skipped element is a first-class outcome, never silence.** The
  reference engine now threads an issue collector through both engines and
  reports skipped elements as `warning` and `incomplete` issues. FerroBRIDGE's
  default is stricter: an element the program cannot map is a refusal of the
  unit (section 9). What survives as a warning is the declared set (defaulted
  composition fields, `unidirectional` skips, fields the program lists as
  unmapped), and that set is asserted exactly by the round-trip tests.
- **A produced FHIR document is held to the base constraints a mapping can
  break before it leaves the engine** (#651). An error-severity constraint is
  "a rule that all resources must conform to" (R4 conformance-rules.html
  §2.1.0.6), and a context can produce a breach the decoder never reads: an
  `extensionUrl` manual whose `extensionValue` wrote nothing left a url-only
  extension on every KDS diagnosis read (#629, R4 `ext-1`). `to_fhir` checks
  the resource it maps and every resource it creates through
  `engine::invariant`, and a breach refuses the unit as
  `EngineError::Invariant`, naming the constraint key and the instance path,
  so the facade read and the operations lane both refuse it. **Decision:
  targeted structural checks, one per constraint key, starting with `ext-1`,
  rather than FHIRPath evaluation of the core constraints through
  `ferrobridge-fhirpath`.** The constraint expressions live in the core
  package's StructureDefinitions, which the server does not load at run time
  (the element table carries no constraints), and evaluating them per read
  would bring the profile validator's package set into the read path. A
  check is added when a mapping can produce its breach; holding output to the
  whole constraint set is the profile validator's job (section 4.9). No
  specification governs where the check runs: our own design.
- **A reference whose target is of another type is no input of the
  mapping** (#1888). A `reference` mapping names "the type of resource we
  want to initialize" in `resourceType` (FHIRconnect v1.0.0
  `types-of-mappings/concept-type/Reference.adoc`), and the specification is
  silent on an occurrence whose target is of another type. A repeating
  reference such as R4 `DiagnosticReport.performer` admits several, and a
  project maps one of them. Going into openEHR, the engine skips such an
  occurrence and records no read for it, as the engine "proceeds with the
  mapping" when it cannot use a target (`engine/references.adoc`). A caller
  that accounts for unread elements, as `eehrxf` does, then declares it. A
  reference the engine cannot read stays a refusal or a skip as before, and
  the openEHR-to-FHIR direction is unchanged. No specification governs this:
  our own design.
- **A start archetype the composition holds more than once maps one
  occurrence at a time** (#1254). FHIRconnect v1.0.0 does not say how a
  context binds then; the per-occurrence runs of a `hierarchy.split`
  (`HierarchyMappings.adoc` §split) are the analogy. `traverse::to_fhir_each`
  pins the program's root axes to each instance in turn and runs the whole
  program once per instance, the context's `openehrCondition` evaluated at
  that instance, so each occurrence is its own resource or not applicable.
  `traverse::to_fhir` maps the first instance and declares the rest as
  `Loss::UnmappedOccurrences`, so two entries are never mixed into one
  resource. A start archetype the template carries at several nodes has one
  root per node, walked in template order (section 9). No specification
  governs this: our own design.

### 4.5 The FHIR path model

`with.fhir` is both read and written, and `^` and `$fhirRoot` are not
FHIRPath, so a FHIRPath evaluator cannot be the engine. No crate in the Rust
ecosystem offers a bidirectional path model over FHIR JSON; every FHIRPath
crate is evaluation-only and dependency-heavy (33 non-optional dependencies in
the one with a published compliance figure).

**Decision:** a hand-written path model over the `fhir-types` `Value` tree,
guided by the element table: navigation by element name, choice-type
resolution (`onset` with `ofType(Period)` becomes the `onsetPeriod` key),
repeating elements as arrays, primitive extensions in the `_element` sibling
form (<https://hl7.org/fhir/R4/json.html>). The three FHIRPath forms the
mapping library uses on the read side (`ofType()` and `as()`,
`extension(url)`, `resolve()`) are implemented as path-model operations. A
general FHIRPath evaluator is not adopted; if a real mapping corpus needs one,
it goes behind a cargo feature. Every path expression is classified at load as
writable or read-only, and a mapping that would write through a read-only
expression is a load error: the reference CDR's connector let `where()` and
`first()` paths through and its reverse direction silently contributed nothing
(section 12).

### 4.6 The facade

- **Facade, never store.** FerroBRIDGE exposes a FHIR R4 REST facade (create,
  update, read, transaction and batch Bundles with `If-None-Exist` and
  `If-Match` conditional forms, <https://hl7.org/fhir/R4/http.html>) and maps
  each request onto CDR operations. It stores no clinical data of its own. The
  facade is chosen so a FHIR client sees one server; the FHIRconnect REST API
  chapter says the same from the other side ("A FHIRconnect engine is
  typically invoked from a FHIR facade rather than being one itself"), and
  FerroBRIDGE is both, with the engine surface in section 4.7 the facade
  calls in-process.
- **`GET [base]/metadata` answers a `CapabilityStatement`** naming exactly the
  resource types, interactions, operations and search parameters the loaded
  programs support (<https://hl7.org/fhir/R4/capabilitystatement.html>); a
  type with no loaded context is `not-supported`. The reference CDR's
  connector had no conformance statement and a client could not discover it.
- **Transaction is all-or-nothing, batch is per entry**, as R4 defines them. A
  transaction Bundle that cannot be mapped in full is refused with one
  `OperationOutcome` naming every failing entry and nothing is committed; a
  batch returns a per-entry outcome and counts failures. Each transaction
  entry is the interaction its `request` names (R4 http.html §3.1.0.11): a
  `POST` creates, a `PUT` updates the id its URL names, or the one resource
  its query finds (§3.1.0.4.3), inside the one CONTRIBUTION, a `GET` is
  answered after the writes (§3.1.0.11.2), and `DELETE`, `PATCH` and `HEAD`
  are refused with `405`.
- **Create ignores the body `id` and is conditional through `If-None-Exist`.**
  R4 create: "If an id is provided, the server SHALL ignore it" and the
  server "SHALL ignore the existing versionId and lastUpdated values"
  (<https://hl7.org/fhir/R4/http.html#create>), so every create commits a
  new composition, and a transaction `POST` entry follows the same rule (R4
  http.html §3.1.0.11.2: its id "is ignored; the server generates an id"); a
  client that must not duplicate a record sends `If-None-Exist`, or
  `request.ifNoneExist` on a transaction entry, honoured as R4 defines it
  (<https://hl7.org/fhir/R4/http.html#ccreate>); a `PUT` without `If-Match` on a resource the map knows is a
  version conflict check against the CDR's `ETag`. The reference CDR's
  connector created a new composition on every `POST` and had no update path.
- **Bundles are split by profile**, following the specification's engine
  chapter, with one correction: the chapter keys on `meta.url`, which does not
  exist in R4; the element is `meta.profile`, a list, so matching is set
  membership, not equality. A resource two mappings both need is a LINKED
  mapping. Its composition is committed before the composition that links
  it, because ITS-REST 1.1.0 gives a `CONTRIBUTION` version
  (`UPDATE_VERSION`) no `uid` and the CDR assigns a new composition's id:
  a probe run finds the linked resources, each is committed through the
  single-create path and selected by `meta.profile`, and the final run
  writes `ehr:/<ehr_id>/compositions/<versioned_object_uid>` into
  `LINK.target`; a refused linking commit names the linked composition it
  left, and a Bundle entry's link to a resource is refused, since a
  transaction is one `CONTRIBUTION` (#94; our own design). A `link` side
  may also be the resource an enclosing `reference` entered (`$fhirRoot`
  inside it): going out of openEHR its target becomes the reference that
  mapping writes and no copy of the resource is created, and any side that
  names no resource is refused at load as `fc-link-side` (#1695). A reference a transaction entry makes to another entry resolves
  to that entry by `fullUrl` or `<Type>/<id>` first (#753). A reference the
  request does not carry is resolved as the references chapter recommends, and one whose resource is
  absent (off the allow-list, unknown to the identity map, or answered
  `404` or `410`) is a declared skip: "If not possible, the engine proceeds
  with the mapping" (`engine/references.adoc`), which the engine records as
  a `Loss::Skipped` warning, never a silent nothing (#224). A fetch that
  failed (no answer, another status, or a body that is not the referenced
  resource) refuses a request whose mapping reads the reference with a
  `502` carrying the upstream status, because `engine/Fail.adoc` asks that
  "either all data should be mapped, or the mapping should fail" and an
  upstream failure is never an absence (#94). A relative
  reference, or one under the facade's own base, is read through the
  identity map and the CDR; an absolute one is fetched only from a base on
  the `[facade.references] fetch_bases` allow-list (empty by default, so by
  default nothing is fetched and no client can make the bridge call a URL it
  names), through one `ferrohealth-smart` `OutboundClient` with redirects
  refused, a timeout and one try, `max_depth` levels and each literal
  resolved once, every fetch logged by type, id, base and upstream
  status. No specification governs that policy: our own design.
- **A read-side Bundle is well formed.** One entry per composition per
  resource type (two programs over one template do not double an entry), a
  unique `fullUrl` per entry, `entry.search.mode`, `Bundle.total` as the
  total number of matches or absent, `link[self]` and `link[next]` when
  paged, deterministic ordering by composition commit time then version uid,
  and `Content-Type: application/fhir+json` on every response. Each of these
  is a defect the reference CDR's connector shipped (section 12) and each is
  a wire test here.
- **Requests speak FHIR media types.** `application/fhir+json` is accepted and
  produced; `application/json` is accepted; anything else is `415`. A
  malformed `_count` is `400 invalid`, never ignored.
- **`Composition/$document` answers a document Bundle.** `GET
  [base]/Composition/[id]/$document`, and the type-level form with `id`
  (R4 `OperationDefinition` `Composition-document`), reads the Composition as
  a read does and answers a Bundle of `type` `document`: an `identifier`
  derived from the composition version, the assembly `timestamp`, entry 0 the
  Composition and then every resource the context's outbound run creates,
  each with its read URL as `fullUrl`. The assembly is our own design
  (`facade::document`); `persist=true` and `graph` are refused, never
  ignored. A context whose start is a composition model binds the composition
  itself as its one entry, under the path `/`. The document answers in FHIR
  XML when asked, as MHD Retrieve Document [ITI-68] requires (ITI TF-2:
  3.68.4.1.3).
- **A draft never leaves as finished (#3248).** A version in the state
  `incomplete` or `abandoned` (openEHR RM 1.1.0 Common, §Version Lifecycle) gives
  way to the nearest version below it that is neither, on every way out
  (`cdr::drafts`); a gap in the trunk's numbers is a deletion and ends the
  search. A draft alone goes out as a type whose R4 `status` has `preliminary`
  or `draft` (`facade::draft`), and is held back and named otherwise; an abandoned one is
  held back always. The state comes with
  the version read. A search has to know every draft in the scope of a
  declaration, whatever the draft still holds. Within named patients or ids a
  query that binds no node takes the drafts in beside its matches and reads the
  state of each row, so one query answers both; a query that binds a node, a
  page past the first, a page that ends early, a count and a search over every
  patient ask for the drafts in a query of their own, beside the first where it
  can be. Every change of a stored composition reads the version
  it follows in one place (`Ingest::latest`), which refuses a draft with a
  `409`, and so does the move of a misfiled composition. No specification
  says which version such an answer takes: our own design.
- **The facade is the IHE MHD 4.2.3 Document Responder behind `[facade.mhd]`.**
  ITI-66, ITI-67 and ITI-68 are each Required (ITI TF-1: Table 33.1-1). A
  `DocumentReference` is the `eehrxf` Annex III description of the document
  `$document` assembles from the version given of a composition of a
  Composition context, under the Composition's id, its
  `content.attachment.url` the `$document` URL. A `List` is a SubmissionSet,
  one per CONTRIBUTION that committed such a version, our own design. Every
  parameter the Responder SHALL process matches the element the description
  fills, an empty element matching nothing; an unsupported parameter is
  ignored (ITI TF-2: 3.66.4.1.2, 3.67.4.1.2) and named in the searchset, and
  refused under `Prefer: handling=strict` (R4 `search.html`). Both answer in
  FHIR JSON or XML (`facade::mhd`).
  The `CapabilityStatement` instantiates `IHE.MHD.DocumentResponder` and
  lists no `Binary` read, which that statement lists: ITI-68 retrieves the
  document at `DocumentReference.content.attachment.url`, whatever URL it
  names (ITI TF-2: 3.68.4.1.2), and an R4 server "may actually implement a
  subset of the capability statement it claims to implement" and states
  its full capability details (R4 `CapabilityStatement.instantiates`). The
  facade serves the document only at `$document`, so a second copy under
  `Binary` would add a URL no description names.
- **`Patient/$summary` answers the patient summary, validated before it is
  served.** `GET [base]/Patient/[id]/$summary` (HL7 IPS 2.0.1,
  `OperationDefinition/summary`) reads the patient through the `Patient`
  party context, and `GET [base]/Patient/$summary?identifier=` from the
  identity source over ITI-78, and every current composition of the patient's EHR that can
  hold an entry of the summary, whatever its template (`eehrxf::record`),
  as the caller (the onward exchange carries a patient's token to the CDR),
  maps them through the `eehrxf` EPS project, translates each code in no
  preferred system on the terminology server, and writes the IPS 2.0.1 form,
  or the HL7 Europe Patient Summary form that `profile` names. The document
  is validated in process by `ferrobridge-validator` over the configured
  packages and an invalid one answers `422`, never served. In the IPS form a
  section with no entry is `unavailable`, and `nilknown` only where the record
  states it; the HL7 Europe
  form writes the HL7 Data Absent Reason codes `unknown`, `unsupported` and `as-text`,
  the code system draft EEHRxF Annex IV binds a patient summary section's
  `emptyReason` to. A `patient/` token launched for another patient answers
  `404` with no CDR call. Apart from the Annex IV binding, all of it is our
  own design (`facade::summary`, decided for FerroHEALTH/FerroEHR#6419).
- **`$validate` is a dry run that commits nothing.** `POST [base]/{type}/$validate`
  runs the full inbound path (program selection, mapping, composition build,
  the CDR's own template validation through a commit the bridge never
  finalises, or the CDR's validation operation where it offers one) and
  answers `200` with an `OperationOutcome` whose issues are `information`
  when the resource would commit and `error` with the validator's message
  verbatim when it would not. The operation-level statuses mirror the create
  path (no program, out of scope) so the dry run cannot lie about the door it
  models. The test proves "commits nothing" by counting versions before and
  after, the only honest proof.
- **Search is unspecified** by FHIRconnect ("does not focus specifically on
  AQL and FHIRsearch"). FerroBRIDGE's search is its own design, built after the
  round trips: an AQL projection per resource type declared beside the context
  mapping, executed over `POST /query/aql`, with the `CapabilityStatement`
  stating exactly which search parameters each resource supports and refusing
  the rest with an `OperationOutcome`. `patient` and `_id` are distinct
  parameters and a subject is verified, never echoed. Labelled as
  FerroBRIDGE's extension wherever it appears. As built (#98): the
  declaration is a `<name>.search.yml` file in the mapping tree naming one
  context, its subject parameters, its `token`, `string` and `date`
  parameters, each with the node it is read under (an RM class and an
  archetype id) and a path relative to it, and a configured total order; the
  facade writes the `SELECT`, the `FROM EHR e CONTAINS VERSION
  v[LATEST_VERSION] CONTAINS COMPOSITION c` without the drafts, one `CONTAINS <CLASS>
  n<i>[<archetype>]` per parameter occurrence read under a node, and the
  template condition itself, so the paths of one occurrence read one node
  (a token's code and system are one coded value's, #526) and a declaration
  contributes paths only, every value bound as an AQL parameter. A path that
  crosses a node the Web Template lets occur more than once below the bound
  one is refused at load. Rows are grouped by version uid, each entry of
  the context's archetype is answered once, and the total counts entries
  (#530, #658) with one AQL count where that count agrees with the answer
  (#661). An entry whose context splits it with `create: resource` answers
  every resource the split creates beside its own, each once, a page and
  the total count those resources, the count reads the rows, and an `_id`
  naming a created resource answers it alone (#731). One resource type
  answers one parameter set, and two declarations of one type over one
  template are refused at load. A `token` the mapping writes as a constant
  is declared `fixed` with its one coding and compared without a query, and
  an `include` list names the standard reference parameters `_include` may
  follow to the resources the match's own run creates, each answered once
  with `search.mode` `include` (R4 search §3.1.1.5.4; the IHE QEDm 3.0.0
  PCC-44 category and `_include` searches, #2087). A parameter outside the set is refused unless the client
  sends `Prefer: handling=lenient` (R4 search §3.1.1.3); an unsupported
  modifier is always refused (§3.1.1.4.4); `_count=0` answers the total
  alone, as R4 treats it as `_summary=count` (§3.1.1.5.3). The one chain
  (#492) is `<subject parameter>.identifier` (§3.1.1.4.15), behind
  `[facade.identifier_search]`: a configured demographic AQL query, the
  Cadasto experimental AQL demographic extension (#480), resolves the
  identifier to every party that carries it, each uid a patient's logical
  id whose EHR the subject link finds. No party matches nothing, and two
  match the resources of both, because a bare value matches "irrespective
  of the value of the system property" (§3.1.1.4.10). The
  `CapabilityStatement` documents the chain on each subject parameter while
  it is on (our own design).
- **The draft EEHRxF Annex X groups are served as resources** (draft act
  Art 7(2)) through the `eehrxf` Annex X project: one context per group
  over FerroBRIDGE's patient summary and EHDS record templates, each with
  the profile HL7 Europe Base and Core 2.0.1 gives the group and the IHE
  QEDm 3.0.0 PCC-44 searches of its option as a search declaration beside
  it (#2087). A date search may read `ACTION.time` and `HISTORY.origin`,
  which the RM defines and the Web Template leaves out, and a string search
  `EVENT_CONTEXT.location`. Two contexts of one type may share a template
  when each starts at an archetype of its own. A context whose mappings all
  run openEHR to FHIR, such as the Location derived from an encounter's
  context, is read-only: a write answers `405`. A `Consent` search without
  `scope` answers the access directives and then the mapped advance
  directives (scope `adr`) as one paged searchset, a `scope` picks the
  lane its code names, and a read reaches the access directives for their
  64-hex-digit id and the mapped lane for any other. A `patient-eu-core` party
  write refuses an identifier without a type, as draft Annex X gives
  `EHDSPatient.identifier.type` 1..1. Each of these is FerroBRIDGE's own
  design.
- **Status codes are mapped as types**, from the ITS-REST outcome to the FHIR
  outcome, in a table that is FerroBRIDGE's own design with both sides cited
  and every row pinned by a wire test: a CDR `422` (template validation) is a
  facade `422` with the CDR's `validationErrors` in `issue.diagnostics`
  verbatim; a CDR `412` is a `412` with the current `ETag`; a CDR `404` on a
  deleted composition is a `410`; a CDR `401` propagates `WWW-Authenticate`
  and is never turned into a `403`; a CDR `405` or `415` is a facade `500`,
  because it means the bridge chose a call the CDR does not offer; any CDR
  `5xx` is a `502` carrying the upstream status, never an empty Bundle. A
  composition the CDR answered and the engine refuses to render on a read,
  vread or search is a `500` with `issue.code` `processing` naming the
  refusal and never a value (#831): the client sent no content and cannot
  fix it (R4 http.html §3.1.0.4), while a write whose posted content the
  engine refuses keeps its `422`. A
  disabled facade has no route, so it answers `404`, never `403`: capability
  is not authorisation.
- **Two error vocabularies never mix on one wire.** Everything the facade
  authors is an `OperationOutcome`; an upstream openEHR error body
  (`{error, message, validationErrors}`), or the RFC 9457 problem details a
  CDR answers in its place (`title`, `detail` and the `errors` violations), is
  carried inside `issue.diagnostics` and never returned raw.

The inbound path, as one create:

```mermaid
sequenceDiagram
    participant C as FHIR client
    participant F as Facade
    participant P as Program (compiled)
    participant T as Terminology server
    participant I as Identity store
    participant D as CDR (ITS-REST)
    C->>F: POST /Condition (application/fhir+json)
    F->>F: media type, structural validation, meta.profile set
    F->>P: select program by profile (templateId pins ties)
    F->>I: source id and versionId seen before?
    alt known source
        I-->>F: composition uid: this is an update
    else new source
        I-->>F: none: this is a create
    end
    P->>T: $translate, $lookup for external codes (before any build)
    T-->>P: typed outcomes (a failure refuses the unit)
    P->>P: map, apply composition defaults, record FEEDER_AUDIT
    P->>P: re-read through the strict RM reader
    F->>D: resolve or create EHR (configured policy), POST or PUT composition, Prefer explicit
    D-->>F: 201 or 422 with validationErrors
    F->>I: record ids (entry uid or hash), versionId
    F-->>C: 201 Location (FHIR URL), or OperationOutcome with the validator text verbatim
```

### 4.7 The FHIRconnect REST API: `$tofhir` and `$toopenehr`

The REST API chapter (`engine/rest-api.adoc` with the FSH operation
definitions under `rest/`, merged as specification pull request #93 and read at
the specification commit section 2 pins) defines two FHIR operations against the service base, both `POST`, both pure
transformations that change no server state:

- `POST [base]/$tofhir` takes a `Parameters` resource whose `composition`
  parameter carries the openEHR composition as a JSON string (canonical or
  FLAT; FLAT requires `templateId`) and an optional `context` group
  (`ehr_id`, `patient`, `who`, `onBehalfOf`), and answers a `Bundle` of the
  mapped resources plus an engine-generated `Provenance` on every run, with an
  `OperationOutcome` entry for warnings. **As built (#1271):** a composition
  holding the context's start archetype more than once answers one resource
  per occurrence through `traverse::to_fhir_each` (section 4.4), and the
  occurrences the condition does not admit counted; no specification governs
  this: our own design. Of several contexts over the template, each one runs whose
  start archetype the composition holds and whose condition admits it, and two that
  map one entry refuse the call (#3774), and the entries that none of them starts at or reads are
  counted by archetype (`Loss::Uncovered`): our own design. **As built (#1276):** a resource without an id from
  the identity seam or the mapping takes the deterministic id
  `engine/id-management.adoc` §Deterministic IDs recommends, "a hash of the
  Composition UID and the Entry Path": `fhirconnect::engine::identity`
  hashes the composition's `object_id` and the entry path
  `WebTemplateIndex::entry_path` names the occurrence by, the id the facade
  gives the same occurrence (section 9).
- `POST [base]/$toopenehr` takes a `Bundle` and `templateId` and `format`
  (`canonical`, the default, or `flat`), and answers `Parameters` with the
  composition string and an optional `outcome`.
- The chapter defines `application/openehr+json` for the openEHR payload and a
  direct, un-enveloped form (`POST [base]/tofhir` with the composition as the
  body) that is explicitly outside the FHIR implementation guide.

**Decision:** FerroBRIDGE implements both operations and the direct form, in
the FHIR round-trip release ahead of the facade's own create and read
(section 14), because they are the specification's own conformance surface
for exactly the transformation the round trip proves, they need no CDR, and
they are what an external facade or a test harness calls. The facade of
section 4.6 is a client of the same in-process engine, so the two surfaces
cannot disagree. Three pins on the chapter, two of them FerroBRIDGE's own
where the chapter leaves room:

- **Strictness is the default, and the `outcome` parameter is where the
  declared set goes.** The chapter says a partial result "MAY be returned
  together with issues" and points at the strictness chapter. FerroBRIDGE
  answers a failed mapping with an `OperationOutcome` and no composition (or
  no Bundle), and a successful one with the declared set of defaulted and
  skipped elements as `information` and `warning` issues, so a caller can
  never mistake a partial composition for a complete one.
- **`context.patient` is honoured as the chapter states it** (the caller's value
  takes precedence; the engine never requires it; a call that omits it
  resolves the subject through the identity map). A Bundle that references
  more than one subject is a refusal, not the reference engine's warning: one
  Bundle maps to one composition, and a mixed-subject Bundle cannot be one.
- **The `context` fields are a fixed list, and any other is refused.** The
  merged chapter says so in as many words: "The `context` fields above are a
  fixed list: this specification defines no others, and an engine MUST reject
  a call that supplies one" (`engine/rest-api.adoc` §$tofhir Input). The
  contract refuses an undeclared part with a `structure` issue, and a test
  asserts it. The chapter merged with no change to its FSH operation
  definitions or its worked examples against the head the bridge first
  implemented (`2bf2a2fe`); its prose on resolving the patient was shortened
  with its three normative bullets unchanged

```mermaid
sequenceDiagram
    participant H as Facade or harness
    participant O as $tofhir
    participant P as Program
    participant W as Web Template index
    H->>O: POST /$tofhir Parameters{composition, templateId?, context?}
    O->>O: canonical or FLAT (FLAT needs templateId), FLAT converted at the edge
    O->>P: select program by template_id and profile
    P->>W: resolve every mapping path (pre-resolved at load)
    P->>P: traverse openEHR to FHIR, lenses, unidirectional skips
    alt an element cannot be mapped
        P-->>O: typed refusal naming the element
        O-->>H: OperationOutcome, no Bundle
    else success
        P-->>O: resources, the declared set (defaulted, skipped)
        O->>O: add Provenance (agent.who from context or the device)
        O-->>H: Bundle with resources, Provenance, OperationOutcome of information and warning issues
    end
```

### 4.8 Profile targets

The European Health Data Space regulation (Regulation (EU) 2025/327,
<https://eur-lex.europa.eu/eli/reg/2025/327/oj>) fixes six priority
categories of personal electronic health data (Article 14 and Annex I: patient
summaries, electronic prescriptions, electronic dispensations, medical imaging
studies and reports, medical test results including laboratory reports, and
discharge reports) and requires them in the European electronic health record
exchange format (Article 15), whose content the Commission fixes by
implementing act. The regulation applies from 2027-03-26, with the exchange
obligations phased by category group from 2029-03-26 and 2031-03-26
(Article 105). The implementing act for the format is a planned initiative
(`PLAN/2026/837`, published 2026-03-30, adoption due 2027-03-26). Its
draft was published for feedback on 2026-11-23 (Have your say initiative
17512, vendored under `docs/specs/ehds-eehrxf-draft/`): **the draft is the
authority for the data sets** (Annexes III to X) and **the Xt-EHR models
1.0.0 are the logical model the `eehrxf` crate reads** until the
implementation guide the draft's Art 9 promises for 2027-10-31 is
published. `eehrxf::draft` crosswalks every annex element to its Xt-EHR
element, and where the two differ the draft leads. Its Art 6 is the coding
rule the component follows: a code goes out as recorded, a translation the
terminology server states `equivalent` or `equal` is added beside it with
the concept map that made it (`elementSource`) and its equivalence in the
translator's record, and a code no map covers goes out with its English
designation from `$lookup` when the content is not in English, the gap
counted. Value maps come only from the terminology server. The draft names no
profile package, so **no profile version is legally pinned**, and every
target below is a candidate, never a conformance claim. The HL7
Europe implementation guides are the current best proxy for the format, and
every category has an R4 line, so the R4 pin costs nothing (read 2026-09-12
from each guide's `package-list.json` and `ImplementationGuide` resource):

| Target | Package | Version, status, FHIR | Order and reason |
|---|---|---|---|
| HL7 Europe Base and Core | `hl7.fhir.eu.base` | 2.0.1, STU 2 active, R4 4.0.1; pinned at 2.0.1 for the profile validator, with 2.0.0 (2026-04-27) beside it because EPS 1.0.0-ballot depends on that version | first: Laboratory, MPD and EPS all depend on it; the profiles every other guide reuses (`patient-eu-core`, `practitioner-eu-core`, `organization-eu-core`, `composition-eu-core`, `condition-eu-core`, `medicalTestResult-eu-core`) |
| HL7 Europe Laboratory Report | `hl7.fhir.eu.laboratory` | 2.1.0, active, R4 (2026-10-16) | second: the one category with a published non-ballot profile set, a published model map from the EHDS logical model, and an openEHR artefact already in the FHIRconnect library (`EHDS - Laboratory report.opt`, the `eehrxf_lab` context, pinned at Laboratory 0.1.1); upgrading that context is the cheapest first EU round trip |
| HL7 Europe Medication Prescription and Dispense | `hl7.fhir.eu.mpd` | 1.0.0, STU 1 active, R4 (2026-05-11) | third: four profiles, covers both prescriptions and dispensations, the earlier obligation date |
| HL7 Europe Patient Summary | `hl7.fhir.eu.eps` | 1.0.0-ballot, draft, R4 (2026-06-06); declares conformance with IPS 2.0.0 while IPS is at 2.0.1 (STU 2, R4, 2026-06-19) | pinned at 1.0.0-ballot for the profile validator, with IPS 2.0.0 as its package declares; no context mapping targets it yet: the canonicals are stable enough to design against, the constraints will move before STU 1 |
| HL7 Europe Imaging Report | `hl7.fhir.eu.imaging` | 1.0.0-ballot, draft, R4 (2026-03-16); key-image selection profiled on `Basic` because R4 has no `ImagingSelection`; depends on `ihe.iti.mhd` and `fhir.dicom` | fifth: FerroBRIDGE's imaging project maps `DiagnosticReportEuImaging` and `ImagingStudyEuImaging` over FerroBRIDGE's imaging report template (the "Imaging report template" decision row), and `eehrxf::document` assembles the `BundleReportEuImaging` around them (#1326); the full validation waits on the cross-version and version-range dependencies of its closure |
| HL7 Europe Hospital Discharge Report | `hl7.fhir.eu.hdr` | 1.0.0, R4 (2026-10-16), on Base 2.0.1 and IPS 2.0.1; read 2026-10-28 from its `package.json`, pinned with the `eehrxf` crate (#1314), which holds its crosswalk; it replaced 0.1.0-ballot (2025-06-03) on superseded Base 0.1.0-ballot, Laboratory 0.1.1 and IPS 1.1.0 | no context: no template carries a discharge report, a corpus gap |

**The R4 profile validator's package set** is pinned ahead of any mapping
(#435): EPS 1.0.0-ballot, EU Base 2.0.1 and IPS 2.0.1, with every package
their `package.json` files name, transitively, at the version each dependent
names (`docs/VERSIONS.md` "Profile packages"), and HDR 1.0.0 with its closure
(#1600). The 37 package versions, about 970 MB unpacked, are fetched at
build time into the ignored `docs/specs/fhir-packages/` and never committed;
only each `PROVENANCE.md` is. `hl7.fhir.r4.core` 4.0.1, which every R4 one of
them names, is read from the generator's committed tree. The set is read in
the FHIR version its core dependency fixes for the whole tree (FHIR
6.0.0-ballot4 packages.html 2.1.10.3); a dependency of another release,
HDR's R5 `xtehr.eu.ehds.models`, is held and never read, and a canonical only
it defines is refused, which is our own design where that text is silent.
Pinning a package there is no conformance claim:
the reasoning above still holds until the implementing act is adopted.

**What the mapping library targets today** is the German core data set: 12
contexts over seven Medizininformatik-Initiative modules, all at profile
version 2025.0.0, each module since moved (2025.0.1 to 2026.0.3). The
specification names the EU format as the intended second target ("transforming
data from the german-core dataset (KDS) to the EEHRxF FHIR-profiles and
back"), and a FHIRconnect v1.0.0 context addresses a profile by canonical URL
and version with no grammar change; what it cannot express is an R5 target
(`spec.version` is the enum `["R4"]`), and no EHDS-category guide is R5-only.

**Progress.** The first EU context targets `condition-eu-core` 2.0.0 over
the published `KDS_Diagnose` template, whose diagnosis and qualifier
archetypes are CKM's: the published model mappings load verbatim, and
FerroBRIDGE's extensions under `projects/ferrobridge/eu_condition` add the
profile's `assertedDate` and `onsetDateTime` slices and its canonical, and
leave out the KDS ICD-10-GM, Diagnosesicherheit and Lebensphase branches.
Its round trip asserts the code, both slices and the two status bindings
(#116). `patient-eu-core` 2.0.0 follows over the published `KDS_Person`
template (its person, structured name and address clusters are CKM's),
loading the KDS person chain with a gender extension that names the EU
profile and leaves out the German gender-amtlich extension; its round trip
asserts the required name and birth date. Laboratory Report 2.1.0 follows over
`ferrobridge_laborbericht.v1.0.0`, the published `KDS_Laborbericht` template
with the composition's Comment (`at0007` of `COMPOSITION.report-result.v1`
revision 1.1.0) added (#2438), which carries the CKM laboratory result,
analyte and specimen archetypes: the mapping library's own `eehrxf_lab`
context targets Laboratory 0.1.1, names a `sem_ver` its template does not
carry, and its template does not parse strictly (#1235), so it is recorded as
refused. FerroBRIDGE's context maps the result OBSERVATION to a
`DiagnosticReport-eu-lab` that references one `Observation-resultslab-eu-lab`
per analyte (a profile derived from `medicalTestResult-eu-core`) and one
`Specimen-eu-lab` per specimen; the KDS template keeps the report status in
the composition's `other_context` bound to the R4 `diagnostic-report-status`
value set, which a `manual` table carries, because a FHIR `code` cannot
convert to a DV_CODED_TEXT. The profile's required
`DiagnosticReportCompositionR5` extension references a `Composition-eu-lab`,
which the document context of the next step writes. Medication Prescription
and Dispense 1.0.0 follows over FerroBRIDGE's own medication template
(`crates/eehrxf/templates/ferrobridge_medication.adlt`), an
encounter COMPOSITION holding one `INSTRUCTION.medication_order.v3` and one
`ACTION.medication.v1`, whose template overlays fill the medication,
therapeutic direction, dosage and daily timing slots with the published CKM
archetypes (`scripts/vendor/ckm-medication.sh` vendors the seven at one CKM
mirror commit). The suites build its ADL 2 operational template at test time,
and a node under an overlay carries the published archetype's id. The
prescription context maps the order to a `MedicationRequest-eu-mpd`, the
dispense context maps the ACTION at its careflow step at0003 "Prescription
dispensed" to a `MedicationDispense-eu-mpd`, each references a
`Medication-eu-mpd` built from the medication details, and the dosage is a
`Dosage-eu-mpd`; the round trips assert each profile's elements.
`medicalTestResult-eu-core` follows over the same `KDS_Laborbericht`
template: the laboratory test result is the Observation, with each analyte a
member `Observation-resultslab-eu-lab` it references, and the result's status
travels through the codes the R4 diagnostic-report-status and
observation-status code systems share. `Composition-eu-lab` is a document
context over the same template whose `start` is a FerroBRIDGE composition
model, which FHIRconnect's composition chapter lets a context start at
without a composition slot: one section carries the test's code and
references the `DiagnosticReport-eu-lab`, whose status and identifier it
reads out of openEHR only, since the Composition writes those nodes going in.
The facade's `Composition/$document` assembles the document `Bundle` from
that context without claiming `Bundle-eu-lab`. The claimed laboratory
document is the `eehrxf` crate's: its document assembly holds the
`Composition-eu-lab` and the `DiagnosticReport-eu-lab` to one another, and it
maps openEHR content through these contexts in its `openehr` feature (#1324).
The contexts stay in the FHIRconnect path, because `eehrxf` runs FHIRconnect
contexts as its input and authors none (decision on #116, 2026-10-28).

**Decision:** profile mappings are authored in this repository, in the
specification's own customisation mechanism (a context and its extensions per
target), one target at a time in the order above, each with a round-trip test
that asserts the profile's own elements and never a free-text sink. The
reference CDR recorded the decision to author no profile mapping itself (its
issue #3206) with two reopen triggers: the implementing act adopted, or
FerroBRIDGE shipping its first round trip. The second trigger is this
project's third release, so the obligation lands here, and the readiness
matrix the CDR publishes per category (committed template, target profile,
transform proven) is generated here from committed metadata
(`docs/ehds/readiness.toml`) into the book's EHDS readiness page, by a test
that fails when a template, a context or a round-trip test a row names is
gone. Two
categories (dispensations, discharge reports) have no template in the openEHR
international CKM, which publishes no EHDS template today; that is a corpus
gap recorded as such. The one exception is the medication template above
(owner ruling on #116): FerroBRIDGE authors a template over published CKM
archetypes only, never a new archetype, so the archetypes stay the community
models, and the readiness matrix names the template as FerroBRIDGE's. The
owner ruling on #116 of 2026-11-06 extends the exception to discharge and
imaging reports: FerroBRIDGE's discharge report template specialises the CKM
transfer of care summary, and the `eehrxf` HDR project maps it to
`composition-eu-hdr`, its context to `encounter-eu-hdr`, the problems of
its diagnostic summary to `condition-eu-core`, its significant procedures to
`procedure-eu-core` and its discharge medications to
`medicationRequest-eu-core` (the "Discharge report template" row of the
decision table). No openEHR
Foundation position on the exchange format was found, and no HL7 Europe guide
or Xt-EHR deliverable references openEHR; the library's laboratory OPT is the
one concrete openEHR-to-EEHRxF artefact.

### 4.9 Profile validation

FHIR R4 lists what validating a resource checks: structure, cardinality,
value domains, coding bindings, invariants and the rules of profiles
(<https://hl7.org/fhir/R4/validation.html> §7.5, informative). The FerroHEALTH
products that receive FHIR content need all of it against the profiles the
content claims, FerroFED first with the HL7 Europe patient summary, and the
family had no validator (#432).

**Decision: validation lives in FerroBRIDGE**, as the published crate
`ferrobridge-validator` (owner direction 2026-10-15, on FerroFED#808). The
bridge already holds the generated FHIR model, the element table, the
terminology client and the FHIRPath evaluator a validator is built from, and
FHIR belongs here; a consumer pins the crate.

**Profiles are read at run time, never generated.** A profile set is data
that changes per deployment and per guide version, so the validator reads
FHIR packages offline from `.tgz` files or unpacked directories
(<https://hl7.org/fhir/packages.html> §2.1.10), refuses a set whose
manifests name a dependency it does not hold, and resolves a canonical by
`url|version`, or by `url` alone to the latest version
(<https://hl7.org/fhir/R4/references.html#canonical> §2.3.0.5). Each
StructureDefinition decodes into the generated `fhir_types::r4` model, so the
profile is never modelled twice, and the validator reads its `snapshot`
(profiling.html §5.1.0.9: "StructureDefinition resources used in operational
systems should always have the snapshot view populated"); a profile without
one is refused by name. The instance is the lexical `Value` document, walked
over the R4 element table for its base structure and held to the snapshot
for the profile's constraints. The lexical form of a primitive is the `regex`
extension of its own definition in the package set: the regexes are
informative (datatypes.html §2.24.0.1), and the package form is the one the
version publishes.

**FHIRPath is the hand-written `ferrobridge-fhirpath`** (#436): invariants
are FHIRPath expressions (conformance-rules.html), no FHIRPath crate was
adopted (section 7), and the evaluator's seams (`resolve()`, `memberOf()`,
`conformsTo()`) are where the validator supplies Bundle resolution, the
terminology client and the package set.

**Nothing is passed in silence.** R4 defines no validator messages, so the
message ids are the crate's own vocabulary; the report converts into an R4
`OperationOutcome` (<https://hl7.org/fhir/R4/operationoutcome.html>), and
every constraint the validator meets and cannot evaluate is an issue of its
own, a `warning` of type `not-supported`. The foundation (#437) carries the
package set, the issue model and the structural checks; slicing (#438),
invariants (#439), bindings (#440) and Bundle and entry profiles (#441) fill
in what it lists as unevaluated, and agreement with the HL7 FHIR Validator,
prior art and never the oracle, is #442.

**Slicing reuses the walk** (#438, profiling.html §5.1.0.10 to §5.1.0.14). A
discriminator path is parsed by the `ferrobridge-fhirpath` parser and held
to the simple subset (fhirpath.html §2.9.2), accepting both `ofType()` and
`as()` because R4 names each in a different place (#443). A `profile`
discriminator, and slicing with no discriminator, validate the item against
each candidate slice in a walk of its own; an item matched to a slice is
then walked against the slice's sub-tree of the snapshot. `resolve()` goes
through a resolver seam, filled today by contained resources and by Bundle
resolution with #441, and an item whose discriminator cannot be decided is
named unevaluated and placed in no slice, never counted as a non-match. The
codes of a required binding are read from a value set the package set
enumerates; anything needing an expansion beyond that is named, and
bindings proper stay with #440. Where R4 is silent (an item matching two
slices, an item in no slice between ordered open slices) the behaviour is
our own design, recorded at its site.

### 4.10 The operator console and the operator API

No specification governs the operator surface: our own design, on the model
FerroFED records as its decisions A55, A88 and A93 (#594, #260). The console
is for an operator who wants to see what the bridge runs and work with its
mapping files without a shell on the host.

**The console is its own binary and image.** `app/ferrobridge-console` is a
Laravel for Rust app (`laravel-rust`, pinned exactly) whose pages are React
components drawn with FerroUI's React library, `@ferrohealth/ui`, pinned
exactly in its `package.json` (the owner's decision of 2026-12-18 for every
FerroHEALTH console, #2815). Each route is a controller that reads the
bridge and hands an Inertia page its props; the page renders in the
browser from a Vite bundle the binary serves beside the root view, so the
image carries no Node runtime. A form is an Inertia form answered with a
`303` back to its page. Every page and every post checks the operator's
session first, and every page's history entry is encrypted. It is a
backend-for-frontend, shipped as `ghcr.io/ferrohealth/ferrobridge-console`.
The operator's OpenID Connect session (authorization code with PKCE,
`ferrohealth-session`) lives on the console's server, which calls the bridge
with the operator's own access token. The bridge validates that token as
the resource server it already is (#400), serves no static asset and holds
no browser session.

**The console links three workspace crates and no others.** It may depend
on `openehr-mapping-core`, for the severity of a `Diagnostic` the operator
documents carry; on `fhir-types` with the `r4` and `terminology` features,
for the facade's `CapabilityStatement`, which the console reads from
`/fhir/metadata` and reduces to the contract crate's
`capability::Capability`; and on `ferrobridge-operator-api` (#777), the
serde types of the bridge's health and operator documents, which the bridge
serializes and the console decodes, so a field renamed on one side fails the
other's build. The contract crate carries serde types and nothing else: no
engine, no I/O. A dependency-closure test fails on any other workspace member, so
the console can never compile or run a mapping itself: every check,
transform and save goes through the bridge. Linking these crates is what
`codegen.md` asks of a consumer, which may not shadow a model the workspace
already defines.

**The console draws with `@ferrohealth/ui`, the FerroHEALTH component
library**, which every FerroHEALTH console shares: the shell, the common
pages, the generic blocks and the flow layer. The console keeps only its own
pages and the parts only FerroBRIDGE has, composed from the library's
primitives; a gap is an issue on FerroHEALTH/FerroUI. The
Content-Security-Policy gives `script-src` a nonce per answer with
`strict-dynamic`.

**The operator API is off by default.** It is mounted under `/operator` on
the bridge's listener when `[operator] enabled = true`, and enabling it
without `[auth]` is a configuration error at load. Every route requires a
token that carries the operator scope, `[auth] product_scope`
(`__ferrobridge.operator` by default).
SMART scopes cover FHIR resources only, so that scope is the bridge's own, in
the extension form SMART App Launch 2.2.0 (Scopes and Launch Context,
Extensibility) gives one: a string starting with `__` or a full URI. Reads and writes share the listener: the bridge has no admin
listener, and the writes change mapping files, never clinical data. The
request log names the actor and the file of a write, never its content.

**A mapping file has one owner.** The files under the configured mapping
directories are provisioned and read-only in the console. A console file
lives in the state store (`0011_baseline_mappings.sql`, §7), and a save whose
wire path names a provisioned file is refused. The store keeps every set of
console files as a revision: each file by its wire path and the SHA-256 of
its verbatim bytes in `mapping_revision`, the bytes once per digest in
`mapping_blob`, and the revision every replica runs in the one row of
`mapping_running`. Nothing writes back to a provisioned directory, so the
server keeps its read-only root file system. Without `[state]`, the operator
API checks and saves nothing.

**The load path compiles a tree in memory.** Every FHIRconnect, search
declaration, OMOCL and FHIR Mapping Language load reads a tree of file bytes
by path, keeping each
file's path for the source positions its diagnostics carry. A provisioned
directory is one producer of that tree, keyed by path on disk; the running
revision is the other, keyed by wire path. No file is staged on disk to be
read back.

**A save checks the whole set, then records and swaps.** A save holds the
`mapping_running` row for its whole transaction, so saves from every replica
run one at a time. It compiles the running revision's files with the draft
in place, beside the provisioned files, for every lane. A draft that would
not compile is refused with its diagnostics, and nothing is recorded or
moved. A clean set is recorded as a new revision, `mapping_running` moves to
it, and `pg_notify('ferrobridge_mappings', <id>)` runs in the same
transaction. The replica then replaces its running set in a single pointer
swap: each request takes the set at entry and finishes on it, so a request
in flight completes on the old set. An apply of an earlier or an imported
revision runs the same way, and an import records a revision that waits for
an apply. The first start on an empty store records the baseline, revision 1
with no console file: the provisioned tree at first start, in the same
transaction that holds `mapping_running`, so replicas starting together
record it once, and an apply of it runs the provisioned tree alone. A reload compiles the provisioned files and the running revision
again and records nothing. An ETL run reads the set when it starts.

**Every replica runs the running revision.** Each replica reads the running
revision at start, and a revision that does not compile refuses the start.
Its `LISTEN` session (§7) wakes one task on every notification and on every
connect; the task reads `mapping_running` and, when it names a revision this
replica does not run, compiles it and swaps it in as a save does. A revision
that does not compile on a replica, or a store that does not answer, leaves
that replica's running set in place and is tried again after five seconds.

**A console OMOCL file reaches `etl run` through the running revision.**
The bridge runs no OMOCL lane, so a save only checks OMOCL files; `etl run`
is a separate process that reads `[mappings] omocl` once at start (#757).
When the run's configuration turns the operator API on and names `[state]`,
it also reads the running revision's OMOCL files, through the same tree the
save checks, so the run and the save see the same set. A path has one owner,
the provisioned file winning a path both hold, and two files that define one
mapping are a clash the load refuses: a save is refused with its
diagnostics, and a run stops before it calls an upstream.

**A search declaration is checked and swapped with its context.** A
`*.search.yml` file is part of the set like any FHIRconnect file: the console
saves it in a revision like any other, and every load binds every
declaration, provisioned and console, to the programs it compiled (#766). A
declaration that does not bind is an error diagnostic on its file, so a save
is refused with it and the running set stays. The facade's programs and its
search declarations swap in the same pointer swap, so a request never sees a
declaration of one set over the programs of another.

No specification governs how the bridge stores and distributes its mapping
revisions: our own design.

**An operation that commits nothing admits the operator scope.** `$validate`
is a dry run, and `$tofhir` and `$toopenehr` transform without writing, so
each admits a token that carries the operator scope as well as the SMART
scopes it admits today (#598). The transform playground and the validation
dry run of the console use these operations as they are.

### 4.11 Demographics: the party context

A party context is a FHIRconnect context rooted at a demographic `PARTY`
(`PERSON`, `ORGANISATION` or `ROLE`) in place of a composition (#471). No
specification governs this: it is our own design, and every rule in this
section carries that label. The FHIRconnect v1.0.0 schemas admit an
`openEhrConfig.archetype` of `openEHR-DEMOGRAPHIC-*`. No prose defines a
mapping rooted at a party: a context binds a composition template, and
`$composition` names "the root composition".

- **Recognition.** A party context adds no key to the file. A context whose
  `template.id` names an OPT rooted at a `PERSON`, `ORGANISATION` or `ROLE`
  archetype is a party context, and the compiler reads that from the RM type
  of the OPT root, never from the file.
- **What a party context refuses at load.** `$composition` has nothing to
  name, so it is refused, with a resolve code of its own. So are:
  - the composition defaults and the `ctx/` vocabulary;
  - `participationsFunction` onto `EVENT_CONTEXT`;
  - `link`;
  - a `slotContext` whose `start` slots a composition.

  `$archetype` and `$openehrRoot` name the party root.
- **Toward FHIR.** The engine reads the `PARTY` in canonical JSON through the
  same `paths::item_at_path` it reads a composition with. The read path is the
  one section 4.4 describes.
- **Toward openEHR.** The engine builds a canonical `PARTY` from the node
  values through the party build of `openehr-sdt` (`flat::build::build_party`,
  #906), naming `rm_version` 1.1.0, and decodes the result strictly as the
  root's class. No FLAT builder is written in this repository. Simplified
  Formats defines FLAT for compositions only, so a party build over the same
  walk is the crate's own extension. One root attribute no template node
  holds, `ROLE.performer`, reaches the builder whole as
  `<root>/performer|raw` (master04 §Raw canonical JSON, #1000). The
  composition entry points of the engine refuse a party program
  (`EngineError::PartyProgram`).
- **Serving.** The facade serves `Patient`, `Practitioner`, `PractitionerRole`
  and `Organization` from party contexts over the Demographic API client
  behind `[cdr] demographic` (#470, #894): read, vread, the instance history,
  create, update over `If-Match` or the latest version, and delete of the
  latest version. The API has no search, so a party type is searched only
  through `[facade.party_search]` (section 4.12). A party context
  with the gate off is a boot refusal, and one resource type is served by one
  party context. The id of each is the party's `versioned_object_uid`
  (section 9).
- **`ROLE.performer`.** A `ROLE`'s mandatory `performer` is a `PARTY_REF` to
  "the Version container of Actor playing the role" (RM Demographic IM, the
  `ROLE` class), and no template node holds it (#911). A party context maps
  it as `$archetype/performer`; the compiler admits that one tail on the
  party root (`rm::PARTY_REFS`) and the party build places the value on the
  root. `PractitionerRole.practitioner` carries it through the
  `PARTY_REF`-against-`Reference` cell: the reference resolves through the
  demographics endpoint, must be a party of this facade of the one resource
  type the element's `targetProfile` names (from the `fhir-types` element
  table), and carries nothing beside `reference`. It becomes `PARTY_REF`
  `{namespace "demographic", type "ACTOR", id HIER_OBJECT_ID <uid>}`, and
  reads back as `<type>/<uid>`. Anything else is refused with a typed error,
  and a `ROLE` with no `performer`, built or served, is refused
  (`PartyError::RoleWithoutPerformer`). An element whose reference admits no
  single type is refused at load (`fc-party-ref-target`).
- **`PARTY_RELATIONSHIP`.** A relationship's `target` is a `PARTY_REF` no
  template node holds, mapped as `$archetype/relationships[idN]/target` and
  written through the same cell. Its `source` is always the party that holds
  it (RM Demographic IM, the `PARTY` class, invariant
  `Relationships_validity`), so no mapping writes it: the party build holds
  every relationship aside, and `WebTemplateIndex::source_relationships`
  writes it in once the party's uid is known. A facade create commits the
  party, then commits a second version with its relationships sourced at
  the uid the CDR assigned; when that second write fails, the facade
  deletes the party again (ITS-REST 1.1.0 Demographic API, `person_delete`)
  and answers the CDR's refusal, and when the deletion fails too it answers
  a `500` naming the party's version and both refusals. An update sources
  them before its one write.
- **The draft archetypes.** Every `openEHR-DEMOGRAPHIC-*` archetype in the
  international CKM is a v0 draft
  (<https://ckm.openehr.org/ckm/archetypes/1013.1.479>). The tests run against
  synthetic party OPTs, and a production party mapping waits on a published
  archetype.

### 4.12 Demographic AQL: the Cadasto experimental AQL demographic extension

AQL 1.1.0 defines no demographic semantics (QUERY §3.13.2). Cadasto's
platform runs an extension that roots a query at a demographic class and
joins it with clinical data (#480). Its guide
(<https://docs.cadasto.io/docs/guides/aql-archetype-query-language>,
§Querying demographic data) names `PERSON`, `ORGANISATION`, `ROLE` and
`PARTY_RELATIONSHIP` as roots and runs queries over `POST /query/aql`. It
says: "Demographic AQL querying is an experimental extension. Syntax and
behaviour may change in future releases." The owner expects the extension to
become the specification for AQL over demographics (owner direction
2026-10-15), so the bridge implements it. Every surface built on it carries
the label "Cadasto experimental AQL demographic extension", and no
specification governs it: each rule below is our own design, its source named.

The guide shows examples and defines no semantics. Cadasto's own
verification on a trial tenant (Cadasto's backlog, the issue that moves the
extension from experimental to supported) records what the engine does and
the findings it plans to change. Each answer below says which source it
rests on: **documented** (the guide, or the demographic link page
<https://docs.cadasto.io/docs/guides/cadasto-demographic-link>) or
**observed** (the engine on a trial tenant, liable to change).

| # | Question | Answer | Source |
|---|---|---|---|
| 1 | What `PERSON CONTAINS EHR` means | `PERSON p CONTAINS EHR e` and `EHR e CONTAINS PERSON p` both work, through the `cadasto-person-uid` link, which is stored apart from `EHR_STATUS.subject` and set by a request header. `EHR_STATUS.subject.external_ref` is not set by the link (finding F2) | observed; the link documented |
| 2 | What `PERSON CONTAINS ROLE` means | The engine follows `PERSON.relationships[name="role"].target`, a reference crossed as if it were containment (F1). Roles are shared `ROLE` objects (`openEHR-DEMOGRAPHIC-ROLE.Role.v1`, told apart by `name/value`) whose `performer` is empty and which `ACTOR.roles` does not list (F3), against RM Demographic IM, which makes `ROLE.performer` mandatory | observed |
| 3 | What `PARTY_RELATIONSHIP CONTAINS PERSON` means | Undecided: whether the relationship's `source` or `target` is crossed, and from which side, is not stated (F1) | neither |
| 4 | Which structures `CONTAINS` reaches inside a party | `PERSON p CONTAINS CLUSTER id[openEHR-DEMOGRAPHIC-CLUSTER.person_identifier.v2]` works; tenants store `person_details.v2` and `person_name.v2`. The guide's examples contain `ITEM_TREE`, `ADDRESS` and `PARTY_RELATIONSHIP` under a party, with no rule for what each reaches | the identifier `CLUSTER` observed; the examples documented |
| 5 | Versioning | `uid/value` is always the versioned id (`uuid::ns::v`), so a bare uid matches only through `LIKE 'uuid*'` (F5). Which version a root selects is not stated; Cadasto's scope is the latest, logically deleted parties left out | observed; the version rule planned |
| 6 | `ORGANISATION`, `GROUP` and `AGENT` as roots | `ORGANISATION` is a documented root with no example. `FROM PERSON`, `ROLE` and `GROUP` run, with `WHERE`, `ORDER BY`, `LIMIT` and `OFFSET`, `LIKE` and query parameters; `AGENT` is not shown | `ORGANISATION` documented; the rest observed |
| 7 | What a CDR without the extension answers | Not stated by the guide or by ITS-REST. The reference CDR answered `400` naming the construct to a root outside the part it served (`GROUP`, `AGENT`, `PARTY_RELATIONSHIP`, FerroEHR 5.1.0 to 5.x), and before 5.1.0 answered `400` to every demographic root (its `UnsupportedSourceClass` refusal); FerroEHR 6.0.0-rc9 serves every demographic root | neither; reference observations |

The open findings Cadasto plans to change, which the bridge must not build
on: F1 (`CONTAINS` crossing references in an undocumented direction), F2 (the
EHR link only through `cadasto-person-uid`), F3 (shared roles with no
`performer`), F4 (`DV_DATE` compact in `SELECT` and extended in `WHERE`), F5
(the versioned `uid/value`), F6 (`LIKE` case-sensitive), F7 (comparisons on
non-ASCII values), F8 (no optional containment: `CONTAINS (ROLE r AND EHR e)`
drops a person with no EHR) and F9 (the guide's examples return nothing on a
real tenant: wrong archetype versions and at-codes).

**What the bridge issues.** Every query is configuration, never a literal in
code, because the tenant's archetypes and the dialect both move. The bridge
keeps its queries to the forms that are documented or observed as stable: a
demographic root, `WHERE` over a query parameter, `ORDER BY`, the paging the
query API carries (`offset` and `fetch`), the `person_identifier` `CLUSTER`,
and `PERSON` to `EHR`. It issues no query whose answer depends on F1 (role or
relationship traversal), F4 (dates) or F5 (a bare uid): it reads each row's
first column as a party uid and takes the object id before the first `::`, so
a versioned uid names its party.

- **`[facade.identifier_search]`** (#492) resolves the chained
  `patient.identifier` to one party.
- **`[facade.party_search]`** (#480, #931) searches `Patient`,
  `Practitioner`, `PractitionerRole` and `Organization`, with configured
  queries per type and no default. A configured type no party context serves
  refuses to boot. Each page runs the query with `offset` and one row more
  than the page in `fetch`, reads each party over the Demographic API and
  maps it back as a read does. The parameters, each with its R4 rule
  (<https://hl7.org/fhir/R4/search.html>):
  - `identifier` (token): a bare value matches "irrespective of the value of
    the system property" (§3.1.1.4.10), so two parties are two entries;
    `[system]|[value]` runs the system query.
  - `name` (string): a field matches when it "equals or starts with the
    supplied parameter value, after both have been normalized by case and
    combining characters" (§3.1.1.4.8). `LIKE` is case-sensitive (observed),
    so the value is bound as three prefix patterns: as typed, lower case and
    capitalised. Any other case and every accent difference is a stated gap.
  - `_id`: no query; the Demographic API reads the party, compared
    case-sensitively (§3.1.1.4.1), and a party of another template matches
    nothing.
  - `_count`: capped at the largest page, since "Servers SHALL NOT return
    more resources than requested", and `_count=0` "shall be treated the
    same as `_summary=count`" (§3.1.1.5.3): the query runs unpaged, its
    parties are counted, and the searchset carries `total` and no entry.

  One configured query answers one parameter, and R4 ANDs parameters
  (§3.1.1.4.17), so a second search parameter is unsupported for that search:
  refused, or ignored and reported under `Prefer: handling=lenient`
  (§3.1.1.3). The `CapabilityStatement` declares `search-type` and exactly the
  parameters each configured type takes, with the standard R4 canonicals.
- **A CDR that does not serve the extension.** Question 7 has no documented
  answer, so a CDR `400` on a query of the extension cannot tell an absent
  extension from a query outside the part the CDR serves. Both are a fact of
  the deployment. The party search and the chained identifier search both
  answer `501` with `not-supported` (#954),
  naming the extension and carrying the CDR's words (RFC 9110 §15.6.2), never
  an empty searchset.
- **#911 and F3.** The bridge keeps `ROLE` RM-conformant: a `ROLE` with no
  `performer`, built or read, is refused with
  `PartyError::RoleWithoutPerformer`. A tenant's shared role objects with an
  empty `performer` are refused loudly, never guessed at.
- **The patient link and F2.** The bridge finds a patient's EHR through
  `EHR_STATUS.subject.external_ref` (the subject link, #467). An EHR that only the
  `cadasto-person-uid` link names is not found that way, so a deployment on
  Cadasto's platform sets both, as the link page allows.

The party search is tested twice. A `wiremock` CDR covers every case of the
search, the refusals among them. The container lane runs `identifier`, `name`,
`_id` and `_count` on the four types against the reference CDR, FerroEHR
6.0.0-rc9, which serves every demographic root over the latest version of
each party, and a search configured over `GROUP`, `AGENT` or
`PARTY_RELATIONSHIP` answers a searchset there.

## 5. The OMOP side

OMOP is a relational analytics schema, not an API: the deliverable is rows in
a populated CDM v5.4 database. The reference engine is a pull-based batch ETL
over AQL, and the published literature on it (Kohler et al., J Biomed Inform
2023, doi:10.1016/j.jbi.2023.104437; Kohler et al., arXiv:2607.27208, 2026)
supplies the numbers that shape the design: 293 mapping entries over 196
archetypes, 91.5% of them landing in `MEASUREMENT` and `OBSERVATION`; 8.65% of
primary concept ids resolving to concept `0`, a figure the authors say
underestimates the gap; one diagnosis needing more than twenty linked records;
every required `FACT_RELATIONSHIP` carrying `relationship_concept_id = 0`
because no concept exists. The reference engine has not moved since
2026-03-09, so this is a stable body of prior art.

### 5.1 The ETL

- The OMOP engine is a batch ETL job runner over AQL (`POST /query/aql`)
  writing typed CDM rows into a PostgreSQL CDM database built from the OHDSI
  DDL, run as the `etl` subcommand of the one binary (section 7).
- **The unit of commit is the record graph of one composition.** A composition
  becomes many rows with `FACT_RELATIONSHIP` links between them; a partial
  write leaves links pointing at rows that were never written. Each
  composition's rows commit together or not at all, and a durable watermark per
  composition makes a resumed run exact. The reference engine commits batches
  of 1,000 rows as one transaction and a mid-run failure leaves a partial load
  with no marker.
- **Re-running is safe and produces the same state.** OMOP practice treats
  re-runs as the normal case (The Book of OHDSI, ETL chapter; Huser et al.,
  eGEMs 2016). The load replaces the rows of the compositions in the run by
  natural key and never appends blindly. The reference engine duplicates every
  clinical row on a re-run.
- **A deletion at the source removes the rows, once the CDR confirms it.** A
  logical deletion is a version whose data is Void (openEHR RM Common 1.1.0
  §6.2.5), so a `LATEST_VERSION` query stops answering it. After the
  compositions, each run reads, over ITS-REST 1.1.0 `composition_get` with the
  versioned object id, every composition a watermark names and the query did
  not answer: a `204` (`204_deleted_at_time`) removes its rows, links and
  watermark in one transaction, a `200` or a `404` keeps them, and a call with
  no documented answer is a typed error that ends the run, so "could not
  check" never reads as "deleted". `[etl] deletions = "report"` keeps the rows
  and lists the deletion. The CDM defines no deletion: our own design. The
  change feed (this section, below) will carry deletions as events; the check
  stays the conformant baseline.
- **Results stream.** The AQL result set is paged and consumed as a stream, and
  rows reach PostgreSQL through binary `COPY` (`tokio-postgres`'s
  `BinaryCopyInWriter`), never a row-at-a-time insert. A national-scale
  FHIR-to-OMOP pipeline reports that a transformation engine which held the
  whole input in memory needed a chunking workaround at a billion resources
  (Essaid et al., JAMIA Open 2024, doi:10.1093/jamiaopen/ooae045).
- **Counted outcomes, never silent defaults.** Each run reports, per mapping
  and in total: rows written per table, `concept_id = 0` assignments,
  `relationship_concept_id = 0` links, source fields with no mapping, records
  refused and why. A required date is never synthesised; a record missing one
  is refused with a typed error naming the element (the 2026 paper names
  default-filled dates as a documented failure mode).
- **The batch path is the conformant baseline; a change feed is an adapter.**
  ITS-REST 1.1.0 defines no change notification, subscription or bulk export
  (verified over the five `STABLE` OpenAPI documents). FerroBRIDGE's
  incremental mode is therefore a configured change-feed adapter, labelled as
  FerroBRIDGE's extension, and never a reason for the batch path to lose
  exactness: an event names a composition, the adapter fetches it over
  ITS-REST and runs the same per-composition commit. No feature depends on one
  vendor (owner decision 2026-11-02), so the adapter has two sources. The
  vendor-neutral one polls `/query/aql` over `VERSION v[ALL_VERSIONS]` by
  `commit_audit/time_committed` past a watermark FerroBRIDGE keeps in the state store,
  with the version uids finished at the watermark instant so a tie loses
  nothing; it gives no commit order across EHRs and sees a deletion only where
  the CDR answers the deleted version. The reference CDR writes every commit
  into a transactional outbox and serves it over a cursor feed outside
  ITS-REST (its issue #4786), where each consumer's reader cursor is its
  watermark and commit order and deletions come with it; its planned
  secondary-use read model (its issue #3160) names OMOP CDM as a target fed
  from that stream. Each consumer acknowledges only the prefix it finished.
  The same adapter feeds the outbound FHIR lane (section 12) and the AMQP
  republishing the reference CDR no longer does itself.

```mermaid
flowchart TB
    Q["POST /query/aql<br/>paged, consumed as a stream"] --> C["One composition<br/>(canonical JSON)"]
    C --> E["omocl engine<br/>ordered first-match alternatives, Include, CustomMapping"]
    E --> G["Record graph<br/>typed CDM rows and FACT_RELATIONSHIP links, natural keys"]
    G --> R["Concept resolver<br/>SQL over CONCEPT and CONCEPT_RELATIONSHIP<br/>valid mapping, deterministic order"]
    R -->|"ambiguous"| X["typed error, unit refused"]
    R -->|"no match"| Z["concept 0, source value kept, counted"]
    R --> V["domain validated against type"]
    V --> K["Side table<br/>natural key to surrogate id, watermark"]
    K --> W["binary COPY<br/>one composition all-or-nothing"]
    W --> DB[("OMOP CDM v5.4")]
    W --> REP["Run report<br/>rows per table, concept 0, refusals and why"]
    DB --> DER["Derived tables<br/>OBSERVATION_PERIOD, eras (published SQL), visits (configured AQL)"]
```

### 5.2 The OMOCL interpreter

Every rule here fills a silence; OMOCL states none of them.

- **`alternatives` are tried in order and the first present value wins.** The
  library is consistent only with that reading (`measurement_date` lists the
  analyte's own date, then `../../`, then `../../../`; three `Person` columns
  end with `code: 0` as a terminal fallback). A required column with no matching
  alternative refuses the record. An alternative whose path matches several
  nodes produces one row per node when the entity iterates over that container,
  and is a refusal otherwise.
- **The OMOCL key to CDM column projection is specified by FerroBRIDGE, per
  RM type.** `value`, `unit`, `range_low`, `range_high` and
  `operator_concept_id` read the same `DV_QUANTITY` node and project
  `magnitude`, `units`, `normal_range.lower`, `normal_range.upper` and
  `magnitude_status` respectively (158 of 171 library cases alias them to one
  anchor); `concept_id` writes both `<x>_concept_id` (the standard concept) and
  `<x>_source_concept_id` (the source concept); a date key writes the `_date`
  column and, when the source carries a time, the `_datetime` column. The
  library writes `procedure_start_date` where the CDM column is
  `procedure_date`; the projection maps it and the mismatch is reported
  upstream.
- **Only what happened to the person becomes a row.** The CDM holds "Clinical Events
  that happened to the Person" (CDM v5.4, `OBSERVATION_PERIOD`). No column of it says
  whose entry a row is, that a value summarises a period, or that an action was not
  performed. A record that would read such a value is left out, and the run report
  counts it by its reason:

  | openEHR | Left out | Ground |
  |---|---|---|
  | `ENTRY.subject` | every class but `PARTY_SELF`, and a `PARTY_RELATED` of another relationship than 0 (self); an `external_ref` proves nothing | RM 1.1.0 ehr, `ENTRY.subject` |
  | `INTERVAL_EVENT.math_function` | a mean, median, total, change, increase, decrease or variation | RM 1.1.0 data structures: computed from the values, so no moment had it |
  | the same | a minimum, maximum or mode of an interval that spans several days | the value occurred, and nobody knows on which day |
  | `ACTION.ism_transition` | initial, planned, postponed, cancelled, scheduled | RM 1.1.0 ehr, state machine: not performed |
  | the same | expired | "may have completed, been cancelled, or never occurred" |
  | the same | suspended, aborted | the action began, and this record is of the stop |

  A minimum, maximum or mode within one day is written with that day and no clock,
  since `EVENT.time` is the end of the interval; its `math_function` is listed among the
  fields no mapping wrote. A stop is no new event: the CDM has no status for one, THEMIS
  makes a drug record for "actions that suggest the drug was administered"
  (<https://ohdsi.github.io/Themis/multiple_drug_admin_actions.html>), and the guide
  excludes a stopped procedure (§f2o-060). Where a record holds the stop alone, that
  the action began is lost with it. `active` counts as performed, though a step such as
  a review leaves an action active too: the step's code belongs to each archetype, so
  the state cannot tell. An `INSTRUCTION.expiry_time` is listed as unwritten. OMOCL is
  silent on all of this: our own design.
- **A bounded number is never written as an exact one.** `magnitude_status` says that
  "< 5 mg/L" is a bound (RM 1.1.0 `DV_QUANTIFIED`). `MEASUREMENT` takes it in
  `operator_concept_id`, and the engine writes that column for a mapping that names no
  key for it too; `~`, which the CDM has no operator for, writes concept 0.
  `OBSERVATION` has no such column, so the value stands in `value_as_string` as `<5`
  and `value_as_number` stays empty. Any other numeric column refuses the record. A
  product keeps the bound of its one bounded factor. `value_source_value` holds the
  number with its bound. A date marked `~` is written, since no CDM column can say it
  is approximate, and the run report lists it among the fields no mapping wrote. OMOCL
  and the CDM are silent on all but the operator column: our own design.
- **`type` is the mapping author's declaration and the concept's domain is
  validated against it.** The CDM says the domain of the standard concept
  decides the table ("Write the data record into the table(s) corresponding to
  the domain of the Standard CONCEPT_ID(s)", <https://ohdsi.github.io/CommonDataModel/dataModelConventions.html>);
  OMOCL fixes the table in `type`. A literal `code` whose domain disagrees with
  `type` is a load error; a path-resolved concept whose domain disagrees is a
  refused record. The reference engine never reads `domain_id`. Routing by
  domain and treating `type` as a hint was rejected because it would silently
  move a record to a table the mapping author did not declare.
- **`Include`** resolves by `archetype_id` against the loaded set, is cycle
  checked, and may include the same archetype at two base paths (the
  laboratory result file does).
- **`CustomMapping`** names a first-party converter in a registry with a typed
  interface over the canonical model; an unknown name is a load error. The
  corpus names exactly one, `FactRelationshipCustomConverter`, in the file the
  first OMOP round trip loads, so that converter ships in v0.0.4.
- **`conceptMap`** is an at-code to `concept_id` table; a node whose at-code is
  not a key is a refused record. `multiplication` is a decimal product with
  overflow as a typed error.
- `person_id`, `visit_occurrence_id`, `*_type_concept_id`, `*_source_value`
  and `*_source_concept_id` appear in no OMOCL file. They are the engine's:
  `person_id` from the identity map (section 9), `visit_occurrence_id` from
  visit derivation, `*_source_value` from the openEHR path and code, and
  `*_type_concept_id` from deployment configuration with a documented default
  (the reference engine hard-codes `32817`; the CDM says the type concept
  records the provenance of the record, which a deployment knows and an engine
  does not).
- **`provider_id` and `visit_detail_id` name rows no composition owns.** A
  `PROVIDER` is keyed by the text the mapping's path reads and a
  `VISIT_DETAIL` by the composition's visit and that text; each is created on
  first sight in the composition's transaction, the detail taking its person,
  concept, dates and type concept from the visit. A composition with no visit
  cannot name a detail and the record is refused. Our own design over the
  CDM's `PROVIDER` and `VISIT_DETAIL` definitions.
- **`DEATH` is keyed by its person.** CDM v5.4 gives `DEATH` no key of its own
  (<https://ohdsi.github.io/CommonDataModel/cdm54.html#death>), so its row takes
  the person's `person_id` as its id and holds one row per person. Like the
  `PERSON` row, the composition committed last that writes one rewrites it, the
  side table keeps each writer's columns, and when that writer is removed or a
  new version of it stops writing the row, the newest writer that remains
  rewrites it; with none left the row goes. Our own design: the CDM leaves the
  choice among several death records to the ETL.
- **A required standard concept column that no OMOCL key writes takes concept
  `0`.** The CDM conventions write the "no information" concept `0` in a
  required standard concept field "if there is no information available for
  that field" (<https://ohdsi.github.io/CommonDataModel/dataModelConventions.html>),
  and a mapping cannot carry information for a column its language has no key
  for. Across the ten targets the one such column is `person.race_concept_id`,
  whose definition adds "If a clear race or ethnic background cannot be
  established, use Concept_Id 0"; OMOCL and the corpus's `person_data` file
  name no race. The writer counts each one as a concept `0` assignment. A
  column that has a key the mapping leaves out still refuses the record, since
  the mapping author could have written `code: 0`. Refusing every `Person`
  mapping at load as incomplete was rejected because no OMOCL mapping could
  then write a person.
- **Dates and times.** A CDM `datetime` carries no zone, so the engine writes every
  date and datetime in the one zone `[etl] time_zone` names, as the FHIR route
  does (section 5.6). A `DV_DATE_TIME` with an offset names an instant, and its day
  and clock are read from that instant in the zone. openEHR leaves the offset
  optional (BASE `Iso8601_date_time.timezone`, "may be Void") and gives a time
  without one no meaning, so it is read as the clock of the configured zone. The
  visits and the tie of a composition to its visit are read the same way. No
  specification governs this: our own design.

### 5.3 Concept resolution

**OMOP concept resolution is not a FHIR terminology operation.** A source code
becomes a `concept_id` through the locally loaded OHDSI vocabulary: `CONCEPT`
by `(vocabulary_id, concept_code)`, itself when it is a valid concept with
`standard_concept = 'S'`, and else the standard concepts one
`CONCEPT_RELATIONSHIP` "Maps to" hop reaches, in a deterministic order. A
relationship and the concept it reaches count when their `invalid_reason` is
empty. Unmapped codes land as `concept_id = 0` with the source value kept, and the
run report counts them by why the vocabulary gave none and by `vocabulary_id`. The
reference engine's query has the right shape and no filter (no `invalid_reason`,
no `ORDER BY`, `get(0)`), which is reported upstream. This lives in the `omop-cdm` crate as SQL over the
vocabulary tables; the FHIR terminology client is a different component.

**The date of a record never decides whether a concept counts.** CDM v5.4 gives
`concept.valid_start_date` as "the date when the Concept was first recorded",
with 1 January 1970 as its default, and the start of a relationship as "the date
when the relationship is first recorded". Both date the vocabulary, not the
event: a diagnosis of 1965 keeps its concept, and so does the gender of a person
born in 1942. A retired source code (`invalid_reason` set) keeps a "Maps to" that
still holds, since the vocabularies "provide even obsolete codes and maintain
their relationships to other current Concepts" (CDM conventions, "Concepts"), and
its own id stands in the source concept column.

**One code, used twice.** A vocabulary may give a code to another concept later,
and the CDM states no rule for it. The resolver takes the concept in force on the
record date, then the one still valid, and refuses the match as ambiguous when
neither leaves one, never the first row. A code with one entry is that entry on
any date. Our own design.

**The Athena download format is read from the application that writes it.**
The CDM documentation defines the ten vocabulary tables and says only "please
visit athena.ohdsi.org" about their distribution; the site is an authenticated
application and OHDSI publishes no format document. The application's source
is public (`OHDSI/Athena`), so the shape is pinned from it at a commit, with
the files that state it vendored under `docs/specs/athena/` and labelled as
read from code, never as a specification: one file per table named in upper
case (`CONCEPT.csv`), a header row of column names, a tab between unquoted
values, `\n` after each row, UTF-8, an empty field for null, and `yyyyMMdd`
dates. The download carries the nine tables Athena serves; `SOURCE_TO_CONCEPT_MAP`
is a site's own table. `CONCEPT_CPT4.csv` holds CPT4 concepts with an empty
name and is left alone, as are the files that are not CDM v5.4 tables.

`ferrobridge vocab load DIR --schema NAME` (`omop_cdm::athena`) takes the
files by their exact names, refuses a download that lacks one of the nine,
and replaces each table in a transaction of its own: `TRUNCATE`, then `COPY`
in CSV form with a tab delimiter, the column list read from the header row
and checked against the CDM definitions, and a quote byte the download never
holds, so a file that carries it is refused before `COPY` reads it. It
reports the release as the `vocabulary_version` of the `None` row of
`VOCABULARY`, where the vocabulary build records it (`OHDSI/Vocabulary-v5.0`,
`working/packages/vocabulary_pack/StartRelease.sql`). The synthetic vocabulary
in the testkit has the download's shape and is loaded by the same loader. The
vocabulary is a licence-gated deployment input: never in the image, a release
asset, the build context or CI. No specification governs the loading: our own
design.

### 5.4 Derived tables

`OBSERVATION_PERIOD` is explicitly the ETL's discretion in the CDM
(<https://ohdsi.github.io/CommonDataModel/ehrObsPeriods.html>, labelled
"suggestions"); `CONDITION_ERA` and `DRUG_ERA` have published SQL
(<https://ohdsi.github.io/CommonDataModel/sqlScripts.html>); `VISIT_OCCURRENCE`
in the reference engine comes from a configured AQL grouped by EHR and source
with `min(start)` and `max(end)`. FerroBRIDGE derives `OBSERVATION_PERIOD` from
the first and last clinical event per person, runs the published era SQL
verbatim, and takes visits from a configured AQL that is parsed and checked at
load with `openehr-query`. The visit type concept is configuration, never the
reference engine's hard-coded "inpatient". Each derivation is labelled as
FerroBRIDGE's own where the CDM gives discretion. A rebuild replaces only
the derived rows of the persons the bridge's person map names, so another
ETL's derived rows in the same tables survive; `[etl] derived_tables =
"whole_table"` rebuilds the tables whole. Rows of a table the writer assigns
the ids of that no side-table entry owns are counted by `cdm init` and every
run and reported as a warning (#240, #1223). No specification governs either:
our own design.

A mapping may also write `VISIT_OCCURRENCE`, `VISIT_DETAIL`, `PROVIDER` or
`PERSON` rows itself, as the FHIR to OMOP route does for an `Encounter`
(section 5.6). Such a row is keyed by its natural key in the side table like
every other mapped row, takes its id from the table's sequence, keeps it
across versions and goes when its source is removed. A foreign key that names
it, such as the `visit_occurrence_id` of a `CONDITION_OCCURRENCE` row (CDM
v5.4, <https://ohdsi.github.io/CommonDataModel/cdm54.html#condition_occurrence>),
carries that natural key, and the writer resolves it from the graph or an
earlier commit, or refuses the commit with a typed error naming the table and
the key. One rule serves every foreign key to a table with an integer key, so
no table is a special case. A `PROVIDER` that no mapping writes is the
writer's own: a `Reference::Provider` names it by its source, and the writer
makes its row the first time it sees that source, with only `provider_id`
and `provider_source_value` set, so a mapping that names a performer and
writes no provider (the FHIR to OMOP guide ships no `Practitioner` map)
loses nothing and invents no attribute. The visit retirement above weighs
only derived visits, so a mapped visit stays until its own source is
removed. No
specification governs this: our own design.

### 5.5 The PERSON row

OMOP CDM v5.4 makes `person_id` a required foreign key to `PERSON` in every
clinical table, and says "All Persons in a database needs one record in this
table, unless they fail data quality requirements specified in the ETL"
(`PERSON`, <https://ohdsi.github.io/CommonDataModel/cdm54.html#person>). Every
`person_id` a run writes therefore names a `PERSON` row, and its columns come
from one of two sources, in this order:

- **A `PERSON` row a loaded OMOCL mapping writes.** It wins whenever a
  composition of the person carries one. The OMOCL corpus has one such file,
  `person_data/person_data_v0.yml` over `openEHR-EHR-ADMIN_ENTRY.person_data.v0`,
  and a composition that commits a `PERSON` row replaces whatever row the
  person held. Several compositions of one EHR may write it: the side table
  records each writer, the `(cdm_table, surrogate_id)` uniqueness holds for
  every other table, and the composition committed last rewrites the
  columns (our own design; the CDM defines one row per person and no merge
  rule). `cdm init` brings a bridge schema an earlier release created to
  this shape.
- **Otherwise, the policy `[cdm] person_policy` decides.** The CDM governs a
  person with no year of birth: `year_of_birth` is required, and its ETL
  convention is that "If no year of birth is available all the person's data
  should be dropped from the CDM instance" (`OMOP_CDMv5.4_Field_Level.csv`,
  `person.year_of_birth`).
  - `existing` (the default) is that convention applied: it refuses every row
    whose EHR has no `PERSON` row, so the composition is rolled back and
    counted, and a person whose compositions carry no `PERSON` source
    contributes no data.
  - `create_on_first_sight` is an opt-in departure from the convention, for a
    deployment that wants the clinical rows of a person with no demographic
    source. It writes a placeholder row the first time a row or a visit names
    the EHR: `gender_concept_id`, `race_concept_id` and
    `ethnicity_concept_id` 0, the concept the CDM uses for "a non-existing or
    un-mappable concept"
    (<https://ohdsi.github.io/CommonDataModel/dataModelConventions.html>);
    `year_of_birth` 0; and `person_source_value` the `ehr_id`, the bridge's
    person key, when it fits the column's 50 characters. A year taken from
    the person's first event would read as a real birth year and corrupt
    every age computed from it, so the placeholder writes 0, the value the
    OMOCL corpus itself falls back to (`code: 0` as the last `year_of_birth`
    alternative of `person_data_v0.yml`), and the Data Quality Dashboard's
    `plausibleValueLow` check (1850) flags every such row. The run report
    counts the `PERSON` rows and the placeholders among them.

The `PERSON` row belongs to the person. It stays while any composition writes
it or any row of the person remains, keeping the columns its last writer
gave it, and goes when neither holds; the person map keeps the `ehr_id`'s
`person_id` either way. The side table keeps the columns each writer wrote,
so when the newest writer is removed or a new version of it stops writing
the row, the newest writer that remains rewrites it (our own design; a
writer committed before the side table kept columns has none, and the row
stays as it is while only such writers remain).

### 5.6 FHIR to OMOP with no CDR

A site that exposes FHIR and runs no openEHR CDR reaches the CDM through the
HL7 FHIR to OMOP Implementation Guide 2.0.0 (`hl7.fhir.uv.omop`, STU 1,
<https://hl7.org/fhir/uv/omop/2.0.0/>), vendored under
`docs/specs/fhir-omop-ig/`. The guide maps FHIR to OMOP CDM v5.4 only. It
describes each CDM table as a logical model, a `StructureDefinition` of
`kind = logical`, and publishes its maps in the FHIR Mapping Language for R5
and, from 2.0.0, for R4 (the maps whose name ends in `V4`). The bridge runs
the R4 maps on its FHIR Mapping Language engine (section 7,
`src/structuremap/`) and builds no openEHR composition on this route. openEHR
to OMOP stays on OMOCL (section 5.2). The route is the owner's decision of
2026-12-21 (#2908).

The guide's R4 maps and the table each one writes:

| FHIR R4 resource | Map | CDM table |
|---|---|---|
| `Patient` | `PersonMapV4` | `PERSON` |
| `Condition` | `ConditionMapV4` | `CONDITION_OCCURRENCE` |
| `Encounter` | `EncounterVisitV4` | `VISIT_OCCURRENCE` |
| `Procedure` | `ProcedureV4` | `PROCEDURE_OCCURRENCE` |
| `Immunization` | `ImmunizationMapV4` | `DRUG_EXPOSURE` |
| `MedicationStatement` | `medicationV4` | `DRUG_EXPOSURE` |
| `AllergyIntolerance` | `AllergyV4` | `OBSERVATION` |
| `Observation` | `MeasurementV4`, `SimpleVitalSignsMapV4`, `BloodPressureVitalSignsMapV4` | `MEASUREMENT` |
| `Observation` | `ObservationV4` | `OBSERVATION` |

The source of each map is an IPA profile (`hl7.fhir.uv.ipa` 1.1.0, pinned
with the profile packages) or the R4 resource itself, and the target is the
guide's logical model of the table.

The shape:

- **A batch job.** `ferrobridge etl fhir` reads a FHIR R4 Bundle or an NDJSON
  export and runs each resource, a Bundle's entries one by one, through the
  guide's R4 map for its type. The bridge does not run `RecordSetMapV4`,
  which imports the R5 maps and routes no `Immunization` or
  `MedicationStatement` entry; that defect is an `upstream-report` issue. The
  engine's target instance is a row of the logical model, and the CDM
  writer of section 5.1 writes it, one resource per transaction. The bridge
  reads the maps and the logical models from the patched copy of the guide
  that `[mappings] fhir_omop` names, which
  `scripts/vendor/apply-patches.sh --into DIR fhir-omop-ig` writes. An
  `Observation` runs through `MeasurementV4`, `SimpleVitalSignsMapV4`,
  `BloodPressureVitalSignsMapV4` and `ObservationV4`, and the conditions of
  each map pick the observations it writes. A facade
  route is not part of this decision: a client posting to the facade
  already reaches a CDR.
- **Concepts.** A `*_concept_id` is the OHDSI vocabulary's answer for the
  code and system the resource carries, resolved as section 5.3 resolves
  every code. The guide's maps call `translate` through ConceptMaps the guide
  marks `experimental` and describes as "an example mapping", each covering
  1 to 12 codes, so a map that translates through one is a defect in the
  guide for this route. The bridge answers each such `translate` from the
  vocabulary, and records the defect in an `upstream-report` issue. The
  maps pass a bare `code`; the engine takes its system from the `Coding` or
  `Quantity` it was read from (R4 datatypes) and reads the system URI as an
  OHDSI `vocabulary_id`. No publication connects the two and the bridge holds
  no list: the site states them (`[etl.code_systems]`), and a system it does
  not state is settled by the guide's own ConceptMaps where the loaded
  `CONCEPT` table holds the concept they name under the same code. A code of no
  system, or of a system neither settles, has no key and writes concept 0; the
  run report counts those codes by system, and names a system only when the
  site, the guide or the terminology server knows it. The run records each
  `translate` as a question and leaves its column empty; the route resolves
  the keys on the row's record date and writes the concept ids. The record
  date is the row's first `date` or `datetime` column, as section 5.2
  dates an OMOCL row. A map asks
  once for each coding of an element, so the route resolves the codes of all
  questions that write one column together, whatever their order, and writes
  concept 0 when they name none. The table and the deferred answer are our own
  design.
- **Several codings.** Codings that name different Standard concepts are
  weighed by the guide's Code Prioritization Framework (§f2o-034 to
  §f2o-036), in this order:

  1. The vocabulary: RxNorm first for a drug, LOINC first for a measurement
     and SNOMED CT first for every other column. ICD-10, ICD-9, CPT and HCPCS
     count only when no other coding names a Standard concept.
  2. Within one code system, the concept below another one in
     `CONCEPT_ANCESTOR`, never its ancestor.
  3. The coding with `Coding.userSelected`, R4's mark of a coding a user chose.

  Codings that still differ refuse the resource, as section 5.3 refuses an
  ambiguous match. The guide leaves two points open, and these are our own
  design: the vocabularies it does not order (ATC, CVX, MedDRA and the others)
  stand between the first one and the classifications, and an `OBSERVATION`
  takes SNOMED CT before LOINC, since the guide names both for clinical
  observations.
- **One code, several concepts.** One code may map to several Standard
  concepts, each of them right, and the CDM conventions have each write its own
  record ("multiple CONDITION_OCCURRENCE records will be generated for the one
  source value record"). The guide leaves the case to the vocabulary, so the
  route follows the CDM: the event of the row gets one row for each concept,
  equal in every other column, and the rows' keys tell them apart by a branch.
  Each goes to the table of its own domain.
- **Source codes.** Beside each concept the route writes the code it came from
  into the column the CDM names after it (`condition_source_value` beside
  `condition_concept_id`, §f2o-033), and the concept the vocabulary holds for
  that code itself into the `_source_concept_id` column, where the table has
  one (§f2o-031), 0 when no vocabulary holds the code. It is the code that names the concept, or the first code when
  none does. `value_source_value` keeps to the result: a row that holds a
  number takes no code of its interpretation there.
- **A text with no code.** A code given as text alone writes concept 0 and the text
  into the source value, as the guide has unmapped content written ("Free Text in
  CodeableConcepts"); a coding with a display and no code counts as text. An
  allergy keeps the text of its substance beside its type. A `*_source_value`
  holds 50 characters, so a longer text is cut there, and the run report counts
  both. The concept column beside it says 0, so no analysis reads the cut text as a
  finding.
- **A result longer than its column.** `value_as_string` holds 60 characters, and a
  cut result can say the opposite of the whole one. The whole text goes to a `NOTE`
  of the same person, visit, provider and time, with the type concept 32817 and
  the code of the observation as its source value (§f2o-081), and the value column
  stays empty. That the width decides is our own design. The note names
  its observation in `note_event_id`, and `note_event_field_concept_id` says that the
  id is one of that table: the concept `observation.observation_id` or
  `measurement.measurement_id` of the vocabulary `CDM`, class `Field`, as OHDSI's
  load script names it. The loaded vocabulary gives the concept, read once a run. A
  vocabulary without `CDM` leaves both columns empty, since the id alone names no
  table. The run report counts the notes, and those that name no row.
- **A medicine named by reference.** `medicationV4` writes the text of a
  `medicationReference` where the source code belongs (§f2o-033). The bridge puts
  the code of the `Medication` into the statement before the map runs, from
  `contained` or from the same input. A statement whose medicine is in neither is
  refused and counted, and the rows an earlier load wrote for it stay. `etl fhir`
  takes several files as one input for this, since a Bulk Data export holds one
  file per type. Our own design.
- **One value per column.** A map may read a repeating element item by item
  into a column that holds one value. The patches of the guide state which
  value is meant, and a resource whose map still writes two different values
  into one column is refused and reported, so the order of the input never
  decides a row. A laboratory result names its provider when it has exactly one
  `Practitioner` among its performers. Our own design.
- **Several sources, kept apart.** A FHIR id is unique in one server only, so the same
  `Patient/1` of two systems names two people. `[etl] source` names the system a load
  reads, with no default: `etl fhir` refuses to start without it. The name is part of
  the key of every row, of the person, the visit and the provider a row names, and
  the `resource_origin` table records it with each resource. A run loads one source,
  and one database takes as many as you load. A person two sources both know stays
  two `PERSON` rows: neither the CDM nor THEMIS names a rule to join them, and
  joining on a name or a birth date would merge strangers. A database an earlier
  release keyed without the source is refused before a row is written, since the
  load would write its rows a second time. Our own design.
- **One time zone.** A CDM `datetime` carries no zone, so the route writes every
  date and datetime in the one zone `[etl] time_zone` names (§f2o-072), an IANA
  name with no default, which the `[etl]` section requires. A FHIR time
  states its offset, so it names an instant, and the day and the clock of both
  columns are read from that instant in the zone. The maps cut the day out of
  the text instead, which differs when a source writes another offset. A date
  alone stays the date it names, and `verbatim_end_date` keeps the day the
  source wrote. The bridge schema's `watermark` table records the zone with each
  committed resource and composition, and a run of either route in another zone is
  refused before a row is written. A bridge schema made before it recorded one is
  refused too. A zone with summer time repeats one hour each autumn; UTC does not.
  Our own design.
- **Value sets.** The gender, the encounter class, the admit source, the
  discharge disposition, the immunization route and origin, the allergy
  category and the clinical status are codes of FHIR and HL7 code systems
  the OHDSI vocabulary does not hold. The guide asks for
  `ConceptMap/$translate` over a crosswalk in the transformation
  (§f2o-038), so the `[terminology]` server translates them, through the FHIR
  package `terminology/omop-values/`. Its rows are the ones the guide's example
  maps mark `equivalent`; a code the guide maps to a wider or narrower
  concept, or to one it names as not Standard, writes concept 0 and keeps its
  source value where a map writes one. Neither the guide nor its reference
  tooling names the vocabulary release of the concept ids, so the route writes
  a translated concept only when the loaded vocabulary holds it as Standard
  (§f2o-031). `etl fhir` needs a `[terminology]` server and has
  it answer a code of each map before the database is reached. A server that
  does not answer stops the run with a typed error, and never becomes concept
  0. The run report counts each code of a value set that wrote concept 0, by
  value set and code, apart for a code with no equivalent and for a concept
  the vocabulary does not hold as Standard (§f2o-063); a code is named only
  when it is on the fixed list of its value set or the server finds it in its
  code system (`CodeSystem/$lookup`), and every other text is counted as "not a
  known code" and never shown. The package, the check and the count are our
  own design.
- **Race and ethnicity.** No R4 map reads them, and the guide gives the rules on its
  page "Populating Race and Ethnicity". The route reads the US Core extensions
  `us-core-race` and `us-core-ethnicity`, and translates their categories through
  the value maps `person-race` and `person-ethnicity`, whose rows are the concepts
  that page lists by name; the OHDSI vocabulary does not hold the CDC's codes. One
  value fills the column of `PERSON`. Several races write concept 1546847 (More
  than one race), several ethnicities concept 0, and each value an `OBSERVATION` of
  concept 4013886 (Race). A null flavour names no value. The source value holds
  every code, null flavours included, or the text when there is no code. The rows
  take the day of the patient's last visit in the input, the last of the dates the
  page allows and the only one these extensions leave; without a visit they are left
  out and counted. That the last visit is read from the input alone is our own
  design.
- **Identity.** The guide leaves the keys open: its maps note that a CDM id
  "would be a map from FHIR ID to an external key". The bridge keys each row
  by the source, the resource's `type/id`, the map and the row's place in the map's
  target, in the bridge schema's natural-key table. A `person_id` names the
  `PERSON` row `PersonMapV4` writes for the `Patient` the resource's subject
  names, and a `visit_occurrence_id` the `VISIT_OCCURRENCE` row
  `EncounterVisitV4` writes for the `Encounter` it names, each by that row's
  natural key, as section 5.4 resolves a foreign key to a mapped row. A run
  commits the `Patient` resources first and the `Encounter` resources next,
  and a resource whose person or visit no commit wrote is refused with the
  writer's typed error, so every resource of one patient lands on one person
  and a visit's rows join it. A re-run of the same input is idempotent, and
  a new `meta.versionId` of a resource replaces its rows. The writer assigns
  each table's own id. The guide maps a performer into `provider_id` and
  ships no map that writes `PROVIDER` (an `upstream-report` issue), so the
  writer makes the `PROVIDER` row from the source and the performer's id, with only
  `provider_id` and `provider_source_value` set. Our own design.
- **Business identifiers.** `Resource.identifier` names nothing in the CDM: no
  key is read from it, and its value stands in no column (§f2o-020). The guide's
  maps cast it to the integer row key, which refuses a record number with
  letters, so a patch takes that rule out (an `upstream-report` issue).
- **Ends the source leaves out.** CDM v5.4 requires the end date of a visit and of
  a drug exposure, and the maps write only a stated one. The bridge derives the
  others and counts each rule in the run report:

  | Row | End | Ground |
  |---|---|---|
  | An inpatient encounter (`IMP`, `ACUTE`, `NONAC`) that is `arrived`, `triaged` or `in-progress` | the day of the extract, with the type concept 32220 "Still patient" | the guide, "Encounter to visit_occurrence"; CDM `visit_end_date` |
  | Any other encounter | its start | CDM `visit_end_date` |
  | A `MedicationStatement` whose one dosage states a duration in days or weeks | the last day of that duration | THEMIS, drug end date, step 1 |
  | One with an `effectiveDateTime` | that day | FHIR R4: a moment asserts no longer use |
  | An `active` one whose period has no end | the day of the extract | FHIR R4: the period "is ongoing" and the medication "is still being taken" |
  | A `Procedure` at one time whose concept is a drug | that day | THEMIS, step 3: an administration |

  `verbatim_end_date` holds only an end the source states. `--extracted` names the
  day of the extract, and the day of the run stands in for it. A later run moves
  the end of the same row, and an end the source states replaces it. An
  admission that is over and a completed medication with no end are refused,
  since no rule reaches their end. Reading the FHIR side this way is our own
  design.
- **Realized events only.** The guide's maps read no status, and the guide
  requires the transformation to do so before a row is written (§f2o-060 to
  §f2o-063, "Status and Intent Elements in FHIR Resources"). The bridge
  screens each resource first, on fixed rules that are no setting
  (§f2o-061):

  | Resource | Reaches its maps when |
  |---|---|
  | `Procedure`, `Immunization` | `status` is `completed` |
  | `MedicationStatement` | `status` is `active` or `completed` |
  | `Observation` | `status` is `final`, `amended` or `corrected`, with no `dataAbsentReason` |
  | `Encounter` | `status` is `finished`, `in-progress`, `arrived` or `triaged` |
  | `Condition` | `verificationStatus` is `confirmed` or absent |
  | `AllergyIntolerance` | `verificationStatus` is `confirmed`, `unconfirmed` or absent |

  Every other resource is excluded and counted by its type and the reason
  (§f2o-062). The guide asks for a qualified `OBSERVATION` row for a
  provisional, differential or refuted condition and publishes no map that
  writes one, so the bridge excludes it. A resource with `implicitRules`, or
  with a `modifierExtension` at its root or on a backbone element a map
  reads, is refused, since the bridge knows none and each may negate what
  the row would say. The guide excludes only the element an unknown backbone
  modifier sits on; a row without it would be incomplete, so the bridge
  refuses the resource, and a modifier on an element no map reads changes
  nothing. An earlier version's rows go when the version read
  writes none.
- **A result with a bound.** `Quantity.comparator` is a modifier element, and no map of
  the guide reads it, so "< 5 mg/L" would be written as 5. A patch (an
  `upstream-report` issue) writes it through `translate` into
  `measurement.operator_concept_id`. The route then writes the operator of every row
  whose table is `MEASUREMENT`, also of one the domain of its concept moved there, and
  the loaded vocabulary gives the concept by the operator's name in the domain
  `Meas Value Operator`. An operator the vocabulary lacks writes concept 0 and is
  counted under `quantity-comparator`. `OBSERVATION` has no operator column, so the
  value stands in `value_as_string` as `<5` and `value_as_number` stays empty, on this
  route as on that of section 5.4. A vaccine dose with a comparator, which FHIR R4 does
  not admit, is refused. That `OBSERVATION` takes text is our own design.
- **Someone else in the patient's record.** An observation whose `focus` is not its
  subject, or that carries the extension `observation-focusCode`, is about a foetus, a
  donor or a relative (R4 `Observation.focus`), and a `Group`, `Device` or `Location`
  as subject is no patient. Each is excluded and counted: `focus` can also name a body
  structure of the patient, and it cannot be told apart from a foetus by the reference.
  A component with a `dataAbsentReason` writes no row and is counted, as the guide
  excludes an observation with one. The CDM has no column for either: our own design.
- **Known modifiers.** An `Immunization` with `isSubpotent` true is refused,
  since its row would count a dose that does not protect as a full one, and so
  is a `Patient` with a `link` of type `replaced-by`, a record that "must no
  longer be used" (FHIR R4 link-type), which would become a second person. The
  other link types leave the record in use. A resource of a refused patient is
  refused too, since its person is not written.
- **Modifiers that change a row.** The guide has each modifier element evaluated
  (§f2o-063) and gives no row for these, so the outcomes are our own design:

  | Element | Outcome |
  |---|---|
  | `Patient.deceasedDateTime` | a `DEATH` row with the type concept 32817 (EHR) |
  | `Patient.deceasedBoolean` true | no row, counted: THEMIS asks for no `DEATH` without a realistic date |
  | `Patient.active` false | the person is loaded, and counted: what was recorded about them still happened |
  | `Condition.clinicalStatus` | the condition keeps its row and its code in `condition_status_source_value`; one that is `inactive`, `remission` or `resolved` with no end date is counted |
  | `AllergyIntolerance.clinicalStatus` | the code in `qualifier_source_value` of the `OBSERVATION`, with `qualifier_concept_id` 0 |

  A death known by its month or year is written on the last day of it, as THEMIS
  asks (<https://ohdsi.github.io/Themis/death_month_day.html>), and counted. A
  version of the record that states no death removes the row. The guide would send
  the status of a condition that is over to `OBSERVATION` as a qualifier and calls
  its own mappings provisional; its R4 map writes `CONDITION_OCCURRENCE`, which the
  route follows, since a condition that is over was one.
- **The domain decides the table.** A map picks its table by the FHIR resource,
  and the guide has the domain of the concept decide (§f2o-037). A condition,
  drug, procedure, measurement or device concept has a table of its own, and
  `OBSERVATION` takes the concepts of every other domain, the CDM's own rule for
  `observation_concept_id`. A code with no Standard concept follows the domain
  of its source concept, as the CDM conventions ask, and a code no vocabulary
  holds stays in the map's table. The guide publishes no column mapping between
  these tables, so the one the route uses is our own design: the concept, the
  source value and concept, the type, the start and the end go to the column of
  the same role, and a column of the same name and datatype in both tables is
  carried as it is. The run report counts the rows moved, by both tables, and
  each column the new table has no place for. A column the new table requires
  and the row lacks, the end of a `DRUG_EXPOSURE` for one, refuses the resource.
  A concept of a value map stays where the guide's map puts it, since no
  vocabulary was asked for its domain.
- **What a run was made with.** The guide has each run name the CDM version, the
  vocabulary release, the guide version, the software version and the time it ran
  (§f2o-040 and "Run Metadata and Reproducibility"). The run report and the run
  history hold them. The release is the `vocabulary_version` of the vocabulary
  `None`, read before the first resource, and the guide's version comes from its
  own `ImplementationGuide` resource. A vocabulary that names no release is a
  warning. An `etl run` records the same without a guide. Where they are kept is a
  local decision by the guide, and ours is the bridge schema.
- **The quality checks.** The conformance and plausibility checks of the Data Quality
  Dashboard (section 11) pass on the database the route writes from every
  conformance case. The completeness checks are left out there: they count the
  concepts a vocabulary lacks, and the test one is synthetic.
- **Every resource accounted for.** A resource whose type no map of the
  guide reads (`MedicationRequest`, `DiagnosticReport`,
  `MedicationAdministration` among them), or for which no map writes a row,
  is counted by its type in the run report, never dropped silently. A
  resource a map refuses, or whose rows the writer refuses, is reported with
  the reason. Our own design.
- **The reference suite.** The guide asks an engine to pass the reference test suite
  it publishes and to name its version (§f2o-120). It points to one suite and gives
  that no version, so FerroBRIDGE names the commit `docs/VERSIONS.md` pins, as the
  badge does. The `fhir-omop-suite` corpus holds every R4 assertion against the rows
  of the route. The suite skips its four assertions on `MedicationRequest`, for which
  the guide has no map. Ten fail and stay in the count. Two contradict the guide:
  they expect the display text of a unit in `unit_source_value`, and the guide asks for
  the code (§f2o-033). Eight read an allergy whose `type` is a CodeableConcept, where
  R4 has a `code`, and the route refuses it. The suite tests a small part of the guide, so a pass is no claim of
  conformance to the whole of it.
- **Where the guide is wrong or silent.** Each place has an
  `upstream-report` issue. The guide publishes no example instances, which
  is one of them, so the conformance cases run each map over synthetic
  resources valid against its IPA profile and assert the rows.
  A defect the strict parser cannot read past, the maps' double-quoted
  `description` values among them, is corrected by a patch of section 10,
  and the bridge reads the maps from the patched copy.
  The guide has each departure from a published map recorded with its reason
  (§f2o-092): the book's page "Departures from the FHIR to OMOP guide" lists every
  patch, and `scripts/checks/spec-patches.sh` fails when one is missing.

### 5.7 Pseudonymisation

An OMOP database is usually handed to researchers, and the identifiers and
dates the bridge writes are personal data. With `[cdm.pseudonymisation]` set,
the writer transforms every row before it reaches the CDM. The CDM defines no
pseudonymisation; the columns follow its field definitions
(`OMOP_CDMv5.4_Field_Level.csv`), which describe `person_source_value` and
`provider_source_value` as the field "to link back to persons/providers in the
source data". No specification governs the rest: our own design.

- **Keyed pseudonyms.** `person_source_value`, `provider_source_value`,
  `care_site_source_value`, `location_source_value`, `specimen_source_id`,
  `visit_source_value`, `visit_detail_source_value` and `family_source_value`
  carry HMAC-SHA-256 under the configured key (a `_file` secret of at least
  32 bytes) over the value, as 40 lowercase hex characters. One value under
  one key gives one pseudonym on every run, so an incremental load joins.
- **Erased.** The provider's `provider_name`, `npi` and `dea`, and a
  location's `address_1`, `address_2`, `zip`, `latitude` and `longitude`,
  are written as NULL.
- **One shift per person.** With `date_shift_days = N` (at most 3650), every
  date and datetime of a person's rows moves by a whole number of days in
  `[-N, N]`, taken from the same HMAC over the person's EHR id. The shift is
  applied in the `INSERT ... SELECT` the writer already runs, so the crate
  still does no calendar arithmetic. The birth year, month and day move with
  it when all three are known. Intervals within a person stay intact, and the
  derived tables, rebuilt from the shifted rows, agree with them.

Limits, stated on the Operate page: the result is pseudonymised data, still
personal data. Free text (`note_text`, `value_as_string`), the code
`*_source_value` columns, a birth year with no month or day, and the concepts
of rare conditions are written as mapped. The bridge schema keeps the source
identifiers it needs to replace a composition's rows, so it is never handed
out with the CDM.

## 6. Terminology

The FHIR side needs three operations on a FHIR terminology server: `$lookup`
(the specification recommends resolving a code's display through a terminology
server because `DV_CODED_TEXT.value` is mandatory while FHIR `display` is not),
`$translate` for `conceptmap` references, and `$validate-code`. The server is
configured, never assumed; the request and response contracts come from
`fhir-types::r4::operations`. A failed lookup is a typed error carrying the
upstream status and body. Whether a missing display then refuses the mapping or
falls back to `coding.code` is a deployment setting whose default is refusal,
because the specification offers the fallback as an "alternatively", not a
rule. A `translate` with no configured server fails closed: the source code is
never passed through under the target system, and an untranslatable optional
code writes nothing rather than a wrong terminology assertion (two invariants
the reference CDR's connector pinned by test, section 12).

**Display resolution, as built (#95).** `Terminology::lookup` answers
`CodeSystem/$lookup` over the generated R4 contract, `None` for a code the
server does not know, and `Terminology::display_fallback` carries the
deployment setting (`[terminology] display_fallback`, default `false`). Going
into openEHR, a `DV_CODED_TEXT` whose value the cell filled from the code of
a coding with no display asks for the display; archetype-local codes
(`local`, `openehr`) are never asked. A `DV_TEXT` whose rubric fell back to the
code of a `Coding` or a `CodeableConcept` asks in the same way. With no server
configured the code stands, because the page offers it "if a term server is not
an option". The server's `Translator` answers lookups from the same prepared rounds as
translations.

**The `conceptmap` seam, as built.** The FHIRconnect engine makes no call of
its own: `fhirconnect::engine::terminology::Terminology` is the seam a
`conceptmap` translates through, over the generated R4 `$translate`
contract, and its default `NoTerminology` refuses every code. The engine asks
once per distinct code during the walk, which precedes the composition
build; only an `equivalent` or `equal` match counts, an untranslated optional
element is a declared loss, and a required one refuses the unit. The server
supplies the seam through `Seams::with_terminology` on the FHIR facade (every
read, write, search and `$validate`), on the operations lane (`$tofhir` and
`$toopenehr`, whose `fhirconnect::operations::run` entry points take the
caller's `Seams`), and on the HL7 v2 face, which writes through the facade's
ingest. The implementation is `ferrobridge_server::terminology::Translator`
over `ferrobridge-term`. The seam is synchronous and the client async, so
the translator answers each run from codes it resolved before the run: a run
that meets an unresolved code is discarded, the codes it met go to
`$translate` (one call, or one `batch` for several), and the run is
repeated until it meets none. No blocking wait sits on the runtime (no
specification governs this: our own design). The answers live in a session
of one request, keyed by the map, the system, the code, its version and the
direction, so a search page and its total translate a shared code once; nothing
outlives the request. FHIRconnect `manual.adoc`
§ConceptMaps names no direction, so a map is read as authored from openEHR to
FHIR: the FHIR-bound run calls `$translate` forward with the map `url` and
the source `system`, `code` and `version`, and the openEHR-bound run adds
`reverse=true`, "return all the codes that might be mapped to this code"
(<https://hl7.org/fhir/R4/conceptmap-operation-translate.html>). With no
`[terminology]` section the seam stays `NoTerminology`, and the refusal reads
"no terminology server is configured to translate through" beside the
mapping and the concept map. A code the server refused, or never answered,
refuses the run with the client's typed error and its upstream status.

**The reference server's wire, read 2026-09-12, shapes the client without
being its oracle.** FerroTERM selects the FHIR version by path (`/r4`,
`/r4b`, `/r5`, `/r6` served concurrently), so the configured base URL carries
the version and the client sends R4 requests to an R4 base and tolerates R4B
answers; it enforces no authentication of its own and expects a reverse proxy
to, so the client's credentials are configuration that may be empty; it
answers every error as an `OperationOutcome` whose `details.coding` may carry
a `tx-issue-type` code, which the client surfaces in its typed error; it
refuses an unpaged `$expand` above a size limit, so the client always sends
`count` and pages; and it accepts a batch `Bundle` of operations, which the
client uses for display resolution over a whole resource set. The reference
CDR's own terminology client is R4B-only and is being cut down against the
same server (its issue #3085); the bridge does not reuse it.

**Archetype-local codes never leave the bridge.** Most coded fields in an
archetype are constrained by a local `at`-code list, and no terminology server
can address those unless a producer derives `CodeSystem`, `ValueSet` and
`ConceptMap` resources from the archetype and loads them (the reference server
serves such resources through its ordinary operations once loaded, and mints
no canonical of its own). The bridge holds the OPT, so a local code's rubric
comes from the Web Template's localised names and a `term_binding` from the
OPT itself; only external code systems go to the terminology server. The OMOP
side uses the local vocabulary tables (section 5.3).

## 7. Workspace layout

The Business Source License 1.1 for the project's own crates (`LICENSE`),
except the open library crates, which are MIT OR Apache-2.0 from the owner
decision of 2026-12-12: `eehrxf`, `fhirconnect`, `openehr-mapping-core`, `fhir-search`,
`ferrobridge-fhirpath`, `ferrobridge-validator`, `ferrobridge-hl7v2`,
`ferrobridge-term`, `fhir-types` and `hl7v2-types`. `fhir-types` was Apache-2.0 since its move
(section 4.1) and `hl7v2-types` since the owner ruling on #251 (generated Rust
is the project's own code, and the HL7 v2 definitions it comes from are never
packaged). Vendored upstream artefacts keep their own terms. The library crates are published
to crates.io (owner decision 2026-09-05), with a lockstep crate version line
beside the product version; the server and the tools are not. Every name below
holds its crates.io reservation (2026-09-05, and 2026-10-15 for `ferrobridge-fhirpath`, `ferrobridge-validator` and `ferrobridge-operator-api`). "openEHR" is a registered
trademark of the openEHR Foundation and the crate descriptions say so, as the
published `openehr-*` crates do.

| Crate | Role | Kind | Published |
|---|---|---|---|
| `openehr-mapping-core` | the one shared foundation: the header model; the YAML loader (`serde-saphyr`: anchors, aliases, merge keys, source positions); the archetype-keyed mapping registry; the diagnostic model (file, YAML path, mapping name, model path); the RM-path model with `../` resolution; the `aqlPath` index over a Web Template with leaf RM type resolution; relative path derivation; composition build and read over `openehr-its` and `openehr-rm` | hand-written | yes |
| `fhir-types` | the FHIR model: per-version resources, datatypes and primitives with the strict JSON and XML codecs, the terminology operation contracts, the public element table; emitted by `tools/fhir-codegen` from the vendored HL7 packages | generated | yes (inherited line) |
| `hl7v2-types` | the HL7 v2 tables a v2 parser walks: every message structure of the v2 definitions as a segment-group tree (positions, cardinalities, choice groups, `Hxx` slots, segment status), and every segment definition, the batch envelopes included, with its field table (position, name, data type, cardinality, optionality, length and conformance length, table binding), every data type with its component table, and every message definition indexed by code and trigger event with the structure variant it names; emitted by the `v2` root set of `tools/fhir-codegen` from the fetched `HL7/v2ig` definitions | generated | yes |
| `fhirconnect` | the FHIRconnect language as one crate with one module per stage: `model` (the AST, FerroBRIDGE's strict schemas, the published schemas vendored and exercised, semantic validation), `resolve` (one immutable program per profile and template, the extension ordering and collision rules), `tree` (the bidirectional path model over the `fhir-types` `Value` tree guided by the element table: choice types, repeating elements, primitive extensions, the three read-side FHIRPath forms, writable versus read-only classification), `engine` (the bidirectional interpreter, the data-type lens matrix, the PROGRAMMED registry), `operations` (the `$tofhir` and `$toopenehr` contracts of section 4.7 over `fhir-types`) | hand-written | yes |
| `omocl` | the OMOCL language as one crate: `model` (the AST, FerroBRIDGE's authored JSON schema, the key-to-column projection tables, validation) and `engine` (the one-directional interpreter emitting record graphs of typed CDM rows, the `CustomMapping` registry) | hand-written | yes |
| `omop-cdm` | CDM v5.4 row types and column metadata generated from the OHDSI field definitions; the OHDSI PostgreSQL DDL vendored verbatim and embedded; `graph`, the record graph the OMOCL engine emits and the writer commits; behind the default `database` feature, the vocabulary loader and concept resolver, the derived-table runners and the `COPY` writer, so a metadata-only consumer (`omocl`) takes the crate with `default-features = false` and builds no database client | generated plus hand-written | yes |
| `ferrobridge-term` | the FHIR terminology client over `fhir-types` | hand-written | yes |
| `ferrobridge-hl7v2` | the HL7 v2 face (#254): `mllp` (the MLLP Release 1 frame codec on `tokio-util` and the listener and the sender, each plain or over TLS with client certificates through `tokio-rustls`, #1638, #3147), `decode` (MSH-18 through `encoding_rs`, a byte outside the declared set refused), `parse` (positional split, escape decoding, the grouping by the `hl7v2-types` structure tree), `ack` (original-mode `AA`, `AE`, `AR`), `inbound` (one message through those steps), `map` (the interpreter of the `hl7.fhir.uv.v2mappings` ConceptMaps, read from a directory at run time, writing through `fhirconnect::tree` and translating every table value through `ferrobridge-term`; conditions and target notation on `logos` and `chumsky`) | hand-written | yes |
| `ferrobridge-fhirpath` | the FHIRPath evaluator (#436): FHIRPath Normative Release 2.0.0 with the FHIR R4 additions over the `fhir-types` `Value` tree, typed by the element table behind a version trait (`model::r4::R4`); a `logos` and `chumsky` parser, exact decimals, dates and times with their precision, a static path check against the context type, and the outward functions (`resolve()`, `memberOf()`, `conformsTo()` and the rest) over caller-supplied seams | hand-written | yes |
| `ferrobridge-validator` | the FHIR R4 profile validator (#432, section 4.9): `package` (a FHIR package from a `.tgz` through `flate2` and `tar`, or an unpacked directory), `set` (the dependency closure and canonical resolution into the generated `fhir_types::r4` model), `validate` (the walk over the element table and the profile snapshot), `issue` and `report` (typed issues, the unevaluated list, the R4 `OperationOutcome`) | hand-written | yes |
| `fhir-search` | the FHIR R4 search value grammar (#1718, search.html §3.1.1.4), shared by the facade and the family's FHIR servers (`ihe-atna`, `ihe-iti`): `escape`, `token`, `string`, `prefix` and `date`; a crate of its own because `fhir-types` is emitted whole by its generator under Apache-2.0 (no specification governs the home: our own design) | hand-written | yes |
| `eehrxf` | the European interoperability software component of an EHR system under Regulation (EU) 2025/327 (Art 2(2)(n), Art 25(1)), moved here from FerroFED (#1314): `dataset` (the format-neutral dataset model read from the Xt-EHR EHDS Logical Information Models package), one feature per Art 14(1) category with its `crosswalk` to the HL7 Europe profiles, `fhir-r4` (the R4 serialisation: `document`, `medication`, `receive`, `terminology`, `transformation`, with no openEHR crate) and `openehr` (`mapping`, FHIRconnect contexts run in process through `fhirconnect`); full validation of a received document is `ferrobridge-validator`; it links no logging component and no application, so the two harmonised components stay independent (Art 2(2)(n) and (o)) | hand-written | yes |
| `ferrobridge-operator-api` | the documents of the bridge's health and operator surfaces (#777): the build and lane information, readiness with its indicators, the engine state, the file listing and the load report, as serde types the server serializes and the operator console decodes; each diagnostic is the `openehr-mapping-core` `Diagnostic` in its own serde form | hand-written | yes (0.0.0 reservation) |
| `app/ferrobridge-server` | the one binary, `ferrobridge`: `serve` (the FHIR facade, the FHIRconnect operations, the ETL job API), `etl` (a batch run), `cdm init` (apply the DDL), `vocab load`, `mapping check`; thin `main.rs` over a `lib.rs`; the `cdr` module over the generated ITS-REST client of `openehr-its` (the commit headers, the kept upstream answer, the ids an `ETag` names, the template fetch, the AQL paging); the identity map in the state store; the `hl7v2` face beside the FHIR facade (the `[hl7v2]` MLLP listener, each message written through the facade's ingest service, the acknowledgment chosen from the commit outcome); the change-feed adapter | hand-written | no |
| `tools/fhir-codegen` | the FHIR generator moved from the sibling, with its `emit --check` drift gate and its vendored packages | hand-written | no |
| `tools/omop-cdm-codegen` | the CDM generator with its `emit --check` drift gate | hand-written | no |
| `tools/ferrobridge-testkit` | the pin-matrix reader, fixtures, the synthetic vocabulary, the CDR and terminology stubs (`wiremock`), the container harness (`testcontainers`); a path-only dev-dependency | hand-written | no |

```mermaid
flowchart BT
    FT["fhir-types<br/>(generated by tools/fhir-codegen)"]
    HV["hl7v2-types<br/>(generated by tools/fhir-codegen)"]
    OE["openehr-base, openehr-rm,<br/>openehr-its, openehr-sdt, openehr-query<br/>(crates.io)"]
    MC["openehr-mapping-core"] --> OE
    FC["fhirconnect"] --> MC
    FC --> FT
    OM["omocl"] --> MC
    OC["omop-cdm<br/>(generated rows + hand-written resolver)"]
    OM --> OC
    TC["ferrobridge-term<br/>(terminology client)"] --> FT
    HL["ferrobridge-hl7v2<br/>(the HL7 v2 face)"] --> HV
    HL --> FC
    HL --> TC
    FP["ferrobridge-fhirpath<br/>(the FHIRPath evaluator)"] --> FT
    VA["ferrobridge-validator<br/>(the R4 profile validator)"] --> FT
    EX["eehrxf<br/>(the EHDS interoperability component)"] --> FC
    EX --> VA
    EX --> TC
    OA["ferrobridge-operator-api<br/>(the health and operator documents)"] --> MC
    FS["fhir-search<br/>(the R4 search value grammar)"]
    SV["app/ferrobridge-server<br/>(the one binary)"] --> FC
    SV --> OM
    SV --> OC
    SV -->|"generated ITS-REST client"| OE
    SV --> TC
    SV -->|"the HL7 v2 face"| HL
    SV --> OA
    SV -->|"search values"| FS
    TK["tools/ferrobridge-testkit<br/>(path-only dev-dependency)"] -.-> SV
    CG["tools/fhir-codegen"] -.->|"emits"| FT
    OG["tools/omop-cdm-codegen"] -.->|"emits"| OC
```

An arrow points at a dependency. The dotted arrows are emission and test
support, not runtime dependencies.

**The canonical URLs `eehrxf` defines live under `ferrobridge.eu`** (decision
on #1319, 2026-10-28). The component writes two things of its own: the
archetype-local code systems, `https://ferrobridge.eu/fhir/CodeSystem/archetype-local/`
followed by the archetype id, because no openEHR, HL7 or FHIRconnect text
defines a URI for an archetype's local codes; and the extension
`https://ferrobridge.eu/fhir/StructureDefinition/remaining-dispensations` on
`MedicationRequest.dispenseRequest`, because no Xt-EHR element and no MPD
profile carries the dispensations an item has left. FHIR R4 asks that a
canonical URL "SHALL be globally unique, and SHOULD be an address at which
this ... definition is (or will be) published" (resource.html, `url`;
extensibility.html §2.5.1), and the component is published from this
repository (no temporary homes, owner 2026-10-28), so the definitions sit
under the domain of the product that publishes them. The site serves the
extension's `StructureDefinition` at its URL and at the same URL with
`.json` (`scripts/site/assemble.sh`), and a page at the code systems' base
describes them. The crate carried `ferrofed.eu` bases from where it was
built; no production deployment holds a document written with them, so the
bases move with no compatibility alias, and FerroFED takes the `eehrxf`
release that carries the new URLs.

**One published crate per concern** (owner decision 2026-09-05, after a
duplication check against both siblings): a finer split into twelve was
scaffolded and collapsed, because each language is one thing to a consumer
(the sibling ships each of its languages as one crate with modules), and every
extra crate costs a manifest, a publish step, a version-guard entry and a
Trusted Publishing pair for nothing a consumer needs. A module becomes a crate
only when a second consumer appears. Nothing here duplicates a sibling: the
terminology server's code-system loaders, indexes and server crate stay out
(section 4.1), the openEHR crates are consumed, never copied (section 3), and
the reference CDR's connector is a register of behaviour, never a source
(section 12).

**One binary.** The server and the batch ETL share the mapping crates, the
CDR client and the identity model, so they are one binary with subcommands.
The decisive reasons are operational: one exec-form `ENTRYPOINT` makes both
`serve` and `etl run` PID 1 with `SIGTERM` delivered directly, and a
Kubernetes `CronJob` or `Job` sets `args:` without overriding `command:`; with
two binaries a missing override silently starts a server in a Job that never
completes. It also halves the attestation and SBOM surface (section 13). If a
deployment wants a server image with no database client, that is a cargo
feature on the one crate, never a second binary.

**The server shape, from both siblings' running code.** The binary boots from
environment and file configuration with `deny_unknown_fields`, every
credential reachable through a `_file` sibling read at boot, and a
`_file` beside a non-default inline value a boot error; a `tracing`
subscriber that picks JSON or pretty output by whether stdout is a terminal;
`X-Request-Id` echoed or minted, validated to printable ASCII so a header
cannot inject a log line; one request log line with method, route, status and
latency and never a body; `/health/liveness` and `/health/readiness` over a
registry of per-subsystem indicators (CDR reachable, terminology reachable,
CDM reachable, programs loaded); graceful shutdown on `SIGTERM` and `SIGINT`
with a bounded drain; and a `CatchPanicLayer` that turns an unwound panic into
a `500` `OperationOutcome`, which the terminology sibling lacks (its panic
drops the connection) and the CDR has. Every optional lane (the facade, the
change-feed adapter, the outbound stream) is off until configured, and a lane
that carries identifiable data says so at start-up.

**The plumbing is the FerroSYS crates (#1287).** Since 2026-10-27 the server
holds wiring alone for that shape: `ferrohealth-config` reads the tree (the
file, the `FERROBRIDGE__` environment with `FERROBRIDGE_LOG_FORMAT` and
`RUST_LOG` as aliases, and `--set`), `ferrohealth-secret` reads the `_file`
siblings and redacts every secret as `***`, `ferrohealth-telemetry` is the
console and the request log, `ferrohealth-health` the registry and the
booting, serving and draining lifecycle, `ferrohealth-server` the stack, the
listener with its TLS, the drain and the `serve`, `config check` and
`healthcheck` subcommands, and `ferrohealth-usage-report` the FerroPULSE
report. The open `/health/readiness` names each indicator and never its
detail; `GET /operator/readiness` answers the detail behind the operator
scope. Two gaps of the shared stack stay as product wiring until FerroSYS
closes them (#1290): a refusal the edge answers leaves no request line, and
the facade's `504`, which replaces the stack's `503` for a handler past
its timeout, and the streamed `413` are set outside the stack. No
specification governs process plumbing: our own design.

**The state store.** The bridge keeps its own state in one PostgreSQL
database that every replica shares, configured by `[state]` (`url` or
`url_file`, its CA named by `sslrootcert`, under the same `sslmode` and
`verify-full` rules as `[cdm]`, `max_connections`, `acquire_timeout`) and kept apart from the OMOP
CDM, which is a research target with its own DDL and `cdm init` lifecycle
and stays its own database (purpose limitation, GDPR Art 5(1)(b),
<https://eur-lex.europa.eu/eli/reg/2016/679/oj>). The `store` module holds
one `sqlx` pool and refuses a server older than PostgreSQL 19, the floor of
the family. Its migrations ship in the binary under
`app/ferrobridge-server/migrations/state/`, one baseline file per area,
`NNNN_baseline_<area>.sql`, each table in its final shape and edited in
place until the release that ships it, the grants after the areas they
shipped with; `serve` runs
them at start under `sqlx`'s advisory lock, so replicas starting together
migrate once. The areas take the numbers foundation `0001`, settings `0002`,
identity `0003`, owned resources `0004`, SHL `0005`, change feed `0006`,
outbound `0007`, sources `0008`, inbound `0009`, audit `0010`, mappings
`0011`, grants `0012`, failures `0013`, operator actions `0014` and notifications `0015`, each file landing with the area
that moves onto the store; an area that lands after a release shipped the
grants follows them, and the default privileges `0012` sets give the reader
role its tables. A single-consumer lane (a change-feed reader, the outbound lane)
has one leader across replicas through a row of `lane_lease`: a replica
takes a free or expired row and its generation moves on, renews at a third
of the period, and every cursor write locks the row in its own transaction
and is refused unless it holds the current generation, so a former leader
paused past its expiry cannot move a cursor. The change feed is the first
area on the store (`0006`): the watermarks of the AQL source, the dead
letters with the operator's settlement (who decided, retry or discard, and
why) and the poisoned-pass counts, every follower write fenced by its
reader's lease; the reference CDR's feed keeps its cursor in the CDR and
takes the lease. That CDR answers `410` when its retention removed events a
reader had not read. `feed_gap` (`0024`) holds how far making up for them came:
the versions committed since the last instant in `reader_handled`, read over
AQL, then each composition the consumer holds, and the acknowledgement last. A
record the CDR no longer answers may be erased or restricted, so it is parked
for an operator. The outbound lane (`0007`) stages what each accepted
delivery stands at and writes `outbound_delivered` in the transaction that
moves its watermark, so with idempotent `PUT` and `DELETE` entries
(<https://hl7.org/fhir/R4/http.html#transaction>) and one leader per lane
each effect lands once at the endpoint. The inbound sources (`0008`)
are versioned rows: one write validates the kind's document, appends the
version with its committer and the reason (`0017`), keeps the tests that came
without a unit, by code alone, and how often each came with one (`0026`, `0027`), derives the tenants and MLLP routes and
notifies `ferrobridge_sources`, and each replica reloads the named source
into a snapshot behind one pointer swap; a source names its secrets, which
resolve through the `[secrets]` directory of `ferrohealth-secret`. The
HL7 v2 face routes each message by MSH-3 and MSH-4 to its MLLP source
through that snapshot, checks the route against the connection's client
certificate subject or peer network, and reads the source's settings; the
file keeps only the listeners, and the TLS listener reads its
certificate, key and client authorities again when a file changes. The audit outbox (`0010`)
holds each BALP `AuditEvent` until the Audit Record Repository takes it:
the recorder commits the row before the answer, and each replica's
`ihe-atna` forwarder claims the oldest unclaimed row for a lease with
`FOR UPDATE SKIP LOCKED`, deletes it on a `2xx` and moves a refused one to
`audit_quarantine`, so a replica that stops loses no access record. Session advisory locks are not
used for leadership: they carry no fencing token and end with their
connection while the task may run on
(<https://www.postgresql.org/docs/current/explicit-locking.html#ADVISORY-LOCKS>).
State held in memory listens on one `LISTEN` session per replica, apart
from the pool: a notification marks the copy stale, a reconnect drops it
whole, and while the session is down every request reads the store;
PostgreSQL delivers a `NOTIFY` at commit and never on rollback
(<https://www.postgresql.org/docs/current/sql-notify.html>). Operational policy the operator changes at runtime is a settings register
(`settings_register`, `0002`): each write appends a version naming the version
it replaces in `If-Match` (a stale writer answers `412`, RFC 9110 §13.1.1) and
notifies `ferrobridge_settings`, and a register with no version holds its
default. The first register is `audit-categories`, the Annex II 3.2(c)
category map; every access record names the revision it was classified under
as the map digest, a replica refuses to start without the register, and a
replica that cannot read it later classifies with the newest revision it
holds and logs a warning naming that revision. The `general` register
switches the facade, the HL7 v2 face and the change feed on or off (a
replica that cannot read it keeps them off) and names the bridge; the
`logging` register raises or lowers the bridge's own log level, `debug`
for one hour after its commit; the `notifications` register names the
events the notifier sends and its destinations. A key the file owns is shown
beside a register and refused on a write, so a register never holds a value
nothing reads. One replica at a time leads the notifier lane on a lease; it
reads the failures queue and the connections' checks, mails through
`[notifications.smtp]` or posts to the webhook, and records each message
every destination took in `notification_sent` (`0015`), so a message goes
out once whichever replica leads. A message carries counts, lanes and ids,
never a clinical value. The register mechanics, the revision field and the
notifier are our own design. `[state.seal]`
lists the keys stored bodies are sealed under, each named by the id a sealed
row carries, the first one sealing, and the lookup key identifier values are
stored as an HMAC under. The identity map (section 9), the SMART Health Links
and the facade's own App State and launch `Task`s live there, with the
change-feed and outbound records. No specification governs where the bridge keeps its state: our
own design on family precedent.

**The inbound intake.** No specification governs an inbound patient-event
intake: ITS-REST 1.1.0 defines no change notification in either direction
(<https://specifications.openehr.org/releases/ITS-REST/Release-1.1.0/>), so
the intake is our own design, built on the standard of each step.
`crate::inbound` is the one intake owner for every transport. The HTTP
intake and the HL7 v2 face prove a sender through one
`inbound::verify::Proofs` set of `Verifier` proofs, every one of which must
hold, and either commit a clinical message through `facade::ingest` or
store a patient event in the inbox. The one `Handler` the workers run,
`inbound::apply::Apply`, is where every inbound step is written, so a new
inbound feature adds a step there and never a second pipeline beside it.
Behind
`[inbound]`, `POST /inbound/{source}` serves every webhook source of `0008`.
The raw body is read within the source's `limits.body_limit` and
`[inbound] body_limit`. The source's verifier runs over the raw bytes before
any parse, comparing in constant time over a key list: `hmac` (RFC 2104,
SHA-256 or SHA-512, hex or base64), `standard-webhooks` (`v1`, `v1a` and `v2a` of
release v1.4.2, `v2a` with the producer's endpoint id,
<https://github.com/standard-webhooks/standard-webhooks/blob/v1.4.2/spec/standard-webhooks.md>),
`static-header` and `mtls` (a DNS name the verified client certificate
carries). A failure answers `401` and stores nothing. The event map selects
the tenant, entity and stamp by JSON Pointer (RFC 6901) and the action by
the first matching rule; a probe, an ignored event and an unserved tenant
answer `200` unstored. The de-duplication key is the SHA-256 of the
source's event id (`webhook-id`, CloudEvents 1.0.2 `source` and `id`) or of
the declared fields that tell two events apart. The inbox (`0009`) is
written before the answer, in one transaction: the event `ON CONFLICT
(source_id, dedupe_key) DO NOTHING`, the entity's one work item moved to a
new generation, and `pg_notify('ferrobridge_inbound', …)`. Above the
source's `limits.max_pending`, or with the store down, the intake answers
`503` with `Retry-After`. Workers on every replica claim due items through
a materialized `FOR UPDATE SKIP LOCKED` selection under a lease
(<https://www.postgresql.org/docs/current/sql-select.html#SQL-FOR-UPDATE-SHARE>),
make their remote calls outside any transaction, and give the item back at
the generation they saw, so an event that arrived during the work runs the
item again and a fetched source ends in the same state in any arrival order.
`limits.concurrency` bounds the remote calls in flight per source and tenant
across replicas, one leased `inbound_slot` row per call, taken and given back
in two short statements. Idempotence is the inbox key and the generation; the
failure policy is ours: a network failure, `5xx`, `429` or `423` retries
after `backoff·2^(n-1)`, capped at `max_backoff`, with jitter, until
`max_attempts`, and every other refusal parks at once with a fixed reason
that names no value. One module, `retry`, owns the backoff, the
transient-or-poisoned verdict and the status tables of every loop of the
bridge's own (the start, the change-feed follower, the inbound workers and
the outbound sink), each lane keeping its numbers and its park rule. An
operator settles a parked item (retry or discard,
recorded with the token's subject and the reason) and replays work by
entity or by received range through `/operator/sources/{id}/…`.
The workers run one handler, `inbound::apply::Apply`, and every inbound step
is written inside it (our own design). An upsert reads the source's entity
as an R4 `Patient` through the source's declared resolution, keeps only the
identifiers, names, birth date, gender, deceased status and multiple birth
(without which two newborns who are not named yet are one patient) with the
tenant's local identifier (GDPR Art 5(1)(c)), feeds it to the identity
source as an ITI-104 Add or Revise Patient through the `ihe-iti` Patient
Identity Source (PIXm 3.1.0 §2:3.104.4.1), asks ITI-83 by the local
identifier for the pseudonym and ensures exactly one EHR for it, a `409` on
`POST /ehr` read again by subject (ITS-REST 1.1.0 EHR API). A `Patient` the
source links `replaced-by` to another of its identifiers is forwarded as a
Resolve Duplicate Patient (§2:3.104.4.2) and ensures no EHR: the bridge
decides no merge. A removal at the source sends nothing, the item
is done, and the failures queue asks a person to look (`needs-decision`, `patient-removed-at-source`). A source
that declares `removed_on` is read first. While it still has the patient, the item runs again up to `max_attempts` and is then
listed the same way: a told removal registers nobody, since the person can be erased here already. A revision that states a number alone would take the name and the birth
date from the identity source (§2:3.104.4.1.1), and after a Remove Patient no query returns the number
(§2:3.104.4.3.3), so a late result would not find the EHR. An inbound event
never deletes an EHR (WGBO, BW 7:454 lid 3). A refused feed parks the item,
and a `5xx`, `429`, `423` or no answer runs it again. A source that declares
no resolution parks its items as `resolution-undeclared`. Under `[audit]`
each feed is recorded as the system's PHI import and each EHR the handler
creates as a create on the CDR, beside the BALP ITI-104 Source and ITI-83
Consumer records, each place taken in the audit outbox before its step.
An HL7 v2 sender cannot be asked for its patient again, so the face stores
the ADT patient triggers (A01, A04, A05 and A08 of IHE ITI-8, A28 and A31
of ITI-30) with the minimised `Patient` the v2-to-FHIR maps wrote as the
event's body, and A40 and A47 with the source's merge statement, MRG-1
`replaced-by` PID-3. The body is sealed under `[state.seal]`, keyed by
the message (its sender, type, MSH-10 and a digest of its content) and
stamped by EVN-2 or MSH-7. The work item names the event
that moved it to its generation, and the handler applies the waiting events of
the patient up to that one in the order they came in. An update is the whole
`Patient`, so of updates in a row that name one person in one way the newest
alone is applied when it states no less; a merge is a fact nothing replaces. It names two patients, so it waits, by
the retry policy of `[inbound]`, while an earlier event about either of them is
on its way: a registration, from whichever source, or a merge into the patient
that ends, which the event names beside its sealed body (`survivor`). After the
last attempt it is parked as `merge-awaits-registration` (#3813). While an
operator is asked whose one of the numbers is, the merge waits with no attempt taken and no entry of its own, and what answers
the question wakes it in the same transaction (`inbound::question`). It is parked as `merge-number-in-question` only when the
message in question is cleared, and as `merge-behind-discarded` when it is discarded after the merge came and the merge names nobody, whatever was applied about
the number since (`question_dismissed_at`). An applied or settled item wakes the merges about its own number and about the number it was merged into. The sealed body
holds the name and the birth date the message states of the survivor (PID-5, PID-7), and these are compared with who has that number
(ITI-78): another person, or another name or birth date when it states that alone, parks it as `merge-into-another-person`. A merge that does not state both is parked as `merge-number-changed-since` when an event that came after it was sent to the index and differed there in one of them (`holder_changed_event_id`). A merge waits while a worker applies a registration under the number it goes into, also one of another source that came later, since that one can give the number to somebody else before the merge arrives (#3896). While a worker applies a merge, a registration of another source that differs under the number the merge goes into waits: the merge writes that number (`merges_into`) before it looks, and the registration writes its change before it looks, so one of the two sees the other and no lock is held over a call. The item keeps that number until it is tried again, so the entry of a merge of a webhook source, whose event carries no record, shows both numbers, and two such merges that go into each other are parked at once as `merges-into-each-other` (#3834). What the recovery poll found has no event, so the item holds when it was found (`marked_at`). The retry of a merge that is compared with nobody states the merge as its entry showed it, with how often something came about the number it goes into (`changes`): the retry holds the rows of that number while it compares, and does nothing when they differ. Before each event is fed the
worker holds its item for another lease, and stops when another replica took the item since. A process that stands still for a whole lease between the two can still send one old event late. An item that is
due keeps its place in the queue when more is said of its patient; a merge goes to
the end, behind the registrations it needs. The body is cleared once its event is
applied and a later one waits, in the transaction that marks the item done, when an operator
discards it, and once it has been parked past
`[inbound] parked_body_retention` (GDPR Art 5(1)(c) and (e)), which the history says of a merge and of a death, and a death that went stays counted on the entry (`says_death` without a body) and is told a day before. A question about whose the number is outlives its body, as `number-still-in-question` (`question_cleared_at`): nothing says any more whom it was about, so no event closes it, one beyond doubt of the patient who has the number is applied beside it, and the rest waits until an operator dismisses it (#3908). The person such a question was about can still be sent under the number after the dismissal, so the item keeps that it was dismissed (`told_apart_at`), and what is sent under the number is compared as while the question was open until an operator says that the number has one patient (`has-one-patient` in `failure_history`): the two were one, or the other one has a number of their own. Nothing is kept of that other person, so the bridge cannot tell this by itself. A question that was dismissed before `0038` has no such mark. An event
carrying a body whose stamp is older than the one its patient applied or
waits on is stored as superseded, with no body, and moves no item. The latest stamp of all that was applied counts, whichever
event came last (#3831), and a time more than 15 minutes after the arrival of its message is none (#3829). A merge is
no older state of its patient, so it keeps its body and its item is parked as
`merge-older-than-applied`: the number can be somebody else's since, so an operator
has it applied or drops it (#3816). A refused update holds what waits behind it, but for a later
update of the same person that states a given name and a birth date where the refused one did, also when its stamp is older than what waits behind that one: that one corrects it, so it is applied in its place and the rest
follows in order. While a person is asked whose the number is, one that can be of the patient who has it corrects nothing: it says neither all of the refused one's given names, birth date and sex, nor a name or a birth date of theirs that the patient in the index does not have, or it leaves out an identifier system the refused one has (#3903). A refused one that leaves out the given name or the birth date says too little to be known as another person, so one that states both and differs in nothing still corrects it. Updates in a row count as one only when the given names in their order, the birth date, the sex and the birth order are the same. A discard drops the refused event alone; a merge behind it is parked on its own
as `merge-behind-discarded`, since the number can be somebody else's (#3813). When the discarded event asked whose the number is, an
update the bridge had received by then that leaves out the given name or the birth date is refused under the same question, until an update
of the number is applied (`is_in_doubt`).
An A02, A03, A11, A12 or A13 enters the intake when PID-29 or PID-30 says anything
of a death, and so does an A13 that cancels the discharge which alone stated it. A
row for each patient number (`placed`, kind `death`) keeps every statement that
stands, by the digest of its visit, with its times, and the visit follows the same
decision. An ITI-104 revision brings the whole `Patient`, so a message that leaves
the death out is handed on with the one that stands. The row also names which other
details the index was given, never their values, and holds the death it was last
given. A message that leaves a detail out is handed on only when the death that stands
is another than that one, and is listed either way. The face
answers `AA` only after the store commits and `AE` when it cannot, so the
sender sends the message again. The trigger set and the storage rule are
our own design.
A laboratory report of an HL7 v2 sender is mapped by the project
`hl7v2-laboratory` onto `ferrobridge_laboratory_report.v1.1.0`, one composition
for each report. `tools/hl7v2-templates` writes the templates from the
published CKM archetypes, unchanged, with the OPT 1.4 writer of `openehr-its`,
and it requires nothing a device beside the patient leaves out. The mapping
holds no list of codes: a code is stored as sent, with its published system, and
a translation is the terminology server's. The status alone becomes an at-code,
since the archetypes fix it, by the definitions of FHIR R4 `observation-status`
and `diagnostic-report-status`. The device stands with its result, as OBX-18
names it there. No specification governs the set: our own design (#3079).
A document (MDM) is mapped by `hl7v2-document` onto `ferrobridge_document.v1.0.0`:
`COMPOSITION.report.v1` with its number and statuses, and `CLUSTER.media_file.v1`
in its open slot with the bytes as sent, since the CKM publishes no entry
archetype for a whole document. Our own design (#3087).
A vaccination (VXU) is mapped by `hl7v2-vaccination` onto
`ferrobridge_vaccination.v1.0.0`: `COMPOSITION.report.v1` with one
`ACTION.medication.v1`, whose steps tell a dose given (`at0006`), one given in
part (`at0158`) and one not given (`at0018`) apart. The batch, maker and expiry
stand in `CLUSTER.medication.v2` and the dose in `CLUSTER.dosage.v2`. A record told
from history carries its source, with its code, as the action's comment. Our own
design (#3088).
A visit (ADT) is mapped by `hl7v2-visit` onto `ferrobridge_visit.v1.0.0`:
`COMPOSITION.encounter.v1` with its times, place and clinicians in the event
context, and its class, admission type and reason in one
`EVALUATION.reason_for_encounter.v1`, and a death in one
`EVALUATION.death_summary.v1`. The places are ordered by when each admission or
transfer happened, a cancelled transfer is the one its EVN-6 names,
and a cancelled admission withdraws the composition only while every version of it
is the bridge's own. The hospital service and the discharge
disposition have no published archetype and are declared as losses. Our own design
(#3086).
Recovery is the receiver's job for a webhook source that retries nothing on
its own: a source declares a `redeliver` call, made when a replica first
leads the source and after a run of `503` answers, and `reconcile` polls
that read the entities changed since a cursor per tenant and mark each one
due. One replica runs a source's recovery under the lane lease
`inbound-recover:<source id>`, and a cursor (`inbound_cursor`) moves only in
a transaction that fences the generation that read it. Every recovery call
goes through a `ferrohealth-smart` `OutboundClient`, one per source version
and credential, which presents the credential's client certificate, gives a
call 30 seconds and one try, and follows no redirect. The schedule and these
limits are our own design, since no specification governs them.
A `fhir-subscription` source receives R4 notifications of the Subscriptions
R5 Backport IG STU 1.1.0
(<https://hl7.org/fhir/uv/subscriptions-backport/notifications.html>) on the
same route, the `rest-hook` channel of the NL Generic Functions notification
page; each event becomes one work item keyed by the subscription and its
event number, `fhir_subscription_state` keeps each subscription's status,
highest event and gap, and the recovery leader recovers a gap through
`$events` (errors.html).

**Dependencies, verified against crates.io on 2026-09-12**, with `jiff`
re-verified on 2026-09-15 when the facade added it, and recorded in
`docs/VERSIONS.md`: `openehr-base`, `openehr-rm`, `openehr-its`,
`openehr-sdt`, `openehr-query`, `openehr-term` 0.0.134 (re-verified on 2026-11-08); `serde-saphyr` 3.0.0 (the
maintained serde YAML with anchors, aliases, merge keys and spans;
`serde_yaml` is archived, `serde-yaml-ng` and `serde_yml` unmaintained);
`jsonschema` 0.66.1 with `default-features = false`; `axum` 0.8.9, `tower-http`
0.7.1, `reqwest` 0.13.5 with rustls, `backon` 1.6.0; `sqlx` 0.9.0 for checked
queries and the state store, `tokio-postgres` 0.7.18 for binary `COPY`; `jiff` 1.0.3 for the bridge's own timestamps (openEHR partial
dates stay in their lexical form in `openehr-base`; FHIR primitives keep theirs
in `fhir-types`); `sha2` 0.11.0; `insta`, `proptest`, `wiremock`,
`testcontainers` 0.29.2 for tests. Consuming `openehr-its` with
`default-features = false` and the `opt14`, `json`, `rest` and `rest-client`
features (since 0.0.71 the DTOs ride `rest` over serde and `http` alone, and
`rest-client` is the generated client, so `axum` no longer arrives through the
ITS crate), and `openehr-sdt` with `flat` alone (which carries both Web
Template builders and implies `openehr-its/opt14`) keeps `moka` out; the
transitive cost (`quick-xml`, `reqwest`) is accepted and recorded here; `openehr-am` 0.0.134
is taken directly for the OPT2 types. `openehr-adl` (until a CDR serves ADL 2 as text alone),
`fhir-terminology`, `fhir-model` and every FHIRPath crate stay out.

The HL7 v2 face (#254), verified against crates.io on 2026-09-25, takes five
crates the lock already carried: `tokio-util` 0.7.19 with `codec` for the MLLP
frame codec and `bytes` 1.12.1 for its buffer, `encoding_rs` 0.8.42 for the
MSH-18 character sets (ISO 8859-1 through `mem::decode_latin1`, because the
WHATWG label decodes as windows-1252), and `logos` 0.16.1 with `chumsky`
0.13.0 for the condition and target grammars of the v2-to-FHIR ConceptMaps,
the pair `openehr-query` builds its AQL parser on. `hl7-mllp-codec` and the
other v2 crates stay out.

The plain MLLP lane for devices without TLS (#1918) takes `ipnet` 2.12.2,
verified against crates.io on 2026-11-12 and already in the lock through
`ferrohealth-server` and `hyper-util`, for the CIDR networks a device
connects from. Its ground and its rules are our own design, since no
specification governs them. HL7 MLLP Release 2 defines no security layer,
and IHE ITI ATNA (ITI TF-2, ITI-19) adds TLS for a node that supports it, so
TLS with a client certificate per sender (#1638) stays the default and the
plain listener is an explicit exception for devices.

The senders are `mllp` inbound sources of the state store (#2061), routed by
MSH-3 and MSH-4 (HL7 v2.9 §2.14.9) through `inbound_route_mllp`. A route's
`certificate_subject` and `source_cidrs` read as `inbound::verify::Verifier`
proofs (`mtls` against the client certificate's subject alternative names,
`network` against the peer address), and every proof a route holds must
hold, through the `Proofs` set the HTTP intake verifies with too. The TLS
listener needs a route with a certificate proof and the plain listener one
with a network proof. Its source carries the per-sender settings. A message
whose connection fails a proof of its route is answered `AR`, and its plain
connection closed
(`Connection::close`); a message the store cannot route is answered `AE`.
The file keeps the listeners alone (`listen`, `[hl7v2.tls]`,
`[hl7v2.plain] bind`, the timeouts and `frame_limit`), so a new source never
adds a port, and the TLS acceptor reads its client CA file again when the
file's modification time changes. The routing store is our own design.

The profile validator (#437), verified against crates.io on 2026-10-15,
takes `flate2` 1.1.10 on its pure-Rust `rust_backend` and `tar` 0.4.46
without its default `xattr` feature for the `.tgz` form of a FHIR package,
the pair FerroFED reads its packages with.

The FHIR Mapping Language engine (#2051, `src/structuremap/`) renders a
source's own JSON as FHIR R4: a map in the R5 mapping language
(<https://hl7.org/fhir/R5/mapping-language.html>, section 7.8, grammar
`mapping.g4`; a map opens with its `/// url` and `/// name` metadata,
section 7.8.0.3, and #2925 records where the grammar disagrees)
runs over an instance of a logical model, a `StructureDefinition` of `kind =
logical`, which `structuremap::openapi` generates from the schema a
source's `OpenAPI` document publishes. The maps are console files of the
mapping revision under the `structuremap` root, one `.map` file per map
and one JSON `StructureDefinition` per logical model: a save or an apply
reads every one, refuses a map outside the grammar, a URL two maps carry or
a JSON file that is no logical model, and the boot load and a reload on any
replica swap the engine over them in with the rest of the set. A webhook
source's `resolve` (#2225, `inbound::resolve`) names the map that renders
its `GET` answers as the `Patient` `inbound::apply::Apply` feeds; each call
is a path below the tenant's `base` with only `{entity}` substituted, and a
source write naming a map the running revision does not hold is refused
(our own design). FHIRconnect maps openEHR to FHIR and
cannot describe another source, so this second language serves the inbound
sources. The grammar leaves `fhirPath` a placeholder, so an embedded
expression is parenthesized or runs to the next clause, as the tutorial
writes it, and `ferrobridge-fhirpath` evaluates it with the map's variables
bound by name over untyped logical-model nodes. `translate` (#2118) sends
a `Coding`, or each coding of a `CodeableConcept` in order, with the map URL
to `ConceptMap/$translate` through `ferrobridge-term`, since R4 takes a code
only with its system; the first coding with exactly one accepted concept
answers, and a refusal, no translation or two concepts stop the map. The
engine stays synchronous behind a `Translate` seam: the lane runs it with
`Engine::transform_blocking` on a blocking thread, where the terminology
call waits with `Handle::block_on`. `dateOp` and `escape`, which R4 leaves
undocumented, are refused.

**The failures queue.** No specification governs a failures queue: our
own design. The operator console reads one queue of every record a lane
could not map or deliver (`failure`, `0013`): an OMOP ETL refusal of a
composition, a parked change-feed event, a parked inbound work item, a
facade write the mapping refused and an HL7 v2 message answered `AE` or
`AR`, once per lane and record, named by id alone with the lane's reason and
never a clinical value. A lane writes its row in the transaction that parks
or settles its own (the dead letter, the work item), and the ETL writes
its refusals once a run is recorded, so the queue never says what the lane
does not. A refusal that names no composition (a row of the query that cannot be
read, a visit, also one of the load after the change feed) is one failure per
mapping and reason under its newest run: the next run counts one more try, and
no retry can read it. A FHIR resource `etl fhir` refuses is named by its system and
its `type/id`, or its place in the input: a later load that takes it resolves it, and
no retry can read the file again. A resource id may point at a person, so it is in the
queue and the report and never in the log. A failure is open (needs a mapping change, waiting to retry,
parked, or needs a decision), resolved when a later run of its lane takes the record (an ETL run
that committed the composition or found it committed, a replay, an applied work
item) or dismissed by an operator. A full run or a retry that would have read the
record and did not resolves nothing: the composition may be deleted, moved or out
of the query, so the failure stays open with a `not-seen` step (`0016`) for a
person to look at; a refusal again opens a resolved failure, and a dismissed one when its reason
code is another. `failure_history` keeps every step. An operator's retry or
dismissal goes through the failure's lane: a retry run of the selected
compositions under the ETL lease, the dead letter's decision, the work
item's, while a facade or HL7 v2 failure, whose body the bridge does not
keep, waits for its sender to send it again; assignment and notes change
the queue alone, and each action writes an audit line.
An allergy whose allergen came in words is a question (`allergy-stored-in-words`,
`allergy-in-words-beside-another`). The question and its answer stand on the allergy of the patient
(`placed`), and an entry reads from there which compositions it asks about (`allergies_in_words`, `0028`),
so an erased, moved or changed allergy needs no second bookkeeping. No entry holds a word, since the words are
read in the application that shows the record, where the right to see them is checked and logged. A person
answers for one allergy of one patient that it names an allergen or that it says there is none, and a
dismissal does not close the entry. That there is none is taken once the CDR no longer holds that allergy,
since the entry is what reminds a person to delete it.

**Whose number it is.** No specification governs it: our own design. A source can give a number to somebody
else, and the pseudonym then still leads to the record of the first. So before anything of a message is stored,
the bridge asks the identity source who has the number (`identity_source::holder`, ITI-78) and compares the given
name and the birth date. Both different is another person: an HL7 v2 message is refused with `AE`, a patient event is
parked before the index is fed, and a FHIR write that carries its `Patient` is refused with `409`. One of the two
alone can be a correction, so it is stored, told at PID-5 or PID-7 and counted
(`ferrobridge.patient_number.differences`, by what differs alone). An index that does not answer the question
stores nothing. One key opens that, `[identity_source] offers_patient_search = false`, with which the operator states that the index does
not offer ITI-78: a `404`, `405` or `501` is then stored as unasked, counted, `degraded` in readiness and one entry in the queue, and
any other failure still stores nothing. No status opens it alone. For a number with two active patients in the index, as around the day it is handed on, nothing says whose the pseudonym is: a message is
stored only when the two are one who stands there twice, with the same whole birth date and given name and no other sex, and it differs from them in nothing (`number-of-two-patients`, #3819). What was done before the first day that the index states of the holder's number (`Identifier.period.start`) is held
unless the given name, the birth date and the sex are the holder's wherever both state them and one of the first two is (#3877), a time in UTC counting as before when it was that day anywhere; a merged patient, who is inactive, is still who they were. A message that is stored already is answered as the first time. An operator can say that both are one
patient: the step `same-patient` in `failure_history` (`0029`) holds for the refused message until it is taken and for one other about the same two people (`failure.people`, a keyed digest; `people_used_at`), with
the patient event that message hands on (`inbound_event.same_patient`), and for a patient event until the next event about the number. Nothing of the answer of the index is kept.
That it confirmed the patient is noted in the pseudonym's entry of `[identity_source.cache]`, as a digest of the given names and the birth date
under a key each process draws at its start. The note goes with the entry: with its age, with the feed's gate and with whatever forgets the number, to which
a patient event the bridge feeds and a comparison that finds another person are added. A difference is never noted, nor a person into whom another was merged,
nor an answer that names more than one patient. A registration is compared with the index each time. An index without ITI-78 has the kept pseudonym asked for again (ITI-83) for each message, since nobody can be compared.
An index that states in its `CapabilityStatement` that it never writes one person over another (FerroPIX v0.0.79) decides that
itself: the bridge reads the statement each time it finds another person, sends the whole registration once and asks nobody. The
index refuses it with a `422` and a code. While a data steward is asked there, the item stays parked and is sent again when the
index announces an update of the patient, or after 15 minutes and ever later, for 30 days. An update behind the question that is beyond
doubt of the one active patient who has the number is applied meanwhile, a death too (#3870): the given names in their order, the family names, the
whole birth date and the sex are stated by both and are the same, the date is not 1 January, and the birth order does not differ. It keeps
its record and its place (`inbound_event.passed_at`), and nothing passes a merge. When the refused registration is accepted, the newest
that passed is applied again: as it is when it was recorded later, the name, the birth date and the numbers one after the other, since the index asks again when two of them differ at once; and under the name, birth date and sex of the refused one when one of the two times is not known. A death of a refused message is noted under the number once the index
took it (#3871), and a death that stands there goes along with an update that does not speak of one. One difference is then enough to hold a
message about that number, and what an operator said here counts for nothing. A merge is not part of the statement, so an operator
here is still asked about one. Our own design, with FerroPIX (#3847).

**Patients to look at.** No specification governs this: our own design. A registration that is applied can
still say that a number is of another person. PIXm 3.1.0 §2:3.104.4.1.4 leaves the answer to FHIR R4, and FerroPIX
answers a feed it took with issues of severity `warning`. The registration runs after the sender was answered, so
the answer cannot carry them. They stand with the work item (`index_notice`, `0031`) by kind and without a value:
`number` and `link` as long as the newest feed was warned of one, `last-day` (`0033`) as long as the newest one states a last day that is over and the index names nobody by the number, `patient` for a warning that names neither
or that is about the number the patient was fed by. The bridge's own comparison adds `given-name` and `birth-date` when one of the two differs from the index, before the
feed replaces it; when both differ the item is held. Those three stay until the item goes, since the next event
changes nothing and nobody may have looked yet. They are a list to look through and no entry of the failures queue:
newborns are named and names corrected every day, and a number system the index does not know is every patient of
a source. Two patients who are joined are not compared. The log has the counts of each feed.

**A run's record.** No specification governs the run history: our own design. An
ETL run is in the run table of the bridge schema before it reads anything, and a
run that cannot be recorded there does not start, so no run goes on unseen. It is
recorded again when it ends: finished with its report, or broken off with the name
of what stopped it (the CDR, the CDM database, the terminology server, the
settings, the closing checks or a lost lease). The history keeps that name alone,
since an error's text may repeat what a source answered; the log has the reason.
The connection that writes a run holds a PostgreSQL advisory lock on it, so a run
with no end and no lock is one whose process died, and it reads as never ended.

**The operator action record.** No specification governs it: our own
design. Every change an operator makes through the operator API is kept in
the state store (`operator_action`, `0014`) where it is taken: the audit
line of a save, an import, an apply, a reload, a register write, a
connection check, a run start, a retry, a dismissal, an assignment, a note
or a source change also writes its row, with the time, the subject of the
operator's token, the action, the fields of the audit line that name the
object, the reason the operator gave and the status. A route runs under the
record through a task-local (`operator::journal`) that the operator API's
router sets. The console reports an operator's sign-in through
`POST /operator/audit/sign-in`, recorded under the token's own subject. A
row names objects by id and digest alone and never carries a clinical value
or a token. A row that cannot be written is logged and the action stands,
since its audit line has gone out. The audit lines still reach the
hospital's audit repository as before the record existed; the record is
the operator console's read of them, newest first, filtered by date range,
actor and action.

**What a mapping compiled to.** No specification governs it: our own
design over FHIRconnect v1.0.0's and OMOCL v1.0.0's constructs.
`GET /operator/programs/{path}` reads a file's program from the running
load and names each step by one of six operations (select, read, look up,
set, check, write) with its paths: a FHIRconnect context's whole compiled
program, a model's or an extension's own methods, and an OMOCL file's
entries as the load validated them, which the ETL binds to a template at
its run. Its `/graph` draws the same steps as nodes from the templates
through the mappings to the targets. A count comes from where the bridge
keeps one: the traffic record counts each FHIRconnect context's records of
today at the facade, and the run history keeps the newest run's rows per
CDM table; the failures queue names the mapping a failure is charged to.
`GET /operator/templates` lists the templates the load compiled against and
the ones a context names, each with its archetypes, the contexts and OMOCL
files that map it and its state; the load keeps no template between loads,
so fetching them from the CDR again is a reload.

**Samples and test cases.** No specification governs them: our own design.
An OMOP dry run maps one posted composition with the running OMOCL set as
the ETL maps one, its concepts resolved over the `[cdm]` vocabulary through
a pool opened on the first dry run, and reaches no writer, so nothing is
kept. A validation holds a posted resource to a profile of the package set
`[facade] packages` names, the set the patient summary validates over, read
once at boot. A test case keeps a synthetic sample, its direction, its
template or profile and its expected output in the state store; a run maps
or validates the sample again and compares the output as JSON, and a
refused mapping's `OperationOutcome` is an output a case can expect.

**Connections.** No specification governs the connections list: our own
design. Every readiness indicator joins readiness through one watcher
(`connections::Checks`), which keeps the last six checks of each, the ones
readiness runs and the ones an operator asks for, with their time, state,
latency and the indicator's reason. A check readiness gives up on is kept
as down. The list names each indicator as a connection with its kind, its
address with no userinfo, query or secret, its direction, its section of
the running configuration and the lanes that reach it, read from the lanes
the boot summary reports. The checks live in memory, so a restart starts
the history again.
Today's calls to the CDR and the terminology server are counted by
operation (`connections::calls`): the CDR's engine counts each call under
its ITS-REST method and route template, every segment that is not a
resource or operation name written `{id}`, and the terminology client
reports each operation through its `Observer`. Each call counts under the
lane whose task made it, a task-local the facade, operations and operator
routes, the HL7 v2 face, the ETL run, the change-feed consumers and the
inbound workers set; a call made in a task one of them spawned counts with
no lane.

**The HL7 v2 message record.** No specification governs it: our own
design. The face counts each message it acknowledges once
(`hl7v2::messages`), under the message code and trigger of its MSH-9 and
nothing else of the message: an `AA` accepted, an `AE` or `AR` refused,
with the instant of the last, per day in the bridge's zone. A restart
empties it.

**The OMOP CDM catalogue.** No specification governs it: our own design.
`GET /operator/omop` and its tables and vocabulary read
`omop_cdm::catalogue` at each request over the run history's pool, two
connections opened lazily. Each table's rows are counted exactly in one
statement over the CDM schema's tables, with the rows whose concept column
(the first mandatory column referencing `concept`) carries concept 0; the
vocabulary rows carry their versions and concept counts, and the release
is the version of the vocabulary `None`. The newest run's rows per table
come from the run history.

**The facade's request record.** No specification governs it: our own
design. Two layers count each request under the FHIR base once
(`facade::requests`). The outer one sits outside the SMART guard, so a
refusal at the gate counts too, and times the request; the inner one sits
inside it and names the scopes and the client of the admitted caller. A
request counts as a read (read, vread, search, history, document,
capability, discovery) or a write per hour for 24 hours, and today's
refusals count by status and the code of the `OperationOutcome`'s first
issue, which `reply::issues` puts on the response. A count carries no
token, secret or patient identifier, and a restart empties the record.

**One owner per concern (#2148, #2247).** Each concern of the server has
exactly one module under `app/ferrobridge-server/src` that owns it, named in
that module's doc. The book's architecture page lists each owner with its
callers. No specification governs the split: our own design.

- **Requests:** the FHIR facade `facade` (its route permissions in
  `facade::guard`, the write in `facade::ingest`); the FHIRconnect operations
  `operations`; the operator API `operator`; the HL7 v2 face `hl7v2`; every
  inbound transport `inbound`; SMART Health Links `shl`; access tokens
  `smart`; assurance levels `assurance`; problem details `problem`; shared
  routes `mount`.
- **State:** the pool, migrations, row claims, lane leases and change
  notification `store`; the identity map, subject link and EHR resolution
  `identity`; owned resources `facade::owned`; the delivery record
  `outbound::delivered`; watermarks and dead letters `change_feed`; inbound
  sources `sources`; the inbox, work items, slots and cursors
  `inbound::store`; mapping revisions `mappings::revisions`; settings
  registers `settings`; link records `shl::store`; the audit outbox
  `audit::outbox`.
- **Outbound calls:** the CDR `cdr`, one `CdrClient` per process that every
  lane shares; the bridge's own token `credentials`; terminology
  `terminology`; the identity source `identity_source`; FHIR delivery
  `outbound::sink`; the ITI-20 feed `audit::feed`; inbound recovery calls
  `inbound::clients`; the CDM database `etl`.
- **Background work:** lane start `lanes`; boot `boot`; the change feed
  `change_feed`; the events lane `events`; the outbound lane `outbound`;
  inbound workers `inbound::worker`; the ETL `etl`; batch jobs `jobs`;
  backoff and the retry or park verdict `retry`.
- **Configuration:** the typed tree `config`; checked AQL `aql`; the mapping
  load path `mappings::compile`; the sets the server ships and their upload
  into the CDR `mappings::shipped`; the directory walk `walk`; the checker `check`.
- **Audit and reporting:** the access record `audit`; the usage report
  `usage_report`; the startup summary `startup`; the boot banner `banner`.

## 8. What each seam carries

- `openehr-mapping-core` to both language crates: a parsed header, a YAML
  value tree with positions, a registry lookup by `metadata.name` and by
  archetype id, a diagnostic; a resolved Web Template node (RM type,
  occurrences, `aqlPath`, node id), a canonical composition tree, path
  navigation and value read and write over it.
- `fhirconnect::resolve` to `fhirconnect::engine`: one immutable program, an
  `Arc`-shared value, with every path pre-resolved to a Web Template node or a
  FHIR element and every occurrence index structured.
- `fhirconnect` to the facade and to `fhirconnect::operations`: a composition
  tree plus a list of defaulted fields and warnings, or a FHIR resource set
  plus the same, or a typed refusal naming every failing element.
- `omocl` to `omop-cdm`: a record graph of typed rows for one
  composition, with natural keys, plus counted outcomes.
- the generated `openehr-its` ITS-REST client to the server's `cdr` module:
  one outcome enum per call with a variant per documented status, and a typed
  `ClientError` for every other answer; the `cdr` module keeps the upstream
  status and body beside each outcome, so the facade's status table diagnoses
  a refusal from what the CDR sent, and it is never an `Option` for a failure.
- `ferrobridge-term` to `fhirconnect`: typed lookup, translate and
  validate outcomes, with a failed call a typed error.
- `ferrobridge-hl7v2` to the server's `hl7v2` face: a parsed message with the
  header its acknowledgment echoes, or the `AR` or `AE` the parse already
  owes; then an R4 message Bundle with its counted outcomes, or a typed
  `MapError`. The face hands the Bundle's entries to the facade's ingest
  service as one transaction, the message named by MSH-10 and type as the
  `FEEDER_AUDIT` item, and recognised when sent again by its
  sender, device, type, MSH-10 and a keyed digest of its content, and
  answers `AA`, `AE` or `AR` from the ingest's
  `Ingested` or `Refused` (no specification governs the hand-off: our own
  design). The face and the FHIR facade are two faces over one ingest path,
  one identity map and one set of in-flight claims.
- `hl7v2::visit` to the ingest: a plan per ADT message, from what the message
  states (`read`) and what the earlier ones left (`plan`), reaching neither the
  store nor the CDR. The visit is found by the digest of PV1-19 and its issuer
  in `placed` (`0018`), whose record names the `Encounter` and which
  message, by EVN-2, last set each part, so a late message changes only what an
  older one set. A stated admit time (PV1-44) stands over one read from EVN-6
  or EVN-2, and the composition names the field a time was read from (no
  specification governs a late message: our own design, #3086).
- `hl7v2::known` to the ingest: which documents (TXA-12) and vaccinations of a
  message the bridge stored before, by digests in `placed` (`0018`), one row per
  document number and one per EHR for its vaccinations. The same content is
  passed over, and other content under a known number refuses the message (no
  specification governs a repeat in a new message: our own design, #3087,
  #3088).
  A message about a document or vaccinations that another one is storing waits
  for it as one about an order does, and is answered `AR`, reason
  `sent-at-the-same-time`, when that one still holds them. The claim stands in `placed`, so it
  holds in every replica, names the message and the CONTRIBUTION it is stored in, and is taken
  under the EHR too right before the commit. A new allergy is claimed the same way by its sender
  and allergen, and one that cannot be claimed is listed while the rest of its message is stored.
  A person lets go of a claim by dismissing the entry of its message (our own design, #3511,
  #3512, #3536).
- `hl7v2::wait` to the inbound intake: a message whose patient the identity
  source does not know asks the intake for a registration of the same
  identifier (`inbound_work`, by `inbound_work_entity`, `0019`), waits for it no
  longer than `registration_wait` with nothing held, and is then taken again or
  answered `AR` (no specification governs a registration that is applied later:
  our own design, #3111).
- `hl7v2::correction` to the in-flight claims: a message with results claims the
  digest of each filler order number (OBR-3) until its rows are written. Another
  message about one of these orders waits for the claim, 10 seconds at most, and
  is then judged by what the first one stored. When the claim still stands it is
  answered `AR`, reason `order-busy`, which asks for the message again: nothing
  is wrong with it (HL7 v2.5.1 §2.9.2.2). No specification governs two messages
  at one moment: our own design, #3351.

Identifiers cross every seam as distinct types: an `EhrId`, a version
container `HierObjectId`, an `ObjectVersionId`, a `FhirResourceId`, a
`PersonId` are five types, and the derivation functions in section 9 are the only places
they meet. The `EhrId` newtype is the CDR handle of the client and the FHIR
facade; the OMOP record graph, which a metadata-only consumer takes without
the HTTP stack, carries the EHR as the BASE `HierObjectId` it is on the wire.

## 9. Identity, failure and the specification's recommendations

The FHIRconnect engine chapter is explicitly "recommendations". FerroBRIDGE
pins each as its own decision, and the third pass moved one of them with the
draft upstream change.

- **FHIR identity.** The released chapter recommends a deterministic id as a
  hash of the composition UID and the entry path
  (<https://sevkohler.github.io/FHIRconnect-spec/build/site/FHIRconnect/v1.0.0/engine/id-management.html>);
  the open revision (specification pull request #94) recommends the
  `LOCATABLE.uid` of the composition's entries instead, citing the BASE
  uid-based predicate. By the owner's ruling on #1276 (2026-10-26) the facade
  and `$tofhir` use the released recommendation, one scheme on every surface,
  so the facade's read, its search and `$tofhir` give one occurrence one id;
  a test asserts it. Three facts pin the inputs. FHIR R4 `Resource.id` is
  `[A-Za-z0-9\-\.]{1,64}` and "once assigned, this value never changes"
  (<https://hl7.org/fhir/R4/resource.html>). An openEHR `OBJECT_VERSION_ID` is
  `object_id::creating_system_id::version_tree_id`, and only the leading
  `object_id` (the `versioned_object_uid`) is stable across updates (RM Common
  §OBJECT_VERSION_ID), so it is the composition uid the hash reads. An entry's
  `LOCATABLE.uid` is optional in the RM and most CDRs and templates leave it
  unset, so it does not enter the id. Where the section is silent our own rule
  fills it, labelled as ours: the hash is SHA-256 over the two fields, each
  framed with its byte length, rendered as 52 lowercase RFC 4648 base32
  characters with no padding, inside the FHIR id grammar
  (`fhirconnect::engine::identity::deterministic_id`). `meta.versionId`
  carries the `version_tree_id`. A hash over the full version id would change
  the FHIR id on every update and break the FHIR rule. The id map (the
  state store's `0003_baseline_identity.sql`, every identifier value stored
  as an HMAC and the person of an EHR sealed) records patient identifier to `ehr_id`, external to internal resource id,
  internal resource id to composition uid and entry path, and source resource
  `id` and `meta.versionId` to the mapping that consumed them, so a `PUT`
  resolves and a re-sent Bundle is recognised (section 4.6). One written entry records its rows in
  one statement, and each replica reads the rows no write changes (person to
  EHR, EHR to person, sender id to internal id, internal id to binding, which a move
  alone changes)
  through a copy bounded by `[state] identity_copy_entries`, which keeps only
  rows it found and serves only while its `LISTEN` session is connected (our
  own design). The acknowledged failure mode (a
  re-sent Bundle omitting one resource reads as a different mapping) is
  documented, not hidden. The store file records its schema (#298): this
  build writes and reads schema 4, the bindings of identity derivation 3. The
  ids of derivation 2 (an entry's `LOCATABLE.uid`, else a hash that also
  framed a split occurrence, over a `content`-only path) differ, and no
  deployment served the facade before the change, so a file of schema 1 to 3
  is refused at boot by name and its reset is to remove the file; a file with
  tables and no schema row is schema 1. A resource an outbound run creates (a
  further `hierarchy.split` occurrence or a `reference` target, #225) is bound
  under the id a SHA-256 over the parent's entry key, the creating mapping,
  the occurrence positions and the split's `unique` values derives, recorded
  with its parent, so the parent references it as `<Type>/<id>` and a read of
  that id maps the parent's entry again and answers the created resource (a
  contained resource has no independent identity, R4 references.html
  §2.3.0.8). The binding is recorded the first time the facade answers the
  parent, and the map wins from then on. A source `id` a store bound to two
  compositions answers `409`, and the refusal names each composition's
  resource id, whose update revises it.

  **The patient's number.** Beside the binding, the same statement records under
  which patient number a composition came in (`0020_patient_numbers.sql`,
  #3128): the identifier the identity source was asked with, once for each
  number, sealed under a `[state.numbers]` key and found by its HMAC. It is
  there for one purpose, an undone merge (#3091): the compositions that came in
  meanwhile can be told apart by nothing else, and the identity source has to be
  asked about the number again, which a digest cannot do. Every lane that
  commits for a patient goes through `Ingest::write_entry`, the one place that
  writes it. A number goes with the last composition it came with: on a
  withdrawal, on an erasure tombstone of the change feed
  (`identity::forget`), and when the identity source deletes the patient. A
  composition recorded before has none and is reported so (our own design).

  **An erased patient.** An erasure in the CDR takes every row of the state store that
  names the composition or the EHR (`identity::state::erased`, #3139), what the facade
  keeps for apps and links under the patient's address included. It takes no death and no
  patient event: a patient can have two EHRs and a number a second owner, so those go when
  the identity source deletes the patient. `placed_names` of `0025_erased.sql` says which
  ids each kind of `placed` names. A row that cannot be read parks its erasure. Audit
  records stay whole. `ferrobridge forget` (`erasure`) runs the same for one erased EHR,
  composition or number where no feed does, after the CDR or the identity source said that
  it holds nothing, and the CDR that it holds another EHR of the bridge (GDPR Art 17; how is our own design).

  **After an undone merge.** What came in under the number of the merged patient
  while the merge stood is in the survivor's record. `misfiled` asks the identity
  source who each number of a record is now, and calls a composition another
  person's only when the source answers the record's own subject at the same moment,
  for some number or for the pseudonym the record is kept under: then two persons
  stand, and no merge is mistaken for an undone one. A number that was given to the next
  patient looks the same, so `composition_number.joined` (`0037_joined_when_stored.sql`, #3895)
  keeps a digest of each pseudonym that was one patient in the index when the composition was
  stored. Only a person among them can be the one a composition belongs to. Of any other it is
  said that the number is another patient's now, no move is made, and a change is answered
  `AE` (#3894). An erasure takes the pseudonyms of its record out of the column. While the merge stands, what
  changes a composition goes into the EHR it stands in, that of either pseudonym, and
  anything new into that of the current one (`Ingest::changed_in`). It looks on an ITI-93 update, every
  hour under a lease, and when an operator asks, and it writes what it finds into
  the failures queue as the lane `patient-record` in the state `needs-decision`
  (`0021_undone_merges.sql`). A person moves or dismisses each one; nothing moves by
  itself and no setting changes that. A move commits the latest version in the right
  EHR and only then deletes the original (RM Common IM, Logical Deletion), each as a
  CONTRIBUTION whose audits name the reason and the other version. `composition_move`
  holds the move and the contribution uid it is sent under from before the CDR hears
  of it, so one that stops goes on and a lost answer makes no second copy, where the
  CDR keeps the uid a client gives. The rows that named the original
  (`composition_binding`, `consumed_source`, `composition_number`) name the copy
  from then on, in one transaction that drops every replica's copy of them, and a
  resource keeps its id. Until a person decided, a change to the composition is
  refused: `AR` on HL7 v2, `409` on FHIR. The compositions of such a record that no
  number is kept for are named and never moved. No specification governs any of this
  (#3091, our own design).

  Each occurrence of the archetype a context's start model mapping names is a
  resource of its own (#530, #1276), wherever the template places it: a
  `content` item, an item of a `SECTION` at any depth, or an instance
  repeating below another entry. The facade names the occurrences with the
  engine's own walk (`fhirconnect::engine::traverse::occurrence`), the one
  `$tofhir` names them by: the instance path follows the template path, the
  first instance at a repeating node keeps the template's predicate and every
  later one takes the 1-based positional predicate of its place in its
  container, as openEHR BASE Release 1.2.0, Paths and Locators, §Using
  Positional Parameters, writes it, so a composition that gains a second
  occurrence does not rename its first, and the path parses back and
  navigates to its occurrence. A context whose start is the composition
  itself names `/`. The binding records the path; a read, a vread or an `_id`
  search finds the occurrence by its path and maps the composition with every
  other occurrence removed, at any depth. A search query selects each node
  its `FROM` binds, and the facade answers the occurrences that hold every
  selected node; a row whose nodes lie in no occurrence, and every row of a
  search binding no node, answers every occurrence, of which `_id` keeps the
  ones it names (#658). `Bundle.total` is one `COUNT(*)` with the entry bound
  as `CONTAINS <class> x[<archetype>]` when the search binds no node and no
  `_id` and the template places the entry only among the composition's own
  `content` items (#661). AQL 1.1.0 §3.13.2.2 defines no direct-child
  containment, so `CONTAINS` also finds an entry nested in a `SECTION`; such a
  template, a bound node or an `_id` reads the rows and counts each entry
  once, and `_total=estimate` always answers from a count query. The place is
  positional, so removing or inserting an earlier item in a container in a
  later version moves the identity of the occurrences after it, the same
  property the released recommendation's entry path has. No specification
  governs how a row names its entry: our own design.

  A template may carry the start archetype at several nodes, as a patient
  summary holds one problem archetype under both its problem list and its
  past problems (#2810). FHIRconnect v1.0.0 is silent on that, so the rule is
  FerroBRIDGE's own. The program holds one root per node in template order,
  each with the repeating nodes above it and the mappings compiled against
  it (`fhirconnect::resolve::program::Program::roots`), and the walk names
  and maps the occurrences root by root, each root's in document order. The
  entry path is still the instance path, so the ids of the first node do not
  change and the occurrences under another node take ids of their own. A
  create writes the resource under the first root; an update keeps the entry
  under the root it sits in (`Program::writing_at`), in a single write and in
  a transaction. A template whose nodes for the archetype lie one below
  another is refused (`fc-unresolved-archetype-root`), since an inner
  occurrence would map inside the outer one's resource as well, and so is a
  template with no node for it.

  ```mermaid
  flowchart TB
      E["Occurrence of the start archetype"] --> P["Entry path: the template path,<br/>a later instance by its place in its container"]
      P --> M{"Identity map has<br/>this occurrence?"}
      M -->|"yes"| K["Use the recorded FHIR id<br/>(the map wins once written)"]
      M -->|"no"| B["id = SHA-256(versioned_object_uid, entry path)<br/>base32, 52 characters, as $tofhir derives it"]
      B --> W["Record in the map"]
      W --> V["meta.versionId = version_tree_id"]
      K --> V
  ```
- **Patient identity.** The bridge keeps no patient identity of its own.
  Every EHR is keyed by the patient's pseudonym, which the identity source
  (`[identity_source]`, a PIXm Manager; FerroPIX is the reference) holds in
  `pseudonym_domain`. The facade and the inbound engine ask for it over ITI-83
  by `POST`, so the source identifier never sits in a URL (PIXm 3.1.0
  §2:3.83.4.1.2.2, <https://profiles.ihe.net/ITI/PIXm/3.1.0/ITI-83.html>),
  through the published `ihe-iti` PIXm Consumer (`identity_source`).
  `EHR_STATUS.subject.external_ref` names the pseudonym as a `PARTY_REF` of
  type `PERSON` whose namespace and `GENERIC_ID` scheme are the domain (RM
  Common IM §4.2.1.1), so no direct identifier reaches the CDR (GDPR Art 4(5),
  Art 25(1), Art 5(1)(c)). The `Patient` logical id takes one of two forms:

  | Deployment | `Patient` logical id | `Patient/<id>` resolves through |
  |---|---|---|
  | A `Patient` party context is loaded | The party's `versioned_object_uid` | The sealed `party_person` table of the state store (party uid to pseudonym); on a miss, a party read, its identifier asked over ITI-83, and the answer recorded |
  | No `Patient` party context | The pseudonym | Nothing: the id is the person key |

  The `party_person` row is written when the facade creates or updates the
  `Patient` and on the first resolution of a party it does not know, and
  rewritten when the accepted identifier changes; a rendered subject reverses
  it, and a pseudonym with no row renders as a logical reference by
  identifier. A subject named by identifier, and a `Patient` itself, is asked
  of ITI-83 by its identifier in an accepted domain. ITI-83 takes one
  `sourceIdentifier` (PIXm 3.1.0 §2:3.83.4.1.2.1) and the order of
  `Patient.identifier` carries no meaning, so the bridge asks by the first
  domain of the caller's ordered list the `Patient` carries one in,
  and an identifier without a system, or none in an accepted domain, is a
  `422` naming the list (our own design). Each caller has one list and no
  list adds to another: a caller of the facade `source_domains`, an MLLP
  source the `patient_domains` of its own document, a tenant its
  `identifier_system`, so one sender never names a patient by the numbers of
  another (our own design). A failed query is a typed refusal
  naming the upstream status, and never an EHR under another subject: `422`
  when the identity source knows no such patient, does not know the domain
  (PIXm 3.1.0 §2:3.83.4.2.2.3), or holds no single pseudonym, `503` on a timeout, a transport failure, a `429` or a `5xx`, and
  `502` otherwise (R4 http.html leaves an upstream failure to the server: our
  own design). A patient-scoped token's launch patient and every search
  subject resolve the same way, the identity map first and on a miss the
  party read and ITI-83, so a `Patient` with no party the CDR holds reaches
  no data (our own design). Under `[identity_source.cache]` each replica
  keeps the answers, keyed by the HMAC of the source identifier, while the
  deployment's PMIR subscription (ITI-94, held by one replica under a lane
  lease) is `active`, and drops them whenever it is not. Each ITI-93 message received at `/pmir/feed`, admitted
  only for a listed client's token, forgets the identifiers of the patients
  it updated, and every answer for a merge or a delete (which may name the
  person without the identifiers that resolved to it), on every replica
  before it is acknowledged,
  because a merge or an unmerge changes what ITI-83 answers (PIXm 3.1.0
  §2:3.83.4.2.2.5, PMIR 1.6.0 §2:3.93.4.1.3; our own design). Under `[audit]` the bridge records each ITI-83
  exchange in the audit outbox as the PIXm Query Consumer `AuditEvent`
  (PIXm 3.1.0 §2:3.83.5.1.1). `person_id` maps one
  `ehr_id` to one person on the OMOP side; reconciling one person across
  several EHRs is a deployment decision the CDM leaves to the ETL, and the
  bridge does not guess it.

  ```mermaid
  sequenceDiagram
      participant C as Caller
      participant F as Facade
      participant M as Identity map
      participant P as Identity source (ITI-83)
      participant R as CDR
      C->>F: write naming Patient/<id> or an identifier
      alt Patient/<id> under a Patient party context
          F->>M: party uid to pseudonym
          opt no row
              F->>R: GET /demographic/person/<uid>
              F->>P: POST $ihe-pix (sourceIdentifier, targetSystem)
              F->>M: record party uid to pseudonym
          end
      else an identifier
          F->>P: POST $ihe-pix (sourceIdentifier, targetSystem)
      end
      F->>R: GET /ehr?subject_id=<pseudonym>&subject_namespace=<domain>
  ```
- **Party identity.** A resource a party context serves (section 4.11) takes
  its id from the CDR; the identity map records only a `Patient` party's
  pseudonym (the patient identity bullet above). The id is the
  `versioned_object_uid`, the `object_id` of the `VERSIONED_PARTY`, and never
  the full `OBJECT_VERSION_ID`; `meta.versionId` carries the `version_tree_id`.
  The ground is the one above: only the `object_id` is stable across versions
  (RM Common §OBJECT_VERSION_ID), and an R4 `Resource.id` "never changes", with
  the grammar `[A-Za-z0-9\-\.]{1,64}` (<https://hl7.org/fhir/R4/resource.html>).
  A composition entry needs the map because one composition holds many
  resources under entry paths and splits. A party is the resource, with no
  entry path and no split, so its own stable uid is the id. One `PERSON` may
  be served as both a `Patient` and a `Practitioner` under the same id, because
  FHIR scopes a logical id to its resource type
  (<https://hl7.org/fhir/R4/resource.html#id>). No specification governs the
  correspondence: our own design.
- **OMOP identity.** Every CDM v5.4 primary key is a 32-bit `integer`
  (`OMOP_CDMv5.4_Field_Level.csv`), so a content hash cannot be the surrogate
  key: the birthday bound puts a collision near 65,000 rows. The surrogate keys
  come from PostgreSQL sequences, and a bridge-owned side table in its own
  schema beside the CDM maps the natural key (`ehr_id`, `versioned_object_uid`,
  archetype path, occurrence) to the surrogate id and the load watermark. That
  table is what lets a re-run replace its earlier rows, and it keeps the
  openEHR identity in `*_source_value` as the OHDSI convention reserves it
  (The Book of OHDSI, ETL chapter). No specification governs this: our own
  design.
- **Failure policy.** Element-level failure is a typed error that fails the
  unit or is reported as a first-class issue; it is never a log line. FHIR:
  transaction all-or-nothing, batch per entry (section 4.6). OMOP: one
  composition's record graph all-or-nothing (section 5.1). Upstream: a refused
  call, a failed terminology lookup, a timeout, a `204` on a deleted
  composition for a read that expects its content (the facade's read answers
  it as `410`), an ambiguous concept match are each a typed error carrying the
  upstream status and body, never a default, never an empty value (the
  reference OMOP engine turns a CDR outage into "no visits"). The ETL's
  deletion check reads the same `204` as the deletion signal it asks for
  (section 5.1), and a call there with no documented answer is the typed
  error.
- **Type coercion** is strict (section 4.4).
- **PROGRAMMED mappings and `CustomMapping`** are named Rust functions
  registered at build time; there is no runtime plugin loading (sections 4.4,
  5.2).
- **Version mismatch** between mapping version, grammar version, archetype
  revision, template `sem_ver` and profile version is a refusal at load time
  (section 4.3).
- **Provenance.** Inbound, every defaulted or engine-set value is recorded in
  `FEEDER_AUDIT` (`originating_system_item_ids` carrying the source resource
  `id` and type, `originating_system_audit.version_id` carrying
  `meta.versionId`, `system_id` naming the bridge, `feeder_system_audit.time`
  the moment it handled the content, and `other_details` of the same audit
  what a time or a composer nobody stated was filled with, which no reader
  takes for a stated one); outbound, a `Provenance`
  resource with `entity.role = derivation` names the composition version and
  is present in every `$tofhir` Bundle (<https://hl7.org/fhir/R4/provenance.html>).
  The CDM has no provenance element, so the OMOP side records provenance in
  the bridge-owned side table only. No specification governs the shape beyond
  those two: our own design.
- **The caller at the CDR.** The bridge validates each caller's token and
  reaches the CDR with its own credential, never the caller's token, which
  names the bridge as its audience (RFC 9068 §4), or, under the onward lane
  below, with a token exchanged for the caller. The CDR writes who committed
  each version from the credential it authenticated (#2002): RM common
  master04 §Audit Details makes `committer` the "identity ... of user who
  committed the item", and a CDR that derives it, as the reference CDR does
  under EHDS Art. 13(4), refuses a stated committer that says more than its
  own. ITS-REST 1.1.0 (§openehr-version and openehr-audit-details) makes
  every commit header optional ("None of these headers are mandatory"), so
  a single write states `change_type` and `system_id` (the bridge) in
  `openehr-audit-details` and no committer. A CONTRIBUTION's `UpdateAudit`
  requires one (`schemas/common/UpdateAudit.yaml`), so each `UPDATE_AUDIT`
  names the authenticated party and nothing more: the bridge's own client
  credentials client as a `PARTY_IDENTIFIED` of its client id, a Basic user
  as one `DV_IDENTIFIER` of `[cdr] committer_issuer` and the user, an
  exchanged token as one `DV_IDENTIFIER` of its `iss` and `sub`, and the
  bridge by `system_id` when the CDR authenticates no credential of the
  bridge's. The facade caller reaches the record through the access record
  below and, for a machine, as the originating system. This replaces the
  earlier design (#532), which stated the facade caller as the committer and
  which such a CDR refuses. Which form names the authenticated party is our
  own design.
- **The access record** (the owner's decision on #1301; implementation
  #1377). The facade records every access an authenticated caller makes
  itself. ITS-REST 1.1.0 carries no end-user identity on a read
  (§Authentication and authorization mandates no scheme, and
  `openehr-audit-details` applies to commits only), so the CDR's access log
  names the bridge's credential. That record cannot meet Regulation (EU)
  2025/327 Annex II 3.2, which asks for "the specific natural person or
  persons having accessed" (b), the categories (c), the time (d) and the
  origin (e) on every access event. The bridge is the one system that knows
  them for a facade access. For each read, vread, search, history, create,
  update, delete, transaction, `$tofhir` and `$toopenehr`, the bridge
  builds the Annex II 3.2 record through the family's `ehds-logging`, with
  the categories classified from the template and archetype ids the request
  reached. It sends the record as an IHE BALP `AuditEvent` through
  `ihe-atna` over the ITI-20 ATX: FHIR Feed to an Audit Record Repository
  the operator configures. This is BALP §1:52.4.1.1's server-side record
  (Figure 1:52.4.1.1-1, interaction 3), with the token pattern of
  §1:52.4.2.2.
  - **Fail-closed recording.** An access whose record the recorder cannot
    take is refused before the CDR is reached, the `AuditRecorder`
    contract of `ihe-atna`. No specification governs this: our own design.
  - **The other surfaces.** The HL7 v2 face writes a BALP create record per
    committed message with the system as its agent (ITI-20 Table
    3.20.4.1.1.1-1, "PHI-import") and no Annex II 3.2 record, since no
    natural person sits behind an MLLP message. The OMOP ETL reads in batch
    under the bridge's own CDR credential with no individual behind the
    read, and the operator API serves mapping files and no health data, so
    neither writes a record of its own. The CDR's record of an ETL read
    names the ETL client correctly, and the `ferrohealth-smart` audit line
    stays the request log of every guarded surface. This scoping is our own
    design.
  - **The component boundary.** Art 2(2)(n) and (o) define the
    interoperability and logging components each as "independent of" the
    other, and Art 30(1)(b) asks that no other component adversely affects
    them. Both crates are pinned exactly, and only `app/ferrobridge-server`
    links them. An architecture test fails when `eehrxf`, `fhirconnect` or
    `openehr-mapping-core` reaches either crate, the shape FerroFED's
    decision A58 holds.
  - **The onward exchange.** Under `[cdr.endpoint.credentials.onward]` each facade
    request reaches the CDR under its caller, so the CDR's own record names
    the clinician too. The bridge exchanges the caller's token through
    `ferrohealth-smart`'s onward client: RFC 8693 §2.1 token exchange
    (`docs/specs/ietf-oauth/rfc8693.txt`), naming the CDR by `resource` or
    `audience`, or the RFC 7523 §2.1 JWT bearer grant with the Microsoft identity
    platform's on-behalf-of parameters (`docs/specs/entra-docs/`). The issued
    token is checked for its issuer, audience, lifetime, actor and person
    (`iss` and `sub`) and cached under the caller's token and the target
    within its expiry. A machine keeps the bridge's own client credentials
    token, since the on-behalf-of flow "only works for user principals"; a
    user of this organisation is exchanged at the SMART issuer and another
    party's professional at a `federation` issuer; every other caller is refused with
    `403`, and a failed exchange fails the request, never falling back to the
    bridge's credential. Which caller is exchanged, and the status of each
    refusal, is our own design (`cdr::onward`, `facade::status::onward`).
    Under an onward token a CONTRIBUTION states the placeholder the CDR
    discards (a `PARTY_IDENTIFIED` with one `DV_IDENTIFIER` of the token's
    `iss` and `sub`), since the CDR derives the committer from the token, as
    every header commit leaves it out; the facade sends no attestation. A machine keeps the bridge's own token, which the
    onward lane requires to be asked for the CDR alone (`resource`, RFC 8707
    §2, or `scope`); its composition names its client as the originating
    system (`FEEDER_AUDIT.originating_system_audit.system_id`) and the bridge
    as the feeder, and the access record names the client. The `federation`
    lane beside the SMART one (#1636) and the HL7 v2 face's
    TLS and commit rules (#1638, #1639) follow on their own issues.
- **Tenancy.** The reference CDR scopes its mapping rows per tenant with
  row-level security and keeps its outbound watermark deliberately unscoped
  (one integer, no tenant data). FerroBRIDGE's mapping set is a file tree per
  deployment and its identity map is one store per configured CDR; a
  multi-tenant deployment runs one bridge per tenant. Recorded as a decision
  so the single-store shape is never mistaken for an oversight.

## 10. The generated layer and the vendored inputs

Code is generated where a machine-readable source exists, hand-written
everywhere else, under `.claude/rules/codegen.md`.

**Generated by FerroBRIDGE, the FHIR model:** `fhir-types`, by `tools/fhir-codegen`
from the vendored `hl7.fhir.r3.core` 3.0.2, `hl7.fhir.r4.core` 4.0.1,
`hl7.fhir.r4b.core` 4.3.0, `hl7.fhir.r5.core` 5.0.0, `hl7.fhir.r6.core`
6.0.0-snapshot1 and `hl7.terminology` 7.5.0 packages (CC0), fetched from the FHIR package registry with checksum
verification. Root set per version: every `kind: resource` StructureDefinition
behind the `resources` feature, the terminology root set otherwise, each with
the complete closure of the datatypes and primitives it references, plus the
terminology `OperationDefinition`s. Output: the typed structs, the strict codecs
over the crate's lexical `Value` (<https://hl7.org/fhir/R4/json.html>), the
element table with `min`, `max`, choice alternatives and `contentReference`,
the operation contracts; byte-deterministic; `emit --check` in CI. The move
lands the generator as it is in the sibling first, then widens it; the drift
gate runs from the first commit.

**Generated by FerroBRIDGE, the HL7 v2 tables:** `hl7v2-types`, by the `v2`
root set of `tools/fhir-codegen` (#253), from the `HL7/v2ig`
`input/sourceOfTruth` definitions fetched at build time (section 2). The
definitions are FHIR logical `StructureDefinition`s with no `package.json` and
no snapshot, each a differential over an element-less base, so the generator
reads the differential as the snapshot and refuses a snapshot or a base with
elements. Root set: every message structure (305) and every segment definition
(190, with 2912 fields; the batch envelopes BHS, BTS, FHS and FTS and five more
segments are referenced by no structure and are emitted as roots of their own,
because MLLP delivers batches). Per structure the segment-group tree
with each node's position, cardinality and segment status; per segment the
field table with position, name, data type code, cardinality, the
`optionality`, `length` and `conformance-length` extensions, the
`structuredefinition-standards-status` code and the table binding by number
and value set URL. The root set also holds every primitive (12) and complex
(71, with 448 components) data type, so a field points at its data type's
static and a component carries its position, name, data type, cardinality,
optionality, lengths and table; `Varies` has no definition in the two data
type directories and stays a code. It holds every message definition (696)
too, indexed by message code and trigger event, each pointing at the
structure variant it names (`ADT^A04` names `ADT_A01-B`). The
`Message.structure` profile URLs match no structure URL, so the generator
links by name: the one structure whose id, with `_` written `-`, is the last
step of the profile; a definition that states no trigger event takes it from
its id (`ACK-A01`). Table contents are not emitted: `hl7.terminology`
carries them. Each defect the definitions carry is
tolerated only in the files where it was found, and the same defect elsewhere
fails the emit. Byte-deterministic; the same `emit --check` covers it.

The v2.9.1 definitions drop every structure HL7 withdrew, `ORM_O01` among
them, and strip the data type of each withdrawn field (#303). A second input
carries them: the NIST IGAMT export of HL7's v2 database,
`usnistgov/igamt-hl7Tools-service` `src/main/resources/hl7db` at
`83322dffdac18cb129a1bd80149f5439cf5686fd` (169 JSON tables over versions 2.1
to 2.8.2), fetched at build time by `scripts/vendor/v2-legacy.sh` into the
ignored `tools/fhir-codegen/vendor/hl7-v2-legacy/`, because the tables are
HL7's content under the same terms as the definitions. Root set: every
structure a version's `messages.json` lists and `groups.json` gives a root,
at every version of the export (#333): 1713 structures of 254 codes over 11
versions (2.3 to 2.8.2), under `hl7v2_types::legacy::v2_5_1::structure` and
its siblings. The 218 of them whose code no v2.9.1 structure carries
(variants aside, 57 codes) carry `withdrawn_as_of`, the first version the
export (then v2.9.1) lists them no more (`ORM_O01`: 2.7), and table 0354 of
the vendored `hl7.terminology` must mark each such code `deprecated`.
Siblings are ordered by row id: from 2.5 on the export writes most positions
as 1 for a segment and 2 for a group, and the row ids follow the positions
wherever those are distinct. The segments a tree names come from the same
version's tables, fields keeping their version's data type code as a
`DataTypeRef::Legacy` (the export has no component tables). Nothing is
emitted twice: a segment whose field table agrees with the v2.9.1 one in
count, data type, cardinality, optionality and table links to the v2.9.1
static (446 references); one identical to an earlier version's, with every
data type it names agreeing there, links to that version's (327); the other
720 are emitted under the version's `segment` module. A tree identical to an
earlier version's, with every segment placed through the same static, links
its nodes to that tree (`<NAME>_NODES`), leaving 1532 trees emitted.
`message::LEGACY` indexes the trees by code, event and version beside the
v2.9.1 `MESSAGES`. `parse::structure::structure_for` then selects by MSH-12 for every
message: a structure the definitions carry is taken from its own version's
tables where the export carries it there, and from v2.9.1 for 2.9.1, 2.9, a
later or absent MSH-12, or a version without that tree, counted as
`version-selected`; a withdrawn structure takes the nearest earlier version
the export carries. An empty field the selected tables mark required is
counted as `missing-required-field` and the message maps; only MSH-9,
MSH-10 and MSH-12 refuse, since the answer needs them. HL7 table 0516 lets
a receiver answer with the warning severity `W` ("transaction successful,
but there may be issues"), and the choice to map every other such message
is FerroBRIDGE's own: the bridge exists for the senders that leave these
fields empty. The export's own defects (repeated positions,
structures with no tree at 2.1 to 2.4, unreached group rows, a second
unlisted root, the donation structures of 2.8.1 and 2.8.2 hung under other
roots, a `.` maximum length, a skipped field position, the OBX-4 `R` that
only 2.7.1 and 2.8 write, the `Zxx` slot, segments with no field rows,
optional choice members, and seven codes table 0354 does not mark
deprecated) are each tolerated only where they were found.

**Generated by FerroBRIDGE, the CDM:** the `omop-cdm` row types and column metadata,
from `OMOP_CDMv5.4_Field_Level.csv` and `OMOP_CDMv5.4_Table_Level.csv` at tag
`v5.5.0`. Root set: every table in the definitions, all 39 across the `CDM`,
`VOCAB` and `RESULTS` schemas, emitted complete; a bridge writes a dozen of
them and reads ten, and the closure is emitted anyway, because a partial table
set is the kind of omission the rule forbids. Per field: name, CDM datatype
mapped to a Rust type (`integer` to `i32`, `float` to `f64`, `varchar(n)` to
a bounded string newtype, `date` and `datetime` to lexical newtypes), required,
primary key, foreign key. The one `Integer` (capital I) in the definitions is
normalised by the emitter with a `NOTE` and reported upstream. The emitter
iterates ordered structures and the output is byte-deterministic; `emit
--check` in CI fails on any diff. The DDL is not generated: OHDSI renders it
from the same CSVs through a dialect layer that sits outside them (SqlRender,
a hand-written index script), so the rendered PostgreSQL files
(`OMOPCDM_postgresql_5.4_ddl.sql`, `_primary_keys.sql`, `_indices.sql`,
`_constraints.sql`) are vendored verbatim and embedded, and a test asserts the
generated column set equals the DDL's.

**Generated elsewhere and consumed:** the openEHR RM, the ITS-REST types, the
OPT and Web Template codecs (`openehr-*`, from the BMM and the OpenAPI).

**Deliberately hand-written, because it is the product:** both mapping ASTs
(the published FHIRconnect schema is too defective to derive from, and OMOCL
has none), FerroBRIDGE's strict schemas for both languages, the compilers, the
interpreters, the data-type lens matrix, the path models, the clients, the
facade, the operations and the ETL runner.

**Vendored verbatim with provenance**, each by a committed
`scripts/vendor/*.sh` and each read by a test or a generator: the two
FHIRconnect schemas; the REST API chapter and its FSH operation definitions
at the same specification commit; the FHIRconnect mapping
library; the OMOCL corpus; the CDM CSV definitions and PostgreSQL DDL; the
five `STABLE` ITS-REST OpenAPI documents (Overview, System, EHR, Query
and Definition, each checked `STABLE` by the corpus test); the seven HL7
packages the FHIR generator reads; and, when a context
targeting it is authored, the HL7 Europe and MII profile packages of section
4.8, each pinned by version in `docs/VERSIONS.md`.

**Corrected by a patch, never by an edit.** A vendored text keeps its
upstream bytes. Where it is wrong in a way the bridge has to read past, the
correction is a zero-context patch,
`docs/specs/<corpus>/patches/<issue>-<slug>.patch`, named by the
`upstream-report` issue that records the defect and carrying an `Issue:`
line and an `Attribution:` line in its header.
`scripts/vendor/apply-patches.sh` copies the corpus without its
`PROVENANCE.md` and `patches/` into the ignored `target/specs-patched/`, or
a directory its caller names, and applies the patches in issue order. A
patch that is already present, no longer applies or would apply only at an
offset stops the run with "drop or rebase this patch", so an upstream fix or
a moved pin is noticed. A re-vendor keeps `patches/`, and the tree digest
and file count leave it out. `scripts/checks/spec-patches.sh` holds every
patch to its name, its issue and its zero-context hunks in CI. No
specification governs this: our own design, the mechanism FerroTASK runs.

## 11. Verification

- **The lens laws are the round-trip oracle.** GetPut over a golden corpus of
  compositions: openEHR to FHIR to openEHR reproduces the input modulo the set
  of fields the program declares unmapped or defaulted, and that set is asserted
  exactly, so the property is an equality. PutGet over a golden corpus of FHIR
  resources the same way. Both as `proptest` properties over generated
  instances of each data type, and as `insta` snapshots over the corpus.
- **Both mapping libraries are vendored and exercised in full.** Every file
  validates against the published schemas or is in the pinned rejection set;
  every file validates against FerroBRIDGE's schemas or carries an adjudicated
  skip; every context compiles or its failure is a recorded library defect.
  Coverage ratchets: cases are added, never removed.
- **The first FHIR round trip (v0.0.3):** the published
  `EVALUATION.problem_diagnosis.v1` model mapping verbatim, the published
  `KDS_problem_diagnose`, `KDS_problem_qualifier`, `KDS_lebensphase` and
  `KDS_anatomical_location` extensions verbatim, and a FerroBRIDGE-authored
  context and composition extension under the project's own directory, because
  the published `KDS_diagnose.context` cannot load strictly: its
  `KDS_composition.Condition` extension extends a name that does not exist and
  the `CLUSTER.lebensphase.v0` model file has a null `mappings`. Writing a
  project context is the specification's own customisation mechanism. The
  round trip runs first through `$tofhir` and `$toopenehr` with no CDR, then
  an R4 `Condition` is committed to a CDR over ITS-REST as canonical JSON,
  read back, mapped to FHIR again, and equal modulo the declared set; the
  library defects are reported upstream.
- **The first OMOP round trip (v0.0.4):** the published
  `Laboratory_test_analyte_v1` and `Laboratory_test_result_v1` files verbatim,
  emitting `MEASUREMENT` rows and the `FACT_RELATIONSHIP` rows of the one
  `CustomMapping` into a CDM v5.4 PostgreSQL database built from the vendored
  DDL, with a real Athena vocabulary loaded outside CI and the synthetic
  vocabulary fixture inside it, resolved `concept_id`s asserted, unmapped codes
  landing as `0` and counted, and a second run producing an identical database.
- **The carry-over conformance cases** of section 12 are wire tests from the
  release that touches each surface: one entry per composition, the fail-closed
  translate pair, the dry run proved by row count, the media types, the
  conformance statement, an OBSERVATION template with events round-tripping
  (the shape the retired connector never proved), and the per-category
  round trips asserting profile elements.
- **The OMOP acceptance gate** is the OHDSI Data Quality Dashboard's check set at
  v2.9.0 (Blacketer et al., JAMIA 2021, doi:10.1093/jamia/ocab132), run against the
  populated database outside CI, and a Rust port of its conformance and
  completeness checks that the bridge can run itself inside CI.
- **There is no external conformance suite for either language** and no second
  implementation of OMOCL, so FerroBRIDGE's corpus tests are the conformance
  instrument (issue #24) and a candidate outbound contribution. The REST API
  chapter's FSH operation definitions are the first upstream-authored conformance
  artefact for FHIRconnect, and the bridge's wire tests read them.
- The composed test stack runs an openEHR CDR, reached over ITS-REST only, a
  FHIR terminology server and a PostgreSQL CDM; all three are configured
  deployments, never compile-time dependencies. The unit and integration
  layers stub the two servers with `wiremock`; only the end-to-end layer runs
  real ones.

## 12. The retired connector: what carries over

The reference CDR shipped a FHIR connector of its own before FHIRconnect
existed: mapping rows in a database table with a FHIRPath-lite source dialect
and FLAT targets, an R4 surface at `/fhir/r4` for four starter types, an
outbox-driven AMQP stream of reverse-mapped resources, and an operator screen.
Its tracker retires it in favour of FerroBRIDGE once the first round trip
ships (its issue #3080), and keeps only what serves openEHR conformance and
IHE audit (the terminology client behind the openEHR service model's
terminology interface, the ATNA and BALP `AuditEvent` rendering with its
ITI-81 query, and the subject-proxy frame executor). Nothing is ported: the
mapping dialect leaves with the connector, and this project's rule is that
sibling code is prior art, never a source. What carries over is the record of
what it decided, so a behaviour found the hard way there is a test here, and a
defect there is not repeated. The full register is on issue #1; the dispositions
that shape the design:

**Reproduced as conformance cases** (section 11):

- One Bundle entry per composition per type with unique `fullUrl`s and
  `total` counting resources, the regression its issue #2579 pinned.
- `translate` fails closed with no provider, calls `$translate` before the
  composition build with the resource's own system and code, and an
  untranslatable optional code writes nothing (its issue #2458). Built: the
  server's `Translator` resolves every code before the run that builds the
  composition, a missing `[terminology]` refuses, and the operations-lane
  tests pin both directions against a `wiremock` terminology server (section
  6).
- `$validate` answers `200` with `information` or the validator's rejection
  verbatim, mirrors the create path's operation-level statuses, and is proved
  to commit nothing by counting versions (its issue #342).
- Invalid mapped content is `422` carrying the CDR validator's message
  verbatim and nothing stored.
- A disabled surface is `404`, a type outside the loaded programs is
  `not-supported`, a type inside them with no program is `not-found`; the
  three are distinct on the wire.
- An unknown patient is an empty `searchset`, never a `404`; a missing
  mandatory scope is `400`; an empty store answers `200` with the FHIR media
  type.
- `FEEDER_AUDIT` carries the source resource id and type, the source version
  id and the bridge's system id; an absent id is recorded as unknown, never
  invented.
- Each EHDS category's committed template builds a Web Template, its example
  composition flattens above a recorded floor, and a leaf derived from the
  corpus (never hand-picked, so a corpus refresh cannot silently pass) round
  trips; the target is the profile's own element (section 4.8).
- Both PHI-carrying lanes default off, use a distinct exchange or endpoint
  from any non-clinical event stream, redact credentials in every rendering,
  and warn at install time.
- A probe suite that distinguishes off (`404`), on (`200`), and a `5xx` as a
  different defect, and reports uncovered rather than passing when the
  observed condition never arises.

**Reproduced as design rules** (sections 4.6, 4.7, 7, 9): the conformance
statement; conditional create; well-formed Bundles with paging and
deterministic order; FHIR media types accepted; `application/openehr+json` at
the engine edge; the operator surface never commits clinical data and edits a
mapping as the verbatim file, never through a second model; only a `404`
means "not mounted"; one diagnostic reader for both error vocabularies; a
mapping cannot name a template the CDR has not loaded; every credential has a
file route; each consumer owns its own watermark; the outbound lane is an
adapter over a change feed with a durable dead-letter store, a retraction
message for a deleted composition, and delivery at least once with the
watermark advanced only after publish. From the mapping and ingest paths: a
`$translate` answer counts only when its equivalence is `equivalent` or
`equal`, and the translated concept's own display wins over the source text;
every terminology call is made and ordered deterministically before any
composition is built, so a terminology fault never leaves a half-built
document (built in `fhirconnect::engine::terminology` and the server's
`Translator`, section 6); one instant per ingest serves every defaulted time; the built
composition is re-read through the strict RM reader before it is sent, so a
bad document never reaches the CDR; an EHR is resolved by subject id and
namespace and created on first sight only under a configured policy, with the
`EHR_STATUS.subject` shape (`PARTY_SELF` over a `PARTY_REF` whose `GENERIC_ID`
scheme is the namespace) pinned by test, its subject always the ITI-83
pseudonym the identity source holds (section 9, #2102); every declared `meta.profile` is
considered, never only the first; `Prefer` is honoured and `Location` names
the FHIR resource, with the openEHR version uid carried in `meta.source`; and
a clinical resource is never emitted without a subject.

**Consciously not copied**, each a recorded defect or limitation there:
`Content-Type: application/fhir+json` refused with `415`; reverse-mapped
resources missing `status`, `code` and `meta.profile`; a new composition on
every `POST` with no update or delete path; `Bundle.total` equal to the page
size; no `link`, `search.mode`, `Bundle.id` or `meta`; an unparseable `_count`
ignored; a date transform that validates nothing; an unknown code system
silently written as `terminology_id = "local"`; a reverse path parser that is
not the inverse of the forward one; silent skips on malformed segments and
non-parsing rows; poison messages dropped to the log with an in-memory
budget; no delete notification; a read facade that ignores the requested
profile; AQL without `ORDER BY`; a `patient` parameter that means an EHR id
when it looks like a UUID and echoes an unverified subject otherwise; a
mapping format with no version field; and the OBSERVATION-with-events shape
never proven to round-trip.

**Inherited obligations:** the readiness matrix per priority category and the
profile-mapping decision of section 4.8 (its issues #3171 and #3206); the
OMOP target of its secondary-use read model (its issue #3160) as the reference
consumer of the change-feed adapter of section 5.1; and the typed-versus-untyped
FHIR adjudication it recorded (its issues #1828 and #1885: version pinning,
silent drop of unknown members, compile cost), which section 4.1 answers with
a generated, strict, per-version model whose codec refuses unknown members
rather than dropping them.

## 13. Supply chain and release

No specification governs this: our own design, on the SLSA v1.2 build levels
(<https://slsa.dev/spec/v1.2/levels>) and GitHub's artifact-attestation guidance
(<https://docs.github.com/en/actions/security-for-github-actions/using-artifact-attestations/using-artifact-attestations-and-reusable-workflows-to-achieve-slsa-v1-build-level-3>).
Issues #22 and #23 carry the contracts; the decisions that shape them:

- **Build Level 3 through reusable workflows.** The binary build and the image
  build are `uses:` calls to reusable workflows and nothing else, so no
  caller-defined step can reach the signing identity. Provenance and SBOM
  attestations are verified with `gh attestation verify --signer-workflow`.
- **One binary, one asset family per target:** the tarball, its checksum, its
  provenance and SBOM attestations, its `.intoto.jsonl`, its CycloneDX SBOM;
  four native targets; `compose.yaml` beside them. The finalize step refuses to
  publish an incomplete set, and immutable releases means there is no repair
  after publish.
- **The operator console is a third reusable lane** (#603):
  `release-console.yml` builds the console's two musl binaries and its site
  bundle, attaches each with its checksum and provenance (and the binaries
  with their SBOMs) to the draft, and builds
  `ghcr.io/ferrohealth/ferrobridge-console` from them on the bridge image's
  base with the same attestations and self-verification. The finalize step
  checks the console's assets with the bridge's.
- **The binary carries its own dependency list** (`cargo-auditable`), so
  `syft` can build the image SBOM from a distroless filesystem that holds one
  file; the image is built from the already-attested tarballs after verifying
  each.
- **The crates.io lane** publishes the seven library crates in dependency
  order through Trusted Publishing, with a dry run on every pull request, a
  crate-version guard, and both drift gates (`fhir-codegen`, `omop-cdm-codegen`) ahead of the
  publish dry run so a published generated crate never disagrees with its
  generator. The `fhir-types` Trusted Publisher moves from the sibling's
  repository to this one in the same change that publishes the first release
  from here.
- **The Athena vocabulary and every licence-gated input stay out** of the
  image, the release assets, the build context and CI (section 5.3).
- **The quickstart `compose.yaml`** adds a PostgreSQL CDM with a required
  password variable and a health-gated start, a `cdm-init` one-shot, a
  `vocab-load` profile over a read-only bind mount, and optional CDR and
  terminology server profiles pinned by digest.
- **The Caddy overlay** (`compose.caddy.yaml` with its `Caddyfile`) serves the
  bridge and its console over HTTPS on one host name. The console has no TLS
  listener of its own: a proxy in front of it ends TLS (owner decision
  2026-12-23), and it believes `X-Forwarded-For` and
  `X-Forwarded-Proto` from the proxies `[server] trusted_proxies` names alone,
  and no other forwarded header.

## 14. Build order

Milestones are releases on the 0.0.x line. Each increment compiles, is tested,
and is green before the next starts. The tracker carries the issues; this is
the order and the reason for it.

```mermaid
flowchart LR
    A["v0.0.2<br/>foundation:<br/>fhir-types move, core,<br/>clients, testkit, server shape,<br/>container, release lane"] --> B["v0.0.3<br/>FHIR round trip:<br/>fhirconnect, $tofhir and $toopenehr,<br/>facade, identity store"]
    A --> C["v0.0.4<br/>OMOP round trip:<br/>omocl, vocabulary, COPY writer,<br/>etl and cdm init, conformance gate"]
    B --> D["v0.0.5<br/>the move to the<br/>FerroHEALTH organization"]
    C --> E["v0.0.6<br/>STU3, FHIRPath,<br/>validator foundation,<br/>search, SMART"]
    D --> E
    E --> F["v0.0.7<br/>facade hardening"]
    F --> N["v0.0.8<br/>operator console"]
    E --> G["v0.0.9<br/>profile validator<br/>finished"]
    F --> H["v0.0.10<br/>openEHR demographics"]
    E --> I["v0.0.11<br/>FHIRconnect breadth,<br/>HL7 v2 outcomes"]
    C --> J["v0.0.12<br/>OMOP breadth,<br/>data quality"]
    F --> K["v0.0.13<br/>security"]
    G --> L["v0.0.14<br/>EU profile targets"]
    J --> M["v0.0.15<br/>change-feed adapter"]
    N --> O["v0.0.16<br/>console breadth"]
```

**v0.0.2, the foundation.** The workspace with every lint (#20); the vendor
scripts and provenance for the corpora and the HL7 packages; `fhir-types` and
`fhir-codegen` moved in from the sibling as the first unit, published from
here at the next patch above the sibling's last release, and the sibling's
freeze confirmed on its tracker; then the features, the element table and the
`Value` adapter of section 4.1; `openehr-mapping-core`; `omop-cdm` with its
generator and drift gate (the generated layer lands with the workspace);
`ferrobridge-openehr`; `ferrobridge-term`; the testkit; the server shape
(#21); the container (#22); the release lane with the crates leg (#23).
Nothing maps yet; everything the mapping needs exists and is published.

**v0.0.3, the FHIR round trip.** The `fhirconnect` crate: its `tree`, `model`,
`resolve` and `engine` modules, with the data-type lens matrix for the types
the round trip touches; the `operations` module and the `$tofhir` and
`$toopenehr` endpoints of section 4.7 first, proving the round trip with no
CDR; then the facade's conformance statement, create, read, update,
`$validate` and transaction; the identity store; the round trip of section
11 against a CDR; the carry-over cases that touch these surfaces. Depends on
the `resources` feature of `fhir-types` (v0.0.2). This release is the trigger
the reference CDR's tracker waits for (its issues #3080 and #3206).

**v0.0.4, the OMOP round trip.** The `omocl` crate: its `model` module with
the authored schema and its `engine` module; the vocabulary loader after the Athena format is pinned; the
concept resolver; the `COPY` writer and the record-graph commit; the identity
side table; `FactRelationshipCustomConverter`; `OBSERVATION_PERIOD`, the era
SQL and AQL visits; the `etl` and `cdm init` subcommands; the conformance gate
over both corpora (#24); the round trip of section 11.

**v0.0.5, the organization move.** The repository moved to the FerroHEALTH
organization and the image to `ghcr.io/ferrohealth/ferrobridge`; that move is
the whole release. The FHIR breadth this milestone was first planned for is
the theme of v0.0.11.

**Small releases from v0.0.6 on.** A milestone holds one theme of 5 to 25
issues and is cut when its theme is done, so a release never waits on an
unrelated theme. An issue found while working a milestone joins that
milestone.

**v0.0.6.** FHIR STU3 beside R4 to R6; the FHIRPath evaluator with UCUM; the
profile validator's foundation, slicing, bindings, bundles and invariants;
FHIR search over AQL projections declared beside the context mapping,
labelled as FerroBRIDGE's extension; SMART App Launch on the facade and OAuth
toward the CDR; the OMOP PERSON rows and the deletion check.

**v0.0.7, facade hardening.** Search answers the entry that matched; every
error, the body ceiling and the timeout included, answers an
`OperationOutcome`; the identity store's repair paths; references the request
does not carry and resources the engine creates; the operator documentation.

**v0.0.8, the operator console.** The decisions of section 4.10 (#594); the
operator API behind `[operator]` and the operator scope, with mapping files
listed, read, checked, saved and reloaded; `$validate`, `$tofhir` and
`$toopenehr` admitting the operator scope; `ferrobridge mapping check`
checking a tree; and `app/ferrobridge-console` with OIDC sign-in, the shell
and theme, engine state, the transform playground, the validation dry run,
the mapping editor, browser journeys, its image, its release lane and a
`console` profile in `compose.yaml`. The release also carried most of the
profile validator work planned for v0.0.9: the agreement corpus with the HL7
FHIR Validator (#442), the extension context (#481) and reference versioning
(#514) checks, and the gaps in `fhir-types` the validator found.

**v0.0.9, the profile validator finished.** STU3 profiles validating STU3
resources (#456): the release-neutral definition read the generator emits
(#836, #859), the FHIRPath STU3 type model (#837), and the validator walk over
them (#838).

**v0.0.10, openEHR demographics.** The patient-to-EHR link, demographic AQL as
Cadasto's experimental extension documents it, the FHIRconnect demographics
endpoint, and Patient, Practitioner and Organization over the Demographic API.

**v0.0.11, FHIRconnect breadth.** The full data-type matrix, the remaining
concept types and `mappingCode` functions, the published contexts compiling
in-tree, and the open outcomes of the HL7 v2 face.

**v0.0.12, OMOP breadth.** The remaining eight OMOCL targets and the full
key-to-column projection; the Athena vocabulary loader; domain validation, the
run report and the Rust port of the Data Quality Dashboard checks; FHIR to OMOP
with no CDR.

**v0.0.13, security.** The caller's identity reaching the CDR, token
introspection, and `private_key_jwt` client authentication.

**v0.0.14, the EU profile targets.** HL7 Europe Base and Core, then the
Laboratory Report (upgrading the library's EEHRxF context from 0.1.1 to
2.0.0), then Medication Prescription and Dispense, each a context with
extensions and a round trip asserting profile elements; the readiness matrix
per priority category published from generated metadata; the profile
packages pinned in `docs/VERSIONS.md`. Patient Summary follows when its guide
leaves ballot.

**v0.0.15, the change feed.** The change-feed adapter of section 5.1 with the
reference CDR's outbox stream as its first source, driving the incremental
OMOP load and the outbound FHIR lane, with a durable dead-letter store, a
retraction message, and delivery at least once. Labelled as FerroBRIDGE's
extension.

**v0.0.16, console breadth.** Mapping-set revisions shared across replicas,
with history and rollback, export and import, example compositions for the
playground, persisted ETL run reports, and the HL7 v2 ConceptMaps read-only.

## 15. Decision register

| Decision | Choice | Ground | Rejected |
|---|---|---|---|
| Engine shape | one foundation, two interpreters, two sinks | the two grammars share a header and nothing structural (section 1) | one intermediate representation over both |
| FHIR model | `fhir-types` and `fhir-codegen` move into this repository; the bridge generates the shared FHIR model; features, element table and `Value` adapter are new work; the floor follows the sibling's latest release | the bridge is the widest consumer and drives the crate's evolution; three servers consume one model; no crate flows the other way (section 4.1) | widening in place in the sibling, a separate repository, `fhir` 4.2.2, `fhir-model`, `helios-fhir` |
| JSON value type | the crate's lexical-precision `Value`; `serde_json::Value` only as a fallible edge conversion | a decimal must round-trip byte-identically (the sibling's #483) | `serde_json::Value` with `arbitrary_precision` forced on every dependent |
| Mapping AST | hand-written types; published schema exercised; own strict schema; semantic validation | the published schema rejects 3 of 8 mapping types and 27 of 129 files (section 4.2) | schema-derived AST; published schema as the validator |
| Keyword casing | keys exact; keyword values case-insensitive within the documented set | the specification's own text is case-inconsistent; recorded and reported | refuse (breaks the first-milestone file); accept anything |
| Condition keys | plural keys with OR semantics; singular spellings accepted as aliases | the schema documents plural arrays; the reference engine converged on it in 3.0.0 | first-attribute-only evaluation |
| Document-root `unidirectional` | refused; `spec.unidirectional` accepted | the published schema defines the key under `spec`, not at the root; a closed root rejects it | the reference engine's extension |
| Mapping execution | compile once into an immutable program, interpret per record | Kersten et al. 2018; the reference engine's per-request rebuild and unordered extensions | interpret the YAML tree per request; code generation per mapping |
| Extension order | declaration order, collisions are load errors | specification silent; reference engine nondeterministic (section 4.3) | last-writer-wins |
| Direction | one engine, lens converters, direction enters at conditions, `unidirectional`, defaults | Weber and Ho 2020; the specification's input-side rule | two engines; two converter sets |
| Date and time | lexical form and offset preserved both ways | the RM and FHIR both define lexical primitives; the reference engine's zone re-rendering was a defect | normalising to UTC |
| Non-percent `DV_PROPORTION` | refusal unless a mapping names a carrier | no specification defines the reference engine's extension URLs | invented extension URLs |
| Partial results | refusal by default; the declared set as `information` and `warning` issues | the strictness chapter; a partial composition indistinguishable from a complete one is the failure class this project exists to prevent | the reference engine's warn-and-continue |
| FHIR path handling | own bidirectional path model over the `Value` tree with the element table; every expression classified writable or read-only at load | `with.fhir` is written; `^` is not FHIRPath; no crate writes; the retired connector's reverse path silently wrote nothing | a FHIRPath evaluator (all read-only, heavy) |
| Engine surface | `$tofhir` and `$toopenehr` per the REST API chapter, at the pinned specification commit, ahead of the facade | the specification's own conformance surface; no CDR needed; an external facade can call it | facade only |
| openEHR wire | canonical JSON; Web Template built locally from the OPT; FLAT only at the operations edge | canonical is mandatory in ITS-REST; `WebTemplate` does not deserialise; node ids are server-specific; the REST API requires both serialisations | FLAT on the CDR wire; fetching `wt+json` |
| Recursive slots | a `slotArchetype` may name a model on its chain; compiled along the template, ended where the template stops nesting the chain's archetype, refused past `SLOT_DEPTH_LIMIT` (8) or when the re-entry does not descend (section 4.3, #1551) | the CKM medication cluster nests itself; the template bounds what a composition can hold; FHIRconnect v1.0.0 is silent: our own design | refusing every slot that names a model on the chain; recursing at run time over paths the program never resolved |
| Unfilled slots | a model mapping into an open `ARCHETYPE_SLOT` the template fills with no archetype of that id is ignored with `fc-excluded-template-node`; an archetype no open slot there admits stays refused | `model-mappings.adoc` §Mapping 0..0 fields ignores mappings not part of the template; AOM 1.4 `ARCHETYPE_SLOT` admits by class and pattern (coordinator ruling on #1546, 2026-11-11) | refusing every unfilled slot as an unknown node |
| Composition start on an OPT2 | the template root carries the archetypes its lineage names, kept on the index from the OPT2's `parent_archetype_id` or passed by a caller holding the template source; ids are never rewritten (section 4.3, #1550) | a template and its OPT are specialised (AM Release-2.3.0 AOM2 §3.6.4, §3.6.6); FHIRconnect v1.0.0 is silent: our own design | rewriting the root node id to the parent archetype; refusing composition models against every OPT2 |
| Template generations | both ADL 1.4 and ADL 2, resolved `adl1.4` then `adl2` on one id, decoded into two OPT types, built into one `WebTemplate` (section 3) | owner requirement 2026-09-12; the Simplified Formats seam is generation-neutral; ITS-REST 1.1.0 serves both | ADL 1.4 only; a second pipeline per generation |
| ADL 2 fetch form | `Accept: application/json`, AOM2 canonical JSON into `openehr-am`'s `OperationalTemplate` | the server already compiled the OPT2; ADL 2 source would cost the parser, the flattener and a repository | `text/plain` source through `openehr-adl` |
| Node-id code space | a path names the codes its template carries, at-codes or id-codes, with no translation between them (#1951) | ADL 2.4 §4.2.5 admits both systems; a path predicate is the node's `archetype_node_id` (BASE 1.2.0 Architecture Overview, Paths and Locators); the reference CDR serves id-coded definitions | refusing id-coded templates, which left a CDR's own professional `PERSON` unmappable; a speculative at-to-id translation |
| FHIR identity | the entry `uid` when present, else SHA-256 over (`versioned_object_uid`, path, split occurrence), base32, plus a recorded map that wins once written | FHIR id grammar and immutability; the version id changes per update; the upstream revision (PR #94) names `LOCATABLE.uid`, which is optional in the RM | hash of the full version id; random ids; `uid` only |
| Create semantics | a new composition per `POST`, the body `id` and `meta.versionId` ignored; idempotent only through `If-None-Exist` | R4 http.html §3.1.0.8 "If an id is provided, the server SHALL ignore it", §3.1.0.8.1 conditional create | keying a create on the body `id` and `meta.versionId` |
| OMOP identity | sequences plus a bridge-owned natural-key side table | every CDM 5.4 key is a 32-bit integer | content-hash surrogate keys (collide near 65k rows) |
| OMOP commit unit | one composition's record graph, all-or-nothing, with a watermark | more than twenty linked records per diagnosis (arXiv:2607.27208) | row batches |
| OMOP `PERSON` source | a `PERSON` row a loaded OMOCL mapping writes; otherwise a refusal under `existing`, the default, or a placeholder row (concepts 0, `year_of_birth` 0) under the opt-in `create_on_first_sight` (section 5.5) | `person_id` is a required foreign key to `PERSON`; the CDM `person.year_of_birth` convention drops a person with no year of birth, and a placeholder 0 is flagged by the Data Quality Dashboard where an invented year would not be | clinical rows naming no `PERSON` row; a birth year taken from the first event |
| OMOP table routing | `type` is the declaration, the concept's domain is validated against it | the CDM's domain rule; the reference engine ignores it | route by domain; trust `type` blind |
| `alternatives` | ordered first-match | the only reading the library is consistent with | all-match; merge |
| Incremental mode | a change-feed adapter over a configured stream, after the batch round trip, running the same per-composition commit | ITS-REST defines no feed; the reference CDR's outbox is the reference source | polling AQL by time; a bespoke feed |
| Local codes | rubrics and bindings from the Web Template and OPT; only external systems go to the terminology server | the bridge holds the OPT; no specification defines a canonical for archetype-local terminology | `$lookup` for every code |
| MPD template | FerroBRIDGE's ADL 2 template over seven published CKM archetypes, at-coded, its overlays filling the nested slots, built into an OPT2 at test time; the dispense is `ACTION.medication.v1` at the careflow step "Prescription dispensed" in the same template | the CKM publishes no prescription or dispense template; an overlay is a template-local specialisation (ADL2 and AOM2 §Templates), so the data keeps the published archetype ids; no specification governs authoring a template for a profile target: our own design (owner ruling on #116) | a hand-authored archetype; the KDS medication templates, which target the German profiles |
| Imaging report template | FerroBRIDGE's ADL 2 template over two published CKM archetypes, `COMPOSITION.report-result.v1` holding `OBSERVATION.imaging_exam_result.v1`, at-coded, built into an OPT2 at test time; the observation maps to `DiagnosticReportEuImaging`, and the study it reports to the `ImagingStudyEuImaging` the report references | the CKM publishes no imaging report composition template, only observation-rooted templates; the MPD template exception extends to imaging and discharge (owner ruling on #116, 2026-11-06); published archetypes only, never a new archetype; no specification governs authoring a template for a profile target: our own design | a hand-authored archetype; the CKM `Imaging` template, which carries obstetric ultrasound clusters |
| Discharge report template | FerroBRIDGE's ADL 2 template over published CKM archetypes, built into an OPT2 at test time as the MPD template is: `COMPOSITION.transfer_summary.v1`, whose context is the hospital stay, with three `SECTION.adhoc.v1` overlays holding `EVALUATION.problem_diagnosis.v1`, `ACTION.procedure.v1` and `INSTRUCTION.medication_order.v3`, named for the HDR sections they feed | the CKM publishes no discharge or transfer-of-care template, and the transfer of care summary is the published composition for "management at discharge"; the exception of the MPD row extended to discharge and imaging (owner ruling on #116, 2026-11-06); no specification governs authoring a template for a profile target: our own design | a hand-authored archetype; leaving the category a corpus gap until the CKM publishes a template |
| Profile targets | HL7 Europe Base and Core, Laboratory, MPD in that order; EPS planned, imaging and discharge mapped over FerroBRIDGE's templates; authored here, never a conformance claim | R4 lines exist for every category; Laboratory has a published model map and an openEHR artefact; the legal pin does not exist (section 4.8) | waiting for the implementing act; pinning ballots |
| FHIRPath release | the evaluator is FHIRPath N1 2.0.0 by default, so a function only a later release defines is an undefined-function error; the 13 functions FHIRPath 3.0.0 adds as STU that HL7's R4 suite exercises (`lowBoundary`, `highBoundary`, `precision`, `sort`, `matchesFull`, `comparable`, `trim`, `split`, `join`, `encode`, `decode`, `escape`, `unescape`) sit behind the opt-in `Environment::with_fhirpath_stu3_functions`; the suite's tests that call one of them are the `fhirpath-r4-stu3` corpus, with its own pass list and badge, and every other test is the `fhirpath-r4` corpus (#633) | FHIR R4 fhirpath.html §2.9 cites "FHIRPath (release 2)", N1 (<http://hl7.org/fhirpath/N1/>); each of the 13 is a section FHIRPath 3.0.0 marks Standard for Trial Use (<http://hl7.org/fhirpath/STU3/>); the opt-in widens only its own path, so the default pin is unchanged | widening the default to 3.0.0; leaving the 104 tests failing as undefined; reporting them out of scope |
| Profile validation | `ferrobridge-validator` in this repository; profiles read at run time from FHIR packages into the generated R4 model; FHIRPath through `ferrobridge-fhirpath`; every unevaluated constraint named (section 4.9) | owner direction 2026-10-15; the model, element table, terminology client and FHIRPath evaluator live here; a profile set is per-deployment data | a validator per consumer; profiles generated into Rust; the HL7 FHIR Validator as a runtime dependency |
| Tenancy | one bridge per tenant; one mapping tree and one state store per configured CDR | a file tree has no row-level security; the retired connector's scoping was a database property | a tenant column in the state store |
| One binary or two | one binary with subcommands | PID 1 and `args:` in Kubernetes; half the attestation surface | a server and an ETL binary |
| Crates | published, lockstep line, Trusted Publishing | owner decision 2026-09-05 | unpublished |
| YAML parser | `serde-saphyr` 3.0.0 | anchors, aliases, merge keys, spans, maintained | `serde_yaml` (archived), `serde-yaml-ng`, `serde_yml` |
| Bulk load | binary `COPY` via `tokio-postgres`, `sqlx` for checked queries | throughput; the reference engine's per-row persist is its ceiling | ORM-style inserts |
| Demographics | in order: the patient-to-EHR link through `EHR_STATUS.subject.external_ref`; `Patient` from EHR-side person templates through FHIRconnect; the FHIRconnect demographics endpoint as our own port over the identity store; `PARTY` objects over the ITS-REST Demographic API behind a feature labelled DEVELOPMENT; party-rooted mappings as our own extension; demographic AQL as Cadasto's experimental extension documents it, behind a feature labelled with that extension, backing demographic FHIR search (#465, #480) | the link and EHR-side templates rest on STABLE texts (RM Common IM §4.2.1.1, ITS-REST EHR); the Demographic API is `x-status: DEVELOPMENT` at 1.1.0 and on master and has no search; FHIRconnect `engine/demographics.adoc` defines no endpoint interface; AQL 1.1.0 defines no demographic semantics (QUERY §3.13.2), and the owner expects Cadasto's extension to become that specification (owner direction 2026-10-15) | demographics left outside |
| Party context | a context whose OPT is rooted at a `PERSON`, `ORGANISATION` or `ROLE` archetype is a party context, recognised from the OPT root's RM type; `$composition`, the composition defaults, `ctx/`, `participationsFunction` onto `EVENT_CONTEXT`, `link` and a composition-slotting `slotContext` refused at load; read through `item_at_path`; the build through the `openehr-sdt` party build, with `ROLE.performer` passed whole under `|raw` (#906, #1000); the FHIR id the party's `versioned_object_uid`, with no identity-map entry (sections 4.11 and 9, #471) | FHIRconnect v1.0.0 admits an `openEHR-DEMOGRAPHIC-*` archetype id and defines no party root; Simplified Formats defines FLAT for compositions only; only the `object_id` of an `OBJECT_VERSION_ID` is stable across versions (RM Common §OBJECT_VERSION_ID); no specification governs this: our own design | a new context key; a per-resource Rust mapping; an identity-map entry per party; the full `OBJECT_VERSION_ID` as the FHIR id |
| Operator console shape | `app/ferrobridge-console`, a Laravel for Rust app whose Inertia pages are React components drawn with `@ferrohealth/ui` (#2815), a backend-for-frontend with its own binary and image; the operator's OIDC session on the console's server, which calls the bridge with the operator's token (section 4.10, #594) | the bridge authenticates every request by bearer token and holds no browser session (#400), so a console the bridge served would add a session and a static-asset surface; FerroFED's A55 is the family precedent; no specification governs the console: our own design | a client-side app served by the bridge; a console inside the server binary |
| Console crate boundary | the console links `openehr-mapping-core` and `ferrobridge-operator-api` (the serde types of the health and operator documents, #777) and no other workspace crate, enforced by a dependency-closure test | `codegen.md` forbids a consumer shadowing a model the workspace defines (`Diagnostic` and the bridge's own documents); one contract crate both sides compile against turns a renamed field into a build failure; excluding the engine crates keeps every check, transform and save on the bridge | no workspace crate (shadow types for the three); the console reading the bridge's documents by field name; the engine crates linked so the console compiles mappings itself |
| Operator API | `/operator` on the bridge's listener, off unless `[operator] enabled`, refused at load without `[auth]`, every route requiring the operator scope (`[auth] product_scope`); the log names actor and file, never content | SMART scopes cover FHIR resources only; the bridge has no admin listener and the writes touch mapping files, never clinical data; no specification governs it: our own design | a second admin listener; an unguarded API on a private network |
| Mapping ownership and saving | provisioned directories read-only; console saves recorded as revisions in the state store, one transaction that holds `mapping_running`; a save over a provisioned path is refused | one owner per file (FerroFED A88); the server runs with a read-only root file system; a transaction commits whole, so a replica reads the old revision or the new one | writing back into the provisioned tree; saving without a check |
| Mapping reload | the whole set compiled, any error keeps the running set; a clean set swapped in one pointer swap that each request reads at entry; every replica compiles the running revision on the notification of a save | requests in flight finish on the set they started with; a half-loaded set is never served | per-file hot reload; a file watcher |
| Scope of non-committing operations | `$validate`, `$tofhir` and `$toopenehr` admit the operator scope beside their SMART scopes (#598) | none of them writes to the CDR, so an operator testing a mapping needs no clinical write scope | a SMART write scope for the console's dry runs |
| CORS on the facade | `GET [base]/metadata` and the SMART discovery document answer any origin with `*`; the REST routes under `/fhir` answer the origins `[facade.cors] allowed_origins` lists, by name with `Vary: Origin`, never `*` and never `Access-Control-Allow-Credentials`; the layer runs outside the guard and answers an admitted preflight itself (#1950) | SMART App Launch 2.2.0, App Launch, Considerations for CORS support (any origin on the discovery endpoints, registered origins on the REST API); FHIR R4 Security §6.1.0.3; a resource server holds no client registry, so the list is configuration: our own design | a wildcard on the REST routes; CORS inside the guard, which would hide a `401` from the app |

## 16. What is deliberately outside, and what is recorded as an upstream report

Outside: FHIR Subscriptions (never mentioned), a materialised FHIR store, OMOP
CDM versions other than 5.4, OMOP to openEHR (OMOCL has no construct for it), and the IHE
audit and terminology-binding concerns that stay with the CDR (section 12).
Each is a tracker issue, not silence.

A UN/EDIFACT face for the Dutch healthcare messages of the 3i project
(`MEDLAB`, `MEDEUR`, `MEDREC`, `MEDSPE`, `MEDVRI`, `MEDVRY`) is not built
(#493). Nictiz publishes their definitions only as PDF documents with no
stated licence ("Specificatie berichten 3i-project, Edifact", version 3.BSN of
February 2014): prose and tables in the EDIFACT syntax with a data dictionary
of their own (its §1.5 "Niet volledig Edifact" and §2.3.1), no
machine-readable source to generate a model from, and no published mapping
to FHIR R4 or openEHR. A face would be a hand-transcribed model and a
hand-coded mapping per message, which section 10 and the mapping-language
premise refuse. A site that receives these messages converts them before
the bridge; the decision is reopened if a machine-readable, licensed
definition appears.

Recorded as `upstream-report` issues, each with the citation and the
resolution an upstream would need. The issues are the record and stay in this
tracker, outside any milestone; nothing is filed on the specifications' own
trackers (owner decision 2026-09-13). Each report was checked against the
specification's own open issues so that it names what is already tracked
there (the composition layer, the REST API, terminology, date and period
combinations, the LINK output, missing RM fields and the `DV_QUANTITY` unit).
The reports: the
FHIRconnect schema defects and the three schema-invalid mapping types; the
`meta.url` element that does not exist in R4, in both the bundles and the
context chapters; the plural profile list the prose describes against the
single profile the schema holds; the `FHIRConnect/v0.0.1` grammar string in
the v1.0.0 context example; the R5 the prose invites against the schema's
`["R4"]`; the `../` claim about openEHR; the `^` operator's one-sentence
definition; document-root `unidirectional`; the undefined `DV_PROPORTION`
extension URLs; the FHIRconnect library's duplicate names, dangling
references, mis-cased keywords, stale profile versions and the EEHRxF
context's `sem_ver` contradiction; the OMOCL grammar images that document a
header no file uses and a `ProcedureOccurrence` table naming condition
columns; the CDM `Integer` datatype typo; the ITS-REST OpenAPI's missing
commit headers and contradictory error schemas, its `OperationalTemplateV2`
schema being an empty object and its `adl2` route declaring no Web Template
representation while `adl1.4` does; the Simplified Formats specification's
silence on the node-id code space of an ADL 2 template; the reference OMOP
engine's concept resolution without a validity filter; and, to HL7 Europe, the
discharge-report snapshot unreachable through its version history.

Tracked, not reported: the identity revision (specification pull request
#94), re-adjudicated on merge; the sub-contexts the specification merged as
pull request #100 (`slotContext`, `scope`, `contexts`), which the bridge does
not yet read (#864); OMOP CDM
v5.5.0; the HL7 Europe guides in ballot; the implementing act for the
exchange format.
