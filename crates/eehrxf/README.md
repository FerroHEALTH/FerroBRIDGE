<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# eehrxf

The European interoperability software component of an EHR system under
Regulation (EU) 2025/327 (the European Health Data Space), in Rust: the
European electronic health record exchange format of Art 15, as its
published proxies carry it until the Art 15(1) implementing act is adopted.

- `dataset`: the format-neutral dataset model. A `DatasetModel` reads the
  Xt-EHR *EHDS Logical Information Models* package (`xtehr.eu.ehds.models`,
  a FHIR package archive) as data: every logical model keyed on its canonical
  URL, every element on its element path
  (`EHDSPatientSummary.allergiesAndIntolerances`), and every obligations
  profile with what a producer and a consumer must do with each element. No
  element is a Rust type of its own.
- `category`: one Cargo feature per priority category of Art 14(1)
  (`patient-summary`, `prescription`, `dispensation`, `imaging`,
  `laboratory`, `discharge`), each naming the logical model and the
  obligations profile of its dataset.
- `crosswalk`: per category, the rows from the Xt-EHR element paths to the
  eHealth Network element ids and to the elements and slices of the HL7
  Europe profile, with the producer obligation and the profiles a
  FHIRconnect context may map to in order to feed each. `Crosswalk::check`
  holds the rows to the packages they name, and `Category::crosswalks`
  names a category's crosswalks, one per dataset. The patient summary
  (`crosswalk::patient_summary`, feature `patient-summary`), the electronic
  prescription (`crosswalk::prescription`, feature `prescription`), the
  electronic dispensation (`crosswalk::dispensation`, feature
  `dispensation`), the imaging report and the imaging study
  (`crosswalk::imaging`, feature `imaging`, against the HL7 Europe Imaging
  Report 1.0.0-ballot composition with its `DiagnosticReport`, and its
  `ImagingStudy`), the laboratory report (`crosswalk::laboratory`, feature
  `laboratory`) and the discharge report (`crosswalk::discharge`, feature
  `discharge`) carry one, the two medication ones against the HL7 Europe MPD
  1.0.0 `MedicationRequest-eu-mpd` and `MedicationDispense-eu-mpd` profiles,
  the laboratory report against the HL7 Europe Laboratory Report 2.1.0
  `Composition-eu-lab` with its `DiagnosticReport-eu-lab` companion
  (`Crosswalk::check_with`), and the discharge report against the HL7
  Europe Hospital Discharge Report 1.0.0 `composition-eu-hdr` profile.
  Outside the categories, the feature `vaccination` carries
  `crosswalk::vaccination`, the Xt-EHR `EHDSImmunisation` model against the
  MyHealth@EU Vaccination 10.0.0-preview `vaccination-myhealtheu-euvac`
  profile.
- `fhir-r4`: the FHIR R4 serialisation of the exchange format. It compiles
  the R4 resources and no openEHR crate.
  A document's language is one RFC 5646 language-region tag built from the
  openEHR composition's `language` and `territory`
  (`document::language::DocumentLanguage`), and a form whose `Composition`
  profile binds the language `required` takes it only as a `HeldLanguage`,
  which the terminology server's `ValueSet/$validate-code` gives. The
  discharge report has the HL7 Europe form and the MyHealth@EU Hospital
  Discharge Report 9.2.0 form (`MYHEALTHEU_DISCHARGE_REPORT_FORM`), whose
  author is the one the record names (`document::authored::recorded_author`).
- `mapping` (feature `openehr`, which turns on `fhir-r4`): FHIRconnect 1.0.0
  context mappings compiled once against an openEHR operational template and
  run in process, through the `fhirconnect` engine, over a
  canonical-JSON composition. The answer is a FHIR R4 `Bundle` of the mapped
  resources with one `Provenance` covering them.
- `mappings` (feature `openehr`): the FHIRconnect projects the crate ships
  under `mappings/` in its package, each embedded as text with the context
  mappings it compiles: `MPD` (features `prescription` or `dispensation`),
  the HL7 Europe MPD 1.0.0 request and dispense, and `LABORATORY` (feature
  `laboratory`), the HL7 Europe Laboratory Report 2.1.0 report with its
  results and specimens over `ferrobridge_laborbericht.v1.0.0`, the published
  `KDS_Laborbericht` template with the composition's Comment added, which
  ships as `mappings/laboratory/ferrobridge_laborbericht.opt`. A result that
  is a panel (`hasMember`, no `value[x]`) becomes an event of its own, its
  code the event's test name and its members the event's analytes; a
  report is refused when a member has members of its own or a withdrawn panel
  lists a result that is not, and a composition holding more than one
  event refuses `$tofhir`, since no FHIRconnect construct says which event is
  the report's. And
  `HDR` (feature `discharge`), the HL7 Europe Hospital Discharge Report
  1.0.0 composition, encounter, diagnostic summary, significant procedures
  and discharge medications over FerroBRIDGE's discharge report template, and
  `EUVAC` (feature `vaccination`), the MyHealth@EU vaccination history over
  the immunisations of FerroBRIDGE's patient summary template, which
  `document::vaccination::VACCINATION_HISTORY_FORM` writes as a
  `bundle-euvac-myhealtheu`. `Mapping::compile_project`
  compiles a project from its embedded text with no file written, and
  `Project::write_to` writes its files where a system keeps its mappings,
  the paths `Mapping::compile` takes. Three model mappings of the laboratory project are
  modified copies of FHIRconnect mapping library files and keep its Apache
  License 2.0, which `mappings/laboratory/PROVENANCE.md` records beside them.
