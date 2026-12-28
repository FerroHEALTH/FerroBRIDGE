<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The interoperability component

Regulation (EU) 2025/327, the European Health Data Space regulation
(<https://eur-lex.europa.eu/eli/reg/2025/327/oj>), defines the European
interoperability software component for EHR systems as "a software component
of the EHR system which provides and receives personal electronic health
data under a priority category ... in the European electronic health record
exchange format" (Art 2(2)(n)). An EHR system that claims compliance carries
one (Art 25(1)), and Annex II, points 2.1 to 2.3, says what it must provide
and receive.

FerroBRIDGE ships that component as the Rust crate
[`eehrxf`](https://crates.io/crates/eehrxf), published from this repository
on the crate line ([Crate versions](../contribute/crate-versions.md)). An EHR
system or a gateway in front of several of them links the crate and serves
the documents it builds on its own FHIR face; the crate holds no route, no
store and no access record of its own.

Nothing on this page is a conformance claim. The Commission has not adopted
the implementing act that lays down the exchange format (Art 15(1)), so the
crate is built against its published proxies, listed under
[The pinned proxies](#the-pinned-proxies), and is read again against the act
when it is adopted.

<!-- toc -->

## What the crate holds

The crate has one Cargo feature per priority category of Art 14(1) and one
per serialisation, and no default feature:

| Feature | What it adds |
|---|---|
| `patient-summary`, `prescription`, `dispensation`, `imaging`, `laboratory`, `discharge` | the category of Art 14(1)(a) to (f): its Xt-EHR logical model, its obligations profile and its [crosswalk](category-crosswalks.md) to the HL7 Europe profiles |
| `vaccination` | the MyHealth@EU vaccination history, outside the Art 14(1) categories: the crosswalk from the Xt-EHR `EHDSImmunisation` model to `vaccination-myhealtheu-euvac`, and with `fhir-r4` the [vaccination history document](#the-vaccination-history) |
| `fhir-r4` | the exchange format in FHIR R4: the patient summary document, the prescription and dispensation records, a [received document](receiving-documents.md) read and checked, the terminology rules and the record of each transformation; it compiles no openEHR crate |
| `openehr` | turns on `fhir-r4`, and maps openEHR compositions to the exchange format and back through FHIRconnect 1.0.0 contexts run in process by the `fhirconnect` crate |

Without a feature the crate is the format-neutral dataset model: `dataset`
reads the Xt-EHR *EHDS Logical Information Models* package as data, every
logical model on its canonical URL and every element on its element path,
with what the obligations profiles ask of a producer and a consumer. No
element is a Rust type of its own, so a new release of the models is a new
package, never new code.

`draft` sets the data sets of the draft implementing act of 2026-11-23
(Annexes III to X) beside those models, one row per annex element with its
Xt-EHR element, the cardinality on both sides and how the two differ. The
draft leads where they differ, and the crate's tests fail when the annex
text or the package and the rows disagree.

The crate authors no mapping language and no profile mapping: FHIRconnect
files are its input. It depends on no logging component and on no
application, so it and the European logging component stay independent of
each other, as Art 2(2)(n) and (o) define them. The Rust documentation is
on [docs.rs](https://docs.rs/eehrxf).

## The profile checks

The crate holds what it reads and what it writes to the pinned profiles in
four ways:

- **The crosswalks:** a test per category holds every row to the packages
  it names, and fails when an element a producer must populate has no row,
  when a row names an element or slice the profile lacks, or when a row's
  obligation differs from the obligations profile
  ([The category crosswalks](category-crosswalks.md)).
- **The structural check of a received document:** `ReceivedDocument::check`
  walks the document's `Bundle` and `Composition` profiles: cardinalities,
  `fixed[x]` and `pattern[x]` values and slices, with every constraint it
  cannot evaluate listed
  ([The structural check](receiving-documents.md#the-structural-check)).
- **The full validation of a received document:**
  `ReceivedDocument::validate` hands the document to
  [`ferrobridge-validator`](https://docs.rs/ferrobridge-validator), this
  repository's FHIR R4 profile validator, over the category's `Bundle`
  profile and its whole dependency closure
  ([Full validation](receiving-documents.md#full-validation)).
- **HL7's FHIR Validator over the documents it writes:** the suites that
  write a patient summary or a laboratory report document and hold it to the
  profiles also write it to the directory `EEHRXF_EMIT_DIR` names, and so
  does the suite that maps a prescription and a dispensation to their MPD
  resources. The server's suites that open the patient summary through a
  SMART Health Link write it there too, in the CI `e2e (containers)` shards,
  which write only the documents no other job writes: the plain
  `Patient/$summary` documents come from the `test` job alone, so each
  document is validated once. The CI `fhir-validator` job runs HL7's FHIR Validator over every one of them, offline, against `hl7.fhir.eu.eps` 1.0.0-ballot,
  `hl7.fhir.eu.base` 2.0.1, `hl7.fhir.eu.laboratory` 2.1.0,
  `hl7.fhir.eu.mpd` 1.0.0, the remaining-dispensations extension and the
  MyHealth@EU Master Value Sets Catalogue, with the jar and every package
  pinned by sha256 in `docs/VERSIONS.md`. It fails on an error, a fatal issue
  or a claimed profile the validator could not find. Its results, each
  document with the validator's outcome and a summary, are the
  `eehrxf-fhir-validation` artifact of the run. They are the evidence for the
  documents the component writes.
- **The MyHealth@EU guides on their CI line:** the same job measures the
  component's documents against five MyHealth@EU guides as built on
  `build-fhir.ehdsi.eu`, each pinned by sha256 and read from a copy committed
  in the repository, because the publisher overwrites a build in place: each laboratory report against Laboratory
  9.2.0, each discharge report against HDR 9.2.0, each imaging report against
  Imaging 9.1.1, every entry of a type Core
  1.0.1 profiles against that profile, and every coding against the value
  sets of the Master Value Sets Catalogue 10.1.0. Each guide is a conformance
  corpus with a pass list under `conformance/myhealth-eu-*/`, so a case that
  stops passing fails the job, and its README badge shows the count. A badge
  is a self-test against the named CI build, never a certification.
- **The MyHealth@EU Vaccination guide:** the same job validates each
  vaccination history in a run of its own against `myhealth.eu.fhir.euvac`
  10.0.0-preview and its dependency closure, and measures it as the
  `myhealth-eu-euvac` corpus. The guide is a preview, not a release, and its
  badge names the preview.

## The vaccination history

MyHealth@EU Requirements Catalogue v10.0.0 §1.24 asks the contact point of a
patient's country of affiliation to make the patient's vaccination history
available to a health professional abroad. Vaccination is none of the
priority categories of Art 14(1), so the document follows the MyHealth@EU
Vaccination guide (`myhealth.eu.fhir.euvac` 10.0.0-preview, canonical
`http://fhir.ehdsi.eu/euvac`), behind the `vaccination` feature:

- **The document:** `VACCINATION_HISTORY_FORM` writes a
  `bundle-euvac-myhealtheu` whose `composition-euvac-myhealtheu` is of
  type LOINC 11369-6 and holds the one `immunisations` section. The form
  refuses a document with no immunisation, since the bundle's
  `entry:immunisation` slice is `1..*`, and one without a legal
  authentication, since `Composition.attester:legalAuthenticator` is `1..1`;
  the authentication comes from the Annex III metadata.
- **The mapping:** the shipped `euvac` project maps the immunisations
  section of FerroBRIDGE's patient summary template, the CKM vaccination
  list. Each dose of `ACTION.medication.v1` administered (`at0006`),
  aborted (`at0158`) or omitted (`at0018`) there is a `vaccination-myhealtheu-euvac` with its
  vaccine, its batch, time, route and comment, and the reason (`at0021`)
  of one that was not given. The sequence number (`at0025`) is
  `protocolApplied.doseNumberPositiveInt`, and a dose without one carries a
  data-absent-reason, which the run declares as a loss. The vaccination
  country, a `location-myhealtheu-core` the profile requires
  (`Immunization.location` 1..1), is the country of the address the record
  gives for the place of the vaccination: `CLUSTER.organisation.v1` with
  `CLUSTER.address.v1` in the Extension of the action. A record that names no
  country gives a place with a data-absent-reason, declared as a loss too. The
  territory of the composition says where it was written, so it is never the
  vaccination country. Where the place stands is FerroBRIDGE's own design.

```mermaid
sequenceDiagram
    participant Caller as Gateway
    participant Mapping as euvac project
    participant Doc as Document
    Caller->>Mapping: patient summary composition
    Mapping-->>Caller: Composition, Immunization, Location, Provenance
    Caller->>Doc: patient, authors, mapped composition, Annex III metadata
    Doc-->>Caller: bundle-euvac-myhealtheu
```

## The Annex III metadata

Art 4 and Annex III of the draft implementing act put the metadata of
Table 1 on every document and the metadata of Table 2 on every data group.
`document::metadata` writes them: `DocumentMetadata` holds what Table 1 asks
beyond the parts a document already takes, `Document::with_metadata` writes
it on the `Composition`, and `DocumentMetadata::describe` writes the
`DocumentReference` describing the document, with the `masterIdentifier`,
`type`, `subject`, `date` and `description` MyHealth@EU
DocumentReference-minimal requires. `DocumentMetadata::from_composition`
reads the version, the language and the period from the openEHR
composition. With metadata set, every data group takes the document's date
and language where it carries none, and one with no subject is refused. The
crate documentation lists where each Table 1 element is written. FHIR R4
holds one `Composition.language` and one `practiceSetting`, so a second value
is refused rather than dropped.

Xt-EHR D5.2 Table 3 adds traceability metadata that Annex III does not ask
for. The draft leads, so each is recorded as followed or not:

| D5.2 Table 3 element | Followed | Where, or why not |
|---|---|---|
| `authorRole` | no | Annex III asks for no role; `author[x]` names the author |
| `sourceSystem` | yes | `meta.source` of the `Composition` and the `DocumentReference`, when the caller sets it |
| `creationDate` | yes | `Composition.date` and `DocumentReference.date`, Table 1 `date` |
| `lastModified` | no | Annex III Table 1 has no such element; a server sets `meta.lastUpdated` |
| `provenanceEvent` | yes | the `Provenance` each mapping run writes |

## The representations

Art 3(1) of the draft implementing act exchanges a document as (a) a PDF
attachment embedded in a FHIR resource with its metadata, (b) FHIR
narrative by data group, (c) structured FHIR with its narrative, or (d) for
imaging, DICOM with a FHIR report and manifest. Annex II admits PDF/A-1a or
PDF/A-1b alone, and admits (d) for imaging only.

- **(a) PDF:** `PdfA::new` accepts a PDF only when its XMP metadata carries
  the PDF/A identification schema with part 1 and conformance A or B, and
  refuses any other with a typed error. `DocumentMetadata::describe_pdf`
  embeds the bytes unchanged in a `DocumentReference`, `contentType`
  `application/pdf`, with their size and SHA-1, beside the full Annex III
  metadata. The `DocumentReference` is the FHIR resource Art 3(1)(a) names,
  and the one MyHealth@EU searches by content type.
- **(b) Narrative:** `Document::narrative_only` writes the sections with
  their narrative and refuses a section given a structured entry. A section
  rule of the category's profile that asks for an entry or an empty reason
  still holds, so a category whose profile does not permit a narrative-only
  section refuses it.
- **(c) Structured** is what every category's document writes.
- **(d) DICOM with a FHIR report and manifest:** beside the imaging report,
  `Manifest` writes the imaging study of Annex VII as an HL7 Europe Imaging
  Manifest 1.0.0-ballot `EuMadoBundle`. The study's identity, modality,
  start and procedure come from the `ImagingStudy` the imaging mapping
  writes. Its series, instances and WADO-RS services are DICOM facts that
  openEHR does not hold, so the caller passes them in from the image
  archive (QIDO-RS). A manifest without them is refused with a typed error,
  and none is ever made up.

Which representations a system declares per category is configuration: a
`Declarations` map from the category code of HL7 Europe's
`EEHRxFDocumentPriorityCategoryCS` (`Patient-Summaries`,
`Laboratory-Reports` and the others) to its representations (`pdf`,
`narrative`, `structured`, `dicom`), read with serde from the system's
configuration and held to Annex II by `Declarations::check`.
`Declarations::structured` declares structured FHIR for every category, and
DICOM beside it for imaging.

## The definitions it publishes

The component writes two things no specification defines, and FerroBRIDGE
publishes both under its own domain:

- **The archetype-local code systems:** an archetype's local codes are
  written under `https://ferrobridge.eu/fhir/CodeSystem/archetype-local/`
  followed by the archetype id, one code system per archetype. The page at
  that base describes them.
- **The remaining-dispensations extension:** the number of dispensations a
  prescription item has left travels in
  `https://ferrobridge.eu/fhir/StructureDefinition/remaining-dispensations`
  on `MedicationRequest.dispenseRequest`, as a `valueUnsignedInt`. The site
  serves its `StructureDefinition` at that URL, and at the same URL with
  `.json`.
- **The limit-included extension:** an HL7 v2 range such as `<5.0` leaves 5.0
  out, and an R4 `referenceRange` counts its limits in. The HL7 v2 face writes
  `https://ferrobridge.eu/fhir/StructureDefinition/limit-included` with
  `valueBoolean` false on such a range, and the shipped mapping stores it as
  `lower_included` or `upper_included`.
- **The time-not-stated extension:** a laboratory report whose sender does not say
  when the specimen was taken has `data-absent-reason` `unknown` as its time.
  `https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-time-not-stated` beside
  it holds the latest it can be, as a `valueDateTime`, which openEHR needs for the
  event. Read back, the report and each of its results have `unknown` as their time,
  and the extension is left out.
- **The profiles of its own:** some shipped mappings claim a profile that no
  published guide has, because a report or a visit that came in over HL7 v2
  lacks what the national and European profiles require. They are `ecg-report`,
  `spirometry-report`, `hl7v2-laboratory-report`, `hl7v2-laboratory-result` and
  `hl7v2-visit`, with the extension `hl7v2-visit-death`. Each says only what tells its resource apart,
  and the site serves it at its URL in the same way.

## The pinned proxies

Each proxy is vendored by `scripts/vendor/eehrxf.sh` as the archive its
publisher serves, pinned by URL and sha256 in `docs/VERSIONS.md`, and read by
the crate's tests:

| Proxy | Version | What the crate reads it for |
|---|---|---|
| Xt-EHR EHDS Logical Information Models (`xtehr.eu.ehds.models`) | 1.0.0 | the dataset model of every category |
| HL7 Europe Patient Summary (`hl7.fhir.eu.eps`) | 1.0.0-ballot | the patient summary document and its crosswalk |
| HL7 Europe Base and Core (`hl7.fhir.eu.base`) | 2.0.1 | the core profiles a patient summary section claims |
| HL7 Europe Medication Prescription and Dispense (`hl7.fhir.eu.mpd`) | 1.0.0 | the prescription and dispensation records |
| HL7 Europe Laboratory Report (`hl7.fhir.eu.laboratory`) | 2.1.0 | the laboratory report crosswalk and document |
| HL7 Europe Imaging Report (`hl7.fhir.eu.imaging`) | 1.0.0-ballot | the imaging report and imaging study crosswalks |
| HL7 Europe Imaging Manifest (`hl7.fhir.eu.imaging-manifest`) | 1.0.0-ballot | the imaging study manifest |
| HL7 Europe Hospital Discharge Report (`hl7.fhir.eu.hdr`) | 1.0.0 | the discharge report crosswalk and document |
| MyHealth@EU Master Value Sets Catalogue (`myhealth.eu.fhir.mvc-package`) | 9.1.0 | the preferred system of each terminology |
| MyHealth@EU Vaccination (`myhealth.eu.fhir.euvac`) | 10.0.0-preview, a preview | the vaccination crosswalk and the vaccination history document |

## Where it stands

The patient summary is the most complete category: the crosswalk, the
document `Bundle`, its mapping from openEHR, the terminology rules and the
receipt are built. The prescription and dispensation records are read and
written in the MPD form, and [mapped from and into openEHR](prescription-mapping.md)
through FerroBRIDGE's MPD contexts. The laboratory report is
[mapped from and into openEHR](laboratory-mapping.md) through the shipped
laboratory project and received as a `Bundle-eu-lab`. A non-laboratory
medical test report of Annex VIII, a spirometry or an electrocardiogram
result, is mapped from openEHR through the shipped `test-report` project into
an R4 `DiagnosticReport` that claims no profile, since no HL7 Europe guide
profiles one. It is `final` only when the record holds a person's judgement:
an electrocardiogram that only the device has read is `partial`, with the
device's words as a result that says so, and one nobody has read is
`unknown`. Each global value of the electrocardiogram and each volume, flow, pressure
and ratio of the spirometry is a result of the report with its unit, its code
and the time of its event; a predicted value and the kind of test stand
beside the value as components, and the technical quality, the remark and the
name of the event in its `note`. The report's text names what it does not
show, such as the values per lead. Coming in, a measurement that was withdrawn,
that is of another time than its report, or that is `preliminary` in a report a
person concluded is left out, and the answer names it. What its `note` says is
stored in the comment of the event, and goes out again with each measurement. An
app that draws a measurement over time reads the `note` too: a value after a
bronchodilator has the same code as one before it. The imaging report is
[mapped from and into openEHR](imaging-mapping.md) through the shipped
imaging project, over FerroBRIDGE's template of published CKM archetypes,
and received as a `BundleReportEuImaging`. The discharge report is
[mapped from and into openEHR](discharge-mapping.md) through the shipped
HDR project over FerroBRIDGE's discharge report template and received as a
`bundle-eu-hdr`. The vaccination history is
[mapped from openEHR](#the-vaccination-history) through the shipped `euvac`
project and written as a `bundle-euvac-myhealtheu`. The open
work is on the [tracker](https://github.com/FerroHEALTH/FerroBRIDGE/issues).
The profiles this repository's own FHIR facade maps to, category by category,
are on [EHDS readiness](ehds-readiness.md).
