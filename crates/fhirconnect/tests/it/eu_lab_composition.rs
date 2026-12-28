// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The HL7 Europe Laboratory Report 2.1.0 `Composition-eu-lab` round trip: a
//! FerroBRIDGE document context over `ferrobridge_laborbericht.v1.0.0`, the
//! published `KDS_Laborbericht` template with the composition's Comment
//! added. The report composition is the Composition, whose one section
//! carries the test's code and references the `DiagnosticReport-eu-lab`, which
//! references its results and specimens.

use core::error::Error;
use std::sync::Arc;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::demographics::DemographicsError;
use fhirconnect::engine::demographics::IssuerDemographics;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::origin::Origin;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::seam::BundleReferences;
use fhirconnect::engine::seam::NoReferences;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::groups::Unnamed;
use fhirconnect::engine::traverse::groups::unnamed_events;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_openehr;
use fhirconnect::model::load::load_set;
use fhirconnect::resolve::compile::compile;
use fhirconnect::resolve::program::Program;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::CanonicalDocument as _;
use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;

use crate::laws;
use crate::support::SHIPPED;
use crate::support::SHIPPED_LABORATORY_TEMPLATE;
use crate::support::render;

/// The files this context loads, the context first, each in the shipped
/// laboratory project.
const FILES: &[&str] = &[
    "ferrobridge_eu_lab_composition.context.yml",
    "ferrobridge_report_result.v1.Composition.yml",
    "ferrobridge_eu_lab_composition.yml",
    "ferrobridge_eu_lab_composition_report.yml",
    "ferrobridge_eu_laboratory_panels.yml",
    "ferrobridge_laboratory_test_result.v1.yml",
    "ferrobridge_laboratory_test_analyte.v1.yml",
    "ferrobridge_specimen.v1.yml",
    "ferrobridge_eu_laboratory_analyte.yml",
    "ferrobridge_eu_laboratory_specimen.yml",
];

/// The context this crate authored for the profile.
const CONTEXT: &str = "ferrobridge_eu_lab_composition.context";

/// The canonical of the document's Composition profile.
const COMPOSITION_EU_LAB: &str =
    "http://hl7.eu/fhir/laboratory/StructureDefinition/Composition-eu-lab";

/// The canonical of the report profile.
const DIAGNOSTIC_REPORT_EU_LAB: &str =
    "http://hl7.eu/fhir/laboratory/StructureDefinition/DiagnosticReport-eu-lab";

/// Compiles the context against the template the shipped project maps over.
fn program() -> Result<(Arc<Program>, WebTemplateIndex), Box<dyn Error>> {
    let opt = openehr_its::opt14::from_xml(SHIPPED_LABORATORY_TEMPLATE)?;
    let index = WebTemplateIndex::build(&TemplateSource::Opt14(Box::new(opt)))?;
    let files: Vec<String> = FILES
        .iter()
        .map(|file| format!("{SHIPPED}/laboratory/{file}"))
        .collect();
    let set = load_set(files, &Library).map_err(|diagnostics| render(&diagnostics))?;
    let program = compile(
        &set,
        &MappingName::new(CONTEXT)?,
        &index,
        &SCHEMAS,
        &Library,
    )
    .map_err(|diagnostics| render(&diagnostics))?;
    Ok((program, index))
}

#[test]
fn the_composition_context_compiles_against_its_template() -> Result<(), Box<dyn Error>> {
    let (program, _) = program()?;
    assert_eq!(
        program.template().id().as_str(),
        "ferrobridge_laborbericht.v1.0.0"
    );
    assert_eq!(program.resource().as_str(), "Composition");
    Ok(())
}