- `medication` (feature `fhir-r4` with `prescription` or `dispensation`):
  the electronic prescription and dispensation datasets as Rust records.
  `Prescription::read` reads a member's `MedicationRequest`s, one per item,
  and `Dispense::read` its `MedicationDispense`, each strictly against FHIR
  R4 and with a typed refusal for an element the dataset requires and the
  resource lacks; `Prescription::requests` and `Dispense::resource` write
  them back in the MPD form. `Mpd` checks a resource, and each `Medication`
  it contains, against the vendored MPD profiles by the rules of the
  `receive` check. The number of dispensations an item has left travels in
  the extension
  `https://ferrobridge.eu/fhir/StructureDefinition/remaining-dispensations` on
  `dispenseRequest`, written only when a value is given; its FHIR R4
  `StructureDefinition` is `REMAINING_DISPENSATIONS_DEFINITION`, which the
  FerroBRIDGE site serves at that URL.
- `receive` (feature `fhir-r4`): a document received in the exchange format
  (Annex II 2.2 and 2.3). `ReceivedDocument::read` decodes it against FHIR R4,
  holds it to the document rules of the R4 `Bundle` (`bdl-9`, `bdl-10`,
  `bdl-11`), resolves its subject to its `Patient` entry and keeps its text
  byte for byte. `ReceivedDocument::check` walks a `Bundle` and a
  `Composition` profile read from the vendored package over it:
  cardinalities, `fixed[x]` and `pattern[x]` values, and slices, with every
  constraint it cannot evaluate listed. `ReceivedDocument::category` names
  the priority category whose document profile fixes a `Composition.type`
  coding of the document, or, for an imaging report, whose profile requires
  a `Composition.category` coding under either URL HL7 Europe Imaging
  gives it (`Category::document_categories`), and
  `Category::profiles` the profiles a document of it is held to: the patient
  summary, the imaging report, the laboratory report and the discharge
  report are received. With `openehr`,
  `Mapping::to_openehr` maps the document into one canonical composition
  through FHIRconnect and keeps the document in the composition's
  `FEEDER_AUDIT.original_content`; `ReceivedComposition::model` is the
  composition as the RM model holds it. Every element of the
  received resources, whatever its type,
  that the run carries into no structured element is a `warning` issue in
  `ReceivedComposition::outcome`, and is named by its FHIRPath in the
  composition's `FEEDER_AUDIT.feeder_system_audit.other_details`, beside the
  original content (`ReceivedComposition::not_carried`). Where the shipped
  project declares its template's composition-level comment
  (`Project::note`: the discharge, imaging and medical test reports), the
  same elements are written, in words and with their paths, into that
  `Comment` in the composition's `other_context`, where the record's reader sees them; compiling such a
  project against a template without the comment is refused. `receive::telling::Telling`
  is what both are written from, also for a server that runs `$toopenehr` itself.
- `terminology` (feature `fhir-r4`): the terminology rules. With `openehr`,
  `transcode` turns an openEHR text item into FHIR codings and narrative: a
  code in a preferred system as recorded, a `TERM_MAPPING` of match `=` as a
  second coding, every other match in the narrative, an archetype-local code
  displayed with its term from the operational template (`local`), and any
  other code in no preferred system under eHN PS Art 10(7). `system` writes
  each coding's system as a FHIR URI: a local code under its archetype's
  code system (`https://ferrobridge.eu/fhir/CodeSystem/archetype-local/`
  followed by the archetype id, described at that base), the openEHR names `SNOMED-CT`, `LOINC` and `ICD10` as their
  URIs, and a code of a terminology with no known URI as no coding, in the
  narrative and reported as unmapped. `ehn` holds the
  eHN Patient Summary §4 preferred systems, the default set. `Expansions` reads the value set
  expansions of a package, and `bindings::check_required` holds the
  `required` bindings of a profile to them, naming every binding it cannot
  evaluate. `Terminology` is the optional FHIR terminology server
  (`$translate`, taking only `equivalent` and `equal`, `$lookup`,
  `$validate-code`) behind the `TerminologyServer` seam; with none
  configured every operation fails closed.

The crate authors no mapping language and no profile mapping: the mapping
files are its input. It depends on no logging component and on no
application, so the two harmonised software components stay independent of
each other (Art 2(2)(n), (o)).

## Requiring the crate

The crate follows Cargo's SemVer rules: a compatible change moves the patch,
and a breaking change moves the minor while the crate is 0.x. Require it with a
caret range on its line, so one release serves every crate in your build that
uses it:

```toml
[dependencies]
eehrxf = "0.82"
```

Name a patch (`"0.82.N"`) when you need the first release that carries what
you use; the range is the same caret range.

## Licence

Licensed under either of the Apache License, Version 2.0 (`LICENSE-APACHE`)
or the MIT License (`LICENSE-MIT`), at your option, from version 0.66.1 on;
earlier versions keep the Business Source License 1.1 they were published
under. A contribution to this crate is licensed under the same terms.
