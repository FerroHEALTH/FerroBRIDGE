<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Laboratory reports from openEHR

The `openehr` and `laboratory` features map an openEHR laboratory report to
the HL7 Europe Laboratory Report 2.1.0 document, and map a received
laboratory report document into openEHR. Regulation (EU) 2025/327 names
medical test results, laboratory results included, as a priority category
in Art 14(1)(e).

## The shipped mappings

The crate ships the FHIRconnect 1.0.0 projects it runs under `mappings/` in
its package, and `eehrxf::mappings` embeds them as text. `MPD` is the
[prescription and dispensation](prescription-mapping.md) project.
`LABORATORY` is the laboratory project over FerroBRIDGE's laboratory report
template, whose laboratory result, analyte and specimen archetypes are
CKM's. `Mapping::compile_project` compiles a project from its embedded
text with no file written, and `Project::write_to` writes a project's files
where a system keeps its mappings, the paths `Mapping::compile` takes. FerroBRIDGE's own
round-trip tests read the same directories, so a system that depends on the
published crate runs the files those tests prove.

| Context | openEHR | Laboratory Report profile |
|---|---|---|
| `ferrobridge_eu_laboratory.context` | `OBSERVATION.laboratory_test_result.v1` | `DiagnosticReport-eu-lab`, with an `Observation-resultslab-eu-lab` per analyte and a `Specimen-eu-lab` per specimen |
| `ferrobridge_eu_lab_composition.context` | `COMPOSITION.report-result.v1` | `Composition-eu-lab`, whose section references the report |

`LABORATORY` compiles the report context. The composition context maps the
same template, so a mapping compiles it on its own.