/// A synthetic laboratory report document in the shape `Composition-eu-lab`
/// constrains: the required status, type, date, author, title and one
/// section, whose entry is the report, which references one result and one
/// specimen.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn document() -> (serde_json::Value, Vec<(String, serde_json::Value)>) {
    let composition = serde_json::json!({
        "resourceType": "Composition",
        "meta": {"profile": [COMPOSITION_EU_LAB]},
        "identifier": {"value": "synthetic-report-0003"},
        "status": "final",
        "type": {"coding": [{
            "system": "http://loinc.org",
            "code": "11502-2",
            "display": "Laboratory report"
        }]},
        "subject": {"reference": "Patient/synthetic-patient"},
        "date": "2026-03-02T09:30:00+01:00",
        "author": [{"display": "Synthetic Laboratory"}],
        "title": "Laboratory report",
        "section": [{
            "code": {"coding": [{
                "system": "http://loinc.org",
                "code": "24331-1",
                "display": "Lipid panel - Serum or Plasma"
            }]},
            "entry": [{"reference": "DiagnosticReport/synthetic-report"}]
        }]
    });
    let report = serde_json::json!({
        "resourceType": "DiagnosticReport",
        "id": "synthetic-report",
        "meta": {"profile": [DIAGNOSTIC_REPORT_EU_LAB]},
        "identifier": [{"value": "synthetic-report-0003"}],
        "basedOn": [{"type": "ServiceRequest", "identifier": {
            "system": "http://example.org/fhir/sid/ferrobridge-lab-orders",
            "value": "ORD-1"
        }}],
        "status": "final",
        "code": {"coding": [{
            "system": "http://loinc.org",
            "code": "24331-1",
            "display": "Lipid panel - Serum or Plasma"
        }]},
        "subject": {"reference": "Patient/synthetic-patient"},
        "effectiveDateTime": "2026-03-02T08:15:00+01:00",
        "result": [{"reference": "Observation/synthetic-cholesterol"}],
        "conclusion": "A synthetic conclusion."
    });
    let result = serde_json::json!({
        "resourceType": "Observation",
        "id": "synthetic-cholesterol",
        "status": "final",
        "code": {"coding": [{
            "system": "http://loinc.org",
            "code": "2093-3",
            "display": "Cholesterol [Mass/volume] in Serum or Plasma"
        }]},
        "subject": {"reference": "Patient/synthetic-patient"},
        "valueQuantity": {
            "value": 182,
            "unit": "mg/dL",
            "system": "http://unitsofmeasure.org",
            "code": "mg/dL"
        }
    });
    (
        composition,
        vec![
            (String::from("DiagnosticReport/synthetic-report"), report),
            (String::from("Observation/synthetic-cholesterol"), result),
        ],
    )
}

/// Runs the synthetic document into openEHR and back, returning the
/// Composition and the resources the run out of openEHR created.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn round_trip() -> Result<(serde_json::Value, Vec<serde_json::Value>), Box<dyn Error>> {
    round_trip_of(document(), &laws::defaults())
}

/// Runs a document, its Composition and the resources it references, into
/// openEHR under `defaults` and back, as [`round_trip`] does.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn round_trip_of(
    (composition, referenced): (serde_json::Value, Vec<(String, serde_json::Value)>),
    defaults: &Defaults,
) -> Result<(serde_json::Value, Vec<serde_json::Value>), Box<dyn Error>> {
    let (program, index) = program()?;
    let bundle = BundleReferences::new(
        referenced
            .into_iter()
            .map(|(reference, resource)| (Some(reference), Value::from_serde_json(resource)))
            .collect(),
        &NoReferences,
    );
    let into = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &Value::from_serde_json(composition),
        &Seams::default()
            .with_functions(&Library)
            .with_references(&bundle),
        defaults,
        &CallContext::new(),
    )?;
    let back = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        into.value(),
        &Seams::default().with_functions(&Library),
        &CallContext::new(),
    )?;
    let created = back
        .created()
        .iter()
        .map(|created| created.to_serde_json(&mut fhir_types::codec::Path::root("Resource")))
        .collect::<Result<Vec<_>, _>>()?;
    let composition = back
        .value()
        .to_serde_json(&mut fhir_types::codec::Path::root("Composition"))?;
    Ok((composition, created))
}

/// The resources of `kind` among `created`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn of_kind<'a>(created: &'a [serde_json::Value], kind: &str) -> Vec<&'a serde_json::Value> {
    created
        .iter()
        .filter(|resource| {
            resource
                .get("resourceType")
                .and_then(serde_json::Value::as_str)
                == Some(kind)
        })
        .collect()
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_profile_elements_of_the_document_composition_survive_the_round_trip()
-> Result<(), Box<dyn Error>> {
    let (input, _) = document();
    let (output, created) = round_trip()?;
    assert_eq!(
        output
            .pointer("/meta/profile/0")
            .and_then(serde_json::Value::as_str),
        Some(COMPOSITION_EU_LAB),
        "the composition names its profile: {output}"
    );
    for pointer in [
        "/identifier/value",
        "/status",
        "/type/coding/0",
        "/date",
        "/author/0/display",
        "/title",
        "/section/0/code/coding/0",
    ] {
        assert_eq!(
            output.pointer(pointer),
            input.pointer(pointer),
            "{pointer}: {output}"
        );
    }
    let reports = of_kind(&created, "DiagnosticReport");
    let [report] = reports.as_slice() else {
        return Err(format!("the run created {} reports, not one", reports.len()).into());
    };
    assert_eq!(
        output
            .pointer("/section/0/entry/0/reference")
            .and_then(serde_json::Value::as_str),
        report
            .get("id")
            .and_then(serde_json::Value::as_str)
            .map(|id| format!("DiagnosticReport/{id}"))
            .as_deref(),
        "the section references the report it created: {output}"
    );
    Ok(())
}

/// The report the section references reads its identifier and status out of
/// openEHR from the nodes the document's Composition writes going in, and still
/// names the order it answers.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_report_of_the_document_carries_the_report_status_and_identifier()
-> Result<(), Box<dyn Error>> {
    let (_, referenced) = document();
    let input = referenced
        .into_iter()
        .find(|(reference, _)| reference.starts_with("DiagnosticReport/"))
        .map(|(_, report)| report)
        .ok_or("the document carries no report")?;
    let (_, created) = round_trip()?;
    let reports = of_kind(&created, "DiagnosticReport");
    let [report] = reports.as_slice() else {
        return Err(format!("the run created {} reports, not one", reports.len()).into());
    };
    assert_eq!(
        report
            .pointer("/meta/profile/0")
            .and_then(serde_json::Value::as_str),
        Some(DIAGNOSTIC_REPORT_EU_LAB),
        "the report names its profile: {report}"
    );
    for pointer in [
        "/identifier/0/value",
        "/basedOn",
        "/status",
        "/code/coding/0",
        "/effectiveDateTime",
        "/conclusion",
    ] {
        assert_eq!(
            report.pointer(pointer),
            input.pointer(pointer),
            "{pointer}: {report}"
        );
    }
    assert_eq!(of_kind(&created, "Observation").len(), 1, "one result");
    Ok(())
}

/// Two reports of two laboratories in one section: the results, the time and
/// the conclusion of each stand in an event of its own, so none is refused.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn two_reports_of_one_section_are_each_an_event_of_their_own() -> Result<(), Box<dyn Error>> {
    let (mut composition, _) = document();
    let mut referenced = Vec::new();
    let mut entries = Vec::new();
    let reports = [
        ("first", "2026-03-02T08:15:00+01:00", "2093-3", 182),
        ("second", "2026-03-01T14:45:00+01:00", "2571-8", 95),
    ];
    for (name, time, code, value) in reports {
        let report = format!("DiagnosticReport/{name}");
        let result = format!("Observation/{name}");
        entries.push(serde_json::json!({ "reference": report }));
        referenced.push((
            Some(report),
            Value::from_serde_json(serde_json::json!({
                "resourceType": "DiagnosticReport",
                "id": name,
                "status": "final",
                "code": {"coding": [{"system": "http://loinc.org", "code": "24331-1",
                    "display": "Lipid panel - Serum or Plasma"}]},
                "effectiveDateTime": time,
                "performer": [{"display": format!("Synthetic laboratory, the {name}")}],
                "result": [{"reference": result}],
                "conclusion": format!("The {name} synthetic conclusion.")
            })),
        ));
        referenced.push((
            Some(result),
            Value::from_serde_json(serde_json::json!({
                "resourceType": "Observation",
                "id": name,
                "status": "final",
                "code": {"coding": [{"system": "http://loinc.org", "code": code,
                    "display": format!("The {name} synthetic result")}]},
                "valueQuantity": {"value": value, "unit": "mg/dL",
                    "system": "http://unitsofmeasure.org", "code": "mg/dL"}
            })),
        ));
    }
    *composition
        .pointer_mut("/section/0/entry")
        .ok_or("the section has entries")? = serde_json::Value::Array(entries);
    let (program, index) = program()?;
    let into = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &Value::from_serde_json(composition),
        &Seams::default()
            .with_functions(&Library)
            .with_references(&BundleReferences::new(referenced, &NoReferences)),
        &laws::defaults(),
        &CallContext::new(),
    )?;
    assert!(into.displaced().is_empty(), "{:?}", into.displaced());
    let stored = into.value().document();
    // Nothing in the record says which of the two is a report, and no release is to be named.
    assert_eq!(Some(Unnamed::Every), unnamed_events(stored));
    let events: Vec<String> = stored
        .get("content")
        .and_then(serde_json::Value::as_array)
        .ok_or("the composition has content")?
        .iter()
        .filter_map(|entry| entry.pointer("/data/events")?.as_array())
        .flatten()
        .map(ToString::to_string)
        .collect();
    for (name, time, code, _) in reports {
        let conclusion = format!("The {name} synthetic conclusion.");
        let own: Vec<&String> = events
            .iter()
            .filter(|event| event.contains(&conclusion))
            .collect();
        let [event] = own.as_slice() else {
            return Err(format!("{} events hold {conclusion}: {stored}", own.len()).into());
        };
        for (other, other_time, other_code, _) in reports {
            let same = other == name;
            assert_eq!(same, event.contains(other_time), "{name}, {time}: {event}");
            assert_eq!(same, event.contains(other_code), "{name}, {code}: {event}");
        }
    }
    Ok(())
}