The code of the document's section goes out as the test's code. Going in, the report states its
own code, so the section's is named as not stored. A record with several events is read when
the name of an event tells each panel from the report ([a panel](#a-panel-and-its-results)), and refused
otherwise, since nothing says which of them the report is.

The status of a report has more codes than that of a document (R4 `composition-status`), so a
`Composition` that goes out has the wider code: `corrected` and `appended` are `amended`, and
`partial` is `preliminary`. The `DiagnosticReport` beside it keeps the code of the report. A
report that is `registered`, `cancelled` or `unknown` is refused: a document has no status for
one that has no result yet, for one that will never have any, or for one whose status nobody
knows, and each other code would say something that is not so. When an earlier version of such a
report went out as `final`, the receiver keeps that one, for instance after the report was
cancelled, and somebody has to remove it there.

## The template

The project maps over `ferrobridge_laborbericht.v1.0.0`, which the crate
ships beside the project's files as
`mappings/laboratory/ferrobridge_laborbericht.opt`. It is the published
`KDS_Laborbericht` operational template with one node added: the Comment
(`at0007`, free text) of `COMPOSITION.report-result.v1` revision 1.1.0 in
the composition's `other_context`. `KDS_Laborbericht` leaves that Comment
out, and it has no other free-text element outside the clinical content.
Every other constraint is `KDS_Laborbericht`'s. The template is a modified
copy under the Apache License 2.0 of its source, and `PROVENANCE.md` beside
it records the source and the change.

A CDR that stores received laboratory reports needs
`ferrobridge_laborbericht.opt` uploaded, through the openEHR ITS-REST
template upload or the CDR's own tool, before the first report is
committed. A received report is always written under this template.

A CDR can also hold laboratory reports under the unmodified
`KDS_Laborbericht`, written by systems other than FerroBRIDGE.
`LABORATORY.parents()` names that template, and `Mapping::reading` takes
it: each context compiles once more against `KDS_Laborbericht`, so a
composition of either template maps out of openEHR to the same resources.
The run's `Provenance` names the template of the composition it read. A
template the project does not declare is refused with
`MappingError::NotParent`. FHIRconnect 1.0.0 names one template per context,
so the context files stay as they are. Reading the parent template's
compositions is FerroBRIDGE's own design.

## Mapping out of openEHR

`Mapping::to_fhir_with` maps a committed composition to a FHIR R4
`collection` Bundle: the report, its results and specimens, and one
`Provenance` covering them. `Document::with_mapped_report` takes that Bundle
into a laboratory report document: the report becomes the
`DiagnosticReport-eu-lab` the `Bundle-eu-lab` holds beside its composition,
the results, the specimens and the `Provenance` become entries, and the
method answers the `fullUrl` of each result for the section that lists
them. The document's `Composition` is the system's own, as for every form
of the component; the caller chooses the section by the study type of the
report, one of the `LAB_SLOTS`.

Each result is an `Observation-resultslab-eu-lab`, which requires an
`effective[x]` and a `performer`. The result takes the time of its
laboratory test result's event. `KDS_Laborbericht` holds no party for the
performing laboratory, so the mapping writes `performer` absent: a
`Reference` carrying only the FHIR R4 `data-absent-reason` extension with
the code `unknown`. The run declares that element as a loss in its
`OperationOutcome`, so the gap stays visible. A template that carries the
performing laboratory as a party would let the mapping write the real
performer and remove the absent one.

## Receiving a laboratory report

`ReceivedDocument::category` names a document whose `Composition.type`
carries LOINC `11502-2` a laboratory report. `Composition-eu-lab` binds
`Composition.type` to the `lab-reportType-eu-lab` value set, which holds
that one code. `Category::profiles` then names `Bundle-eu-lab` and
`Composition-eu-lab`, which `ReceivedDocument::check` holds the document
to. `Mapping::to_openehr` maps the document's report into one
`ferrobridge_laborbericht.v1.0.0` composition and keeps the document as
received in the composition's `FEEDER_AUDIT.original_content`.

`KDS_Laborbericht` holds one report identifier. A report in a
`Bundle-eu-lab` carries its own identifier and the document's
(`dr-comp-identifier`), so the run keeps one, declares the other lost in
the composition's `OperationOutcome`, and the original document still
holds both.

A result's reference range maps into the `normal_range` of its quantity,
both bounds with their units, and back out as `referenceRange`. The range
mapping is appended under `analyteMeasurement`, the mapping that writes the
analyte value. `KDS_Laborbericht` allows any number of analyte clusters and
exactly one value element `items[at0001]` in each, and `analyteMeasurement`
writes that `DV_QUANTITY` whole, so the bounds merge into it as its
children. A mapping of its own onto `items[at0001]` would write a second
value with no `magnitude`, which the reference model refuses. R4 reads a
range with no `type` as the normal range, so such a range maps to
`normal_range`. A range with a `type`, such as a treatment range, maps to
one element of the quantity's `other_reference_ranges`: its `type` is the
element's `meaning`, and its `low` and `high` the bounds of the element's
`range`. Served out of openEHR, each element of `other_reference_ranges`
comes back as a `referenceRange` with that `type`, after the normal range,
in the order the composition holds them.

A range that is for a group (`appliesTo`) or an age is never the normal
range of this patient, not even when it is the only one. It maps to
`other_reference_ranges` too, with the group, or the `text` of a range for an
age, as its `meaning`. The reference model has one text there, so going out
the group comes back as `type`. A write is refused when a range would lose
for whom it is: a range with a `type` and a group, with a group and an age,
with two groups, or several ranges that say nothing of whom they are for. A
range in words alone has no place in the archetype. It is a comment of the
analyte that says what it is, "Reference range: Negative", and comes back as
`referenceRange.text`. A comment that opens with these words is read as a range.

The results of a report stand in one event, which has one time: that of the results. When the
report states another one, the answer names `DiagnosticReport.effective`, which is not stored.
Two offsets that name one moment (`08:00Z`, `10:00+02:00`) are one time. Results of different times need
a report for each time. A report is refused when two of its
results state different times, or when one states a time that the report does not and another
states none: the record would show a result at the time of another. The refusal names the result.
The same holds for the members of a panel, whose event has a time of its own. A result that states
a period, such as the collection of a day, gets the time the report states, and the answer names
`Observation.effective`. A report alone and a document that holds it are stored, or refused,
alike. Refused too are several flags of one result, because the
template holds one flag code.

A result collected over a time (`effectivePeriod`), such as a 24-hour urine, is stored at the time
of its report. The answer and the comment of the record name `Observation.effective`, and the
original content keeps the period.

The status of a specimen is stored beside its type (`items[at0041]`), so a reader sees that a
result was measured in an `unsatisfactory` one, with its `condition` and its `note`. The place of
the condition takes a code, so one in words alone is named as not stored. A specimen
`entered-in-error` is left out and named, and the results stay.

Of several `identifier`s the first one that is not `old` or `temp` is stored,
and the answer names the others.

### A panel and its results

A panel is an event of its own, named by its code, with its members as analytes. An organism
with its antibiotic results listed under it is one event, which holds the organism and its
results. A panel with no value of its own has no place for its status, its interpretation, its
notes, its method and its time of issue, and the answer names each.

A read gives each panel as an `Observation` with its code and its time, whose `hasMember` lists its
results. An organism is the value of its own `Observation`, with its status, its flag and its notes,
and `hasMember` lists its antibiotic results, never those of another organism. FerroBRIDGE knows the
organism by its code: of the results in the event it alone has the code of the event's test name.
Where no result has that code, or several have, FerroBRIDGE does not guess. The group then has no
value, lists all of them, and says in `dataAbsentReason` that the record does not tell.

The status of a panel without a value is not stored. It reads as `unknown`, or as that of the report
when the report is withdrawn or cancelled.

The event of a panel is told from the one of the report by its name, `Panel of results`, or
`Result with results of its own` where the panel has a value. A report with panels that was stored
before v0.0.47 has no such names.

An entry with several groups of results and no such names can also be of another application, or hold
several reports: a document with two reports stores each as an event of one entry. The record does not
tell these apart, so a read refuses the entry, and the answer says so and names the id of the report.

- When it is one report, send that whole report again with `PUT` to that id. It can then be read. A
  second `POST` stores another report and leaves the old one, with its results, as it is.
- When it holds more than one report, read the composition the answer names in the CDR. The answer does not
  advise a `PUT` when a panel in the entry has its name, since the entry then holds more than one report
  or is of another application.

A `PUT` takes the place of the whole entry, so FerroBRIDGE refuses one that leaves out a result
that stands there: it may be of the report of another laboratory. It also refuses the `PUT` when the
composition holds other content too and the report as sent changes a value they share. Read such a report
in the CDR, or have the application that wrote it change the record.

A search for `Observation` with the set `annex-x` gives an organism and leaves out its antibiotic
results, since such a result alone does not say which organism it is about. The answer says how many
it left out and names their `DiagnosticReport`. A read of the id of an antibiotic result that an
earlier release gave out answers `404` and names the report too.

An organism found by a search or read by its id has no `hasMember`. When it has antibiotic results, a
`note` says so and names the report that lists them. FerroBRIDGE takes that note out when the resource is
sent back, so it is never stored as a comment of the laboratory. The resource also
carries the tag `SUBSETTED`, whose extensions name `hasMember` and refer to that report
([when the record holds more](../integrate/fhir-facade.md#when-the-record-holds-more)). A search
also warns of it.

Two more kinds of results are given with the same tag, and with a warning in a search:

- results of an entry with several groups that have no names, such as a report with panels from
  before v0.0.47, where nothing shows that they
  belong to an organism. The organisms of such an entry are known by their code too, so their
  antibiotic results are left out as above;
- susceptibility results of which the record does not name the organism: those of a panel without a
  value, and those the report lists by themselves. The `DiagnosticReport` that holds them carries the tag
  too, and `$tofhir` names them in its `OperationOutcome`.

FerroBRIDGE knows a susceptibility result by its `interpretation`: a code of the HL7 value set
[ObservationInterpretationSusceptibility](https://terminology.hl7.org/ValueSet-v3-ObservationInterpretationSusceptibility.html),
such as `S`, `I`, `R`, `NS` or `SDD`. In a panel one such result is enough for all of them. A result without
that code is missed, such as an MIC that has a value and no interpretation, or `resistant` as the value
alone. Nothing warns of it then.

Where no read gives the report, each of these answers names the composition to read in the CDR.

`_include=DiagnosticReport:result` gives the groups and not the results they list. Read those by the
references in `hasMember`.

Of every result, listed by the report or by a panel, the answer names the `performer`, the
`specimen`, each `component` and the `dataAbsentReason` as not stored. The specimens the report
itself lists are stored.

A panel that is `entered-in-error` or `cancelled` is refused unless each of its members is one
of the two as well, with a value of its own or without. A member that is `final` would read as a
valid result, since the record holds its status beside it and not that of the panel. To withdraw
a panel, send the status of each of its results too.

### A culture with a susceptibility panel

A result listed under another one may not list results of its own. A report with a deeper
culture is refused, and nothing of it is stored. The refusal names the `Observation.hasMember`.
The culture example of the HL7 Europe Laboratory Report 2.1.0 guide
(`BundleLabResultMicroCultureSusc`) has that deeper shape: the culture lists organisms, and an
organism lists its susceptibility panel. Expect most cultures written after it to be refused.
It is refused for another reason first: two of its panels have a name in words and no code, and the record
takes a code there. The refusal then names the panel and asks for a `coding` with a code and its system
([#3695](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3695)). With those codes the shape is refused as above.

What is stored is this shape:

- each organism is an entry of `DiagnosticReport.result`, with the organism as its value;
- each antibiotic result stands directly in the `hasMember` of its organism.

Keep a report of the deeper shape available to its readers another way until the record can hold
it ([#3490](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3490)).

### Finding an antibiotic result with its organism

An organism and its results belong together inside one event only. Ask for both in one `EVENT`:

```sql
SELECT organism/items[at0001]/value/value AS organism,
       antibiotic/items[at0024]/value/value AS antibiotic,
       antibiotic/items[at0001]/value AS result,
       antibiotic/items[at0004]/value/value AS interpretation,
       antibiotic/items[at0005]/value AS status
FROM EHR e CONTAINS COMPOSITION c
  CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]
  CONTAINS EVENT v[at0002]
  CONTAINS (CLUSTER organism[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]
    AND CLUSTER antibiotic[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1])
WHERE e/ehr_id/value = $ehr_id
  AND organism/items[at0024]/value/defining_code/code_string = $organism_test
  AND antibiotic/items[at0024]/value/defining_code/code_string = $antibiotic
```

`$organism_test` is the code the sender names the organism's own result by. It is the code of the
event's test name (`at0005`) too. A query that asks for the two clusters under the
`OBSERVATION`, without the `EVENT`, pairs one organism with the result of another.

The result is asked for whole, since it is a quantity, an ordinal or a text. Read it with its status:
a withdrawn result keeps its value.

A FHIR search for one antibiotic with the set `annex-x`, such as `Observation?code=`, does not give
the result. The answer counts what it left out and names each `DiagnosticReport`, where the result
stands under its organism.

The order a report answers maps by its identifier into the template's test
request details (`protocol[at0004]/items[at0094]/items[at0063]`), which
`KDS_Laborbericht` annotates with `DiagnosticReport.basedOn`, and comes
back as a `Reference` to a `ServiceRequest`.

Each received element that the run carries into no structured element is a
`warning` issue in the composition's `OperationOutcome`, its `expression`
the element's path: the PDF of the report, a range's `text`, the order a result answers, or an
order named by `reference` alone. The original document still holds them.
The composition names the same elements twice: in its feeder audit, and in
its Comment, which opens with `receive::openehr::COMMENT_LEAD` and lists
each element on a line of its own, in words and by its FHIRPath, so a clinician reading the record sees what
the composition does not carry.