/// R4 has `Composition.author` 1..*, so a report for which nobody states one
/// says that it is unknown, and never names who sent it (#3363).
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_report_without_an_author_says_that_it_is_unknown() -> Result<(), Box<dyn Error>> {
    let defaults = laws::defaults()
        .with_origin(Origin::new("ferrobridge.test"))
        .with_composer("synthetic-machine-client");
    let (stated, _) = round_trip_of(document(), &defaults)?;
    assert_eq!("Synthetic Laboratory", stated["author"][0]["display"]);
    let (mut composition, referenced) = document();
    composition
        .as_object_mut()
        .ok_or("the composition")?
        .remove("author");
    let (read, _) = round_trip_of((composition, referenced), &defaults)?;
    assert_eq!(
        serde_json::json!([{"extension": [{
            "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode": "unknown"
        }]}]),
        read["author"],
        "{read}"
    );
    Ok(())
}

/// Returns the status of the document `Composition` whose report has `status` in
/// the record, `None` when the run gives it none or refuses it.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn document_status(status: &str) -> Result<Option<String>, Box<dyn Error>> {
    let (composition, referenced) = document();
    let (program, index) = program()?;
    let bundle = BundleReferences::new(
        referenced
            .into_iter()
            .map(|(reference, resource)| (Some(reference), Value::from_serde_json(resource)))
            .collect(),
        &NoReferences,
    );
    let into = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &Value::from_serde_json(composition),
        &Seams::default()
            .with_functions(&Library)
            .with_references(&bundle),
        &laws::defaults(),
        &CallContext::new(),
    )?;
    let held = into.value();
    let mut restated = held.value().clone();
    let code = restated
        .pointer_mut("/context/other_context/items")
        .and_then(serde_json::Value::as_array_mut)
        .into_iter()
        .flatten()
        .find(|item| item["archetype_node_id"] == "at0005")
        .and_then(|item| item.pointer_mut("/value/defining_code/code_string"))
        .ok_or("the record holds the report's status")?;
    *code = status.into();
    let restated = CanonicalComposition::new(restated, held.template_id(), held.generation());
    let back = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &restated,
        &Seams::default().with_functions(&Library),
        &CallContext::new(),
    );
    let Ok(back) = back else {
        return Ok(None);
    };
    let composition = back
        .value()
        .to_serde_json(&mut fhir_types::codec::Path::root("Composition"))?;
    Ok(composition
        .get("status")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned))
}

// NOTE: R4 diagnostic-report-status has `corrected` and `appended` as kinds of `amended` and
// `preliminary` as a kind of `partial`; composition-status has the wider code of each.
#[test]
fn a_report_status_a_document_lacks_goes_out_as_the_wider_one() -> Result<(), Box<dyn Error>> {
    for (report, document) in [
        ("final", "final"),
        ("preliminary", "preliminary"),
        ("partial", "preliminary"),
        ("amended", "amended"),
        ("corrected", "amended"),
        ("appended", "amended"),
        ("entered-in-error", "entered-in-error"),
    ] {
        assert_eq!(
            Some(document),
            document_status(report)?.as_deref(),
            "{report}"
        );
    }
    Ok(())
}

#[test]
fn a_report_status_no_document_can_have_is_never_sent_as_another() -> Result<(), Box<dyn Error>> {
    for report in ["registered", "cancelled", "unknown"] {
        assert_eq!(None, document_status(report)?, "{report}");
    }
    Ok(())
}

/// The run into openEHR of the synthetic document by `authors`, whose Bundle
/// holds `members` too, each under its `fullUrl`, as the server at [`BASE`]
/// runs it.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn authored(
    authors: &[serde_json::Value],
    members: Vec<(&str, serde_json::Value)>,
) -> Result<Outcome<CanonicalComposition>, Box<dyn Error>> {
    let (mut composition, mut referenced) = document();
    composition
        .as_object_mut()
        .ok_or("the composition")?
        .insert(String::from("author"), authors.into());
    referenced.extend(
        members
            .into_iter()
            .map(|(url, resource)| (String::from(url), resource)),
    );
    let bundle = BundleReferences::new(
        referenced
            .into_iter()
            .map(|(reference, resource)| (Some(reference), Value::from_serde_json(resource)))
            .collect(),
        &NoReferences,
    );
    let demographics = IssuerDemographics::new(BASE)?;
    let (program, index) = program()?;
    Ok(to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &Value::from_serde_json(composition),
        &Seams::default()
            .with_functions(&Library)
            .with_references(&bundle)
            .with_demographics(&demographics),
        &laws::defaults(),
        &CallContext::new(),
    )?)
}

/// The doctor and the laboratory a document by [`DOCTOR`] and [`LABORATORY`]
/// holds.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn both() -> Vec<(&'static str, serde_json::Value)> {
    vec![
        (
            DOCTOR,
            serde_json::json!({ "resourceType": "Practitioner", "id": "doctor" }),
        ),
        (
            LABORATORY,
            serde_json::json!({ "resourceType": "Organization", "id": "laboratory" }),
        ),
    ]
}

/// The FHIR server base the bridge mints demographic identities under.
const BASE: &str = "https://bridge.example/fhir";

/// The `fullUrl` of the synthetic doctor.
const DOCTOR: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000a291";

/// The `fullUrl` of the role the synthetic doctor has.
const ROLE: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000a293";

/// The `fullUrl` of the synthetic laboratory.
const LABORATORY: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000a292";

/// `COMPOSITION.composer` is one party, so of a person and an organisation the
/// person is it, whichever is sent first and however it is addressed, and the
/// organisation is named as not stored (#3291).
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn of_a_person_and_an_organisation_the_person_is_the_composer() -> Result<(), Box<dyn Error>> {
    let author = |reference: &str, display: &str| serde_json::json!({ "reference": reference, "display": display });
    for (doctor, laboratory) in [
        (DOCTOR, LABORATORY),
        ("Practitioner/doctor", "Organization/laboratory"),
    ] {
        let doctor = author(doctor, "Synthetic Doctor");
        let laboratory = author(laboratory, "Synthetic Laboratory");
        for (authors, named) in [
            (
                [doctor.clone(), laboratory.clone()],
                "Composition.author[1]",
            ),
            ([laboratory, doctor], "Composition.author[0]"),
        ] {
            let stored = authored(&authors, both())?;
            assert!(stored.displaced().is_empty(), "{:?}", stored.displaced());
            assert_eq!(
                stored
                    .value()
                    .document()
                    .pointer("/composer/name")
                    .and_then(serde_json::Value::as_str),
                Some("Synthetic Doctor"),
                "{authors:?}"
            );
            let left: Vec<&str> = stored
                .warnings()
                .iter()
                .filter(|warning| *warning.loss() == Loss::NotStored)
                .filter_map(|warning| warning.location().fhir())
                .collect();
            assert_eq!(left, [named], "{authors:?}");
        }
    }
    Ok(())
}

/// Nothing says which of two persons is the one responsible for the content, so
/// the one that lost its place is named and the caller refuses the document.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn of_two_persons_none_is_chosen_as_the_composer() -> Result<(), Box<dyn Error>> {
    let stored = authored(
        &[
            serde_json::json!({ "reference": DOCTOR, "display": "Synthetic Doctor" }),
            serde_json::json!({ "reference": "Practitioner/second", "display": "Synthetic Second" }),
        ],
        both(),
    )?;
    let lost: Vec<&str> = stored
        .displaced()
        .iter()
        .filter_map(|arrival| arrival.location().fhir())
        .collect();
    assert!(
        lost.iter()
            .any(|path| path.starts_with("Composition.author")),
        "{lost:?}"
    );
    Ok(())
}

/// The published documents name their author by the `urn:uuid` of a
/// `PractitionerRole`, with no `display`, and the role refers to the person.
/// The record holds what the person's resource states, and no address of a
/// server the document never named.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_author_the_bundle_holds_is_the_composer_by_name_and_identifier() -> Result<(), Box<dyn Error>>
{
    let identifier = serde_json::json!({ "system": "urn:oid:2.999.4.7", "value": "SYN-7" });
    let person = serde_json::json!({
        "resourceType": "Practitioner",
        "identifier": [identifier],
        "name": [{ "prefix": ["Dr"], "given": ["Dana"], "family": "Synthetic" }]
    });
    let role = serde_json::json!({
        "resourceType": "PractitionerRole",
        "practitioner": { "reference": DOCTOR }
    });
    for author in [DOCTOR, ROLE] {
        let stored = authored(
            &[serde_json::json!({ "reference": author })],
            vec![(DOCTOR, person.clone()), (ROLE, role.clone())],
        )?;
        let composer = stored
            .value()
            .document()
            .pointer("/composer")
            .cloned()
            .ok_or("the composer")?;
        assert_eq!(composer["name"], "Dr Dana Synthetic", "{author}");
        assert_eq!(composer["identifiers"][0]["id"], "SYN-7", "{composer}");
        assert!(composer.get("external_ref").is_none(), "{composer}");

        let (program, index) = program()?;
        let back = to_fhir(
            &program,
            &SCHEMAS,
            &index,
            stored.value(),
            &Seams::default().with_functions(&Library),
            &CallContext::new(),
        )?
        .value()
        .to_serde_json(&mut fhir_types::codec::Path::root("Composition"))?;
        assert_eq!(
            back["author"],
            serde_json::json!([{ "identifier": identifier, "display": "Dr Dana Synthetic" }]),
            "{author}"
        );
    }
    Ok(())
}

/// The record holds the name and one identifier of an author, and the answer
/// names what else the document says of who wrote it.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn what_the_record_leaves_out_of_an_author_is_named_once() -> Result<(), Box<dyn Error>> {
    let person = serde_json::json!({
        "resourceType": "Practitioner",
        "identifier": [
            { "system": "urn:oid:2.999.4.7", "value": "SYN-7" },
            { "system": "urn:oid:2.999.4.8", "value": "SYN-7" }
        ],
        "name": [{ "prefix": ["Dr"], "given": ["Dana"], "family": "Synthetic" }]
    });
    let role = serde_json::json!({
        "resourceType": "PractitionerRole",
        "practitioner": { "reference": DOCTOR },
        "code": [{ "text": "Cardiologist" }],
        "organization": { "display": "Synthetic Hospital" }
    });
    let stored = authored(
        &[serde_json::json!({ "reference": ROLE })],
        vec![(DOCTOR, person), (ROLE, role)],
    )?;
    let told: Vec<(Option<&str>, &[String])> = stored
        .warnings()
        .iter()
        .filter_map(|warning| match *warning.loss() {
            Loss::PartyParts { ref parts } => Some((warning.location().fhir(), parts.as_slice())),
            _ => None,
        })
        .collect();
    let left = [
        "Practitioner.identifier[1]",
        "PractitionerRole.code",
        "PractitionerRole.organization",
    ]
    .map(String::from);
    assert_eq!(told, [(Some("Composition.author[0]"), left.as_slice())]);
    Ok(())
}

/// An author of whom the document says nothing is refused by the reference, and
/// nobody else is named as the author.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_author_the_bundle_says_nothing_of_refuses_the_document() {
    let author = [serde_json::json!({ "reference": DOCTOR })];
    for members in [both(), Vec::new()] {
        let refused = authored(&author, members)
            .map(|_| ())
            .map_err(|error| error.downcast::<EngineError>().map(|error| *error));
        assert!(
            matches!(
                refused,
                Err(Ok(EngineError::Demographics { ref source, .. }))
                    if matches!(**source, DemographicsError::Unresolvable { .. })
            ),
            "{refused:?}"
        );
    }
}
