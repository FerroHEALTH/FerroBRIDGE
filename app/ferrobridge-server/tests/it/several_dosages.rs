// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two dosages of one medicine through each shipped set whose order has one
//! place for them: a route of one never stands beside the words of the other.
//!
//! The route is an `ELEMENT` of its own per dosage (`items[at0091]` of
//! `medication_order.v3` occurs 0..*), so it does not say which dosage it is of.
//! An order in words names each route in them, and one in structure is refused
//! (no specification governs either: our own design).

#![expect(clippy::disallowed_types, reason = "the tests' fixtures are JSON")]

use std::error::Error;

use fhir_types::codec::Json as _;
use fhir_types::codec::Path;
use fhir_types::codec::Value;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::seam::BundleReferences;
use fhirconnect::engine::seam::NoReferences;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::functions::MappingCodeError;
use fhirconnect::engine::traverse::to_openehr;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::programs::ProgramSet;
use fhirconnect::operations::run::Settings;
use serde_json::json;

use crate::one_place::shipped_but;

/// The instant every run is stamped with.
const NOW: &str = "2026-10-01T09:00:00Z";

/// The literal reference a section names the medicine by.
const MEDICINE: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-0000000033a1";

/// A context whose order holds several dosages in one place.
struct Case {
    /// The context.
    context: &'static str,
    /// The type that carries the dosages, and the element that holds them.
    carried: (&'static str, &'static str),
    /// The LOINC code of the document section that lists the medicine, `None`
    /// where the context maps the medicine itself.
    section: Option<&'static str>,
    /// Whether the words of every dosage become one text, which names their
    /// routes where they differ.
    joined: bool,
}

/// Every such context that writes. The patient summary holds the same order and only
/// reads it ([`SUMMARY`]).
const CASES: [Case; 3] = [
    Case {
        context: "ferrobridge_ehds_medication_use.context",
        carried: ("MedicationStatement", "dosage"),
        section: None,
        joined: true,
    },
    Case {
        context: "ferrobridge_eu_hdr.context",
        carried: ("MedicationRequest", "dosageInstruction"),
        section: Some("75311-1"),
        joined: true,
    },
    Case {
        context: "ferrobridge_eu_mpd_request.context",
        carried: ("MedicationRequest", "dosageInstruction"),
        section: None,
        joined: false,
    },
];

/// The context of a patient summary, which writes nothing into openEHR.
const SUMMARY: &str = "ferrobridge_eu_eps.context";

/// The paths of what another value took the place of, and the composition.
type Stored = (Vec<String>, String);

/// Runs a synthetic medicine with `dosages` through the context of `case`, and
/// returns the paths of what another value took the place of, and the
/// composition.
fn run(
    programs: &ProgramSet,
    case: &Case,
    dosages: [&serde_json::Value; 2],
) -> Result<Result<Stored, EngineError>, Box<dyn Error>> {
    let (kind, element) = case.carried;
    let mut medicine = json!({
        "resourceType": kind,
        "status": "active",
        "medicationCodeableConcept": { "text": "Synthetic medicine" },
        "subject": { "reference": "Patient/synthetic-patient" }
    });
    medicine[element] = json!(dosages);
    if kind == "MedicationRequest" {
        medicine["intent"] = json!("order");
        medicine["authoredOn"] = json!(NOW);
    }
    let document = case.section.map_or_else(
        || medicine.clone(),
        |code| {
            json!({
                "resourceType": "Composition",
                "status": "final",
                "date": NOW,
                "section": [{
                    "code": { "coding": [{ "system": "http://loinc.org", "code": code }] },
                    "entry": [{ "reference": MEDICINE }]
                }]
            })
        },
    );
    let program = programs
        .programs()
        .iter()
        .find(|program| program.context().as_str() == case.context)
        .ok_or_else(|| format!("{} is shipped", case.context))?;
    let index = programs
        .template(program.template().id())
        .ok_or("the template of the context is loaded")?;
    let bundle = BundleReferences::new(
        vec![(
            Some(String::from(MEDICINE)),
            Value::from_serde_json(medicine),
        )],
        &NoReferences,
    );
    Ok(to_openehr(
        program,
        &SCHEMAS,
        index,
        &Value::from_serde_json(document),
        &Seams::default()
            .with_functions(&Library)
            .with_references(&bundle),
        &Defaults::at(NOW)
            .with_composer("FerroBRIDGE")
            .with_language("en")
            .with_territory("NL"),
        &CallContext::new(),
    )
    .map(|built| {
        let displaced = built
            .displaced()
            .iter()
            .filter_map(|lost| lost.location().fhir().map(String::from))
            .collect();
        (displaced, built.value().value().to_string())
    }))
}

/// Whether `ran` was refused because two dosages state what one place of the
/// order holds for both.
fn shared<T>(ran: &Result<T, EngineError>) -> bool {
    matches!(
        ran,
        Err(EngineError::MappingCode { source, .. })
            if matches!(**source, MappingCodeError::Shared { .. })
    )
}

#[tokio::test]
async fn a_route_of_one_dosage_never_stands_beside_the_words_of_another()
-> Result<(), Box<dyn Error>> {
    let programs = shipped_but("laboratory").await?;
    let route = json!({ "route": { "text": "Oral" } });
    let oral = json!({ "text": "1 tablet", "route": { "text": "Oral" } });
    let words = json!({ "text": "Apply at night" });
    for case in &CASES {
        let first = if case.joined { &oral } else { &route };
        for dosages in [[first, &words], [&words, first]] {
            let ran = run(&programs, case, dosages)?;
            if case.joined {
                let (displaced, record) = ran?;
                assert!(displaced.is_empty(), "{}: {displaced:?}", case.context);
                assert!(
                    record.contains("1 tablet, route: Oral")
                        && record.contains("Apply at night, route not stated")
                        && !record.contains("\"at0091\""),
                    "{}: {record}",
                    case.context
                );
                continue;
            }
            assert!(shared(&ran), "{}, {dosages:?}: {ran:?}", case.context);
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_tablet_by_mouth_and_an_ointment_at_night_never_share_a_route()
-> Result<(), Box<dyn Error>> {
    let programs = shipped_but("laboratory").await?;
    let oral = json!({ "text": "1 tablet", "route": { "text": "Oral" } });
    let bare = json!({ "text": "Apply at night" });
    for case in &CASES {
        for dosages in [[&oral, &bare], [&bare, &oral]] {
            // The words name each route, or the order is refused.
            let ran = run(&programs, case, dosages)?;
            let apart = match ran {
                Ok((ref displaced, ref record)) => {
                    case.joined && displaced.is_empty() && !record.contains("\"at0091\"")
                }
                Err(_) => !case.joined && shared(&ran),
            };
            assert!(apart, "{}, {dosages:?}: {ran:?}", case.context);
        }
    }
    Ok(())
}

#[tokio::test]
async fn dosages_that_agree_on_the_route_are_no_mixture() -> Result<(), Box<dyn Error>> {
    let programs = shipped_but("laboratory").await?;
    let step = json!({ "text": "One tablet a day", "route": { "text": "Oral" } });
    for case in &CASES {
        let ran = run(&programs, case, [&step, &step])?;
        assert!(
            ran.as_ref()
                .is_ok_and(|(displaced, _)| displaced.is_empty()),
            "{}: {ran:?}",
            case.context
        );
    }
    Ok(())
}

#[tokio::test]
async fn the_dosages_of_a_received_summary_are_refused_and_never_stored()
-> Result<(), Box<dyn Error>> {
    // A run below this refusal builds a composition with neither dosage and names no loss.
    let programs = shipped_but("laboratory").await?;
    let oral = json!({ "text": "1 tablet", "route": { "text": "Oral" } });
    let bare = json!({ "text": "Apply at night" });
    for dosages in [[&oral, &bare], [&bare, &oral]] {
        let document = json!({
            "resourceType": "Bundle",
            "type": "document",
            "entry": [
                {
                    "fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-0000000033a0",
                    "resource": {
                        "resourceType": "Composition",
                        "meta": { "profile": [
                            "http://hl7.eu/fhir/eps/StructureDefinition/composition-eu-eps"
                        ] },
                        "status": "final",
                        "type": { "coding": [{ "system": "http://loinc.org", "code": "60591-5" }] },
                        "date": NOW,
                        "author": [{ "display": "A synthetic author" }],
                        "title": "Patient Summary",
                        "section": [{
                            "code": { "coding": [{
                                "system": "http://loinc.org", "code": "10160-0"
                            }] },
                            "entry": [{ "reference": MEDICINE }]
                        }]
                    }
                },
                {
                    "fullUrl": MEDICINE,
                    "resource": {
                        "resourceType": "MedicationStatement",
                        "status": "active",
                        "medicationCodeableConcept": { "text": "Synthetic medicine" },
                        "subject": { "reference": "Patient/synthetic-patient" },
                        "dosage": dosages
                    }
                }
            ]
        });
        let bundle = Bundle::from_json(
            Value::from_serde_json(document)
                .as_object()
                .ok_or("a Bundle is an object")?,
            &mut Path::root("Bundle"),
        )?;
        let refused = fhirconnect::operations::run::to_openehr(
            &programs,
            &SCHEMAS,
            &Seams::default().with_functions(&Library),
            &Settings::new("Device/synthetic", NOW),
            &ToOpenehrRequest::new(bundle).with_focus(0),
        );
        let Err(OperationError::ReadOnly { context, .. }) = refused else {
            return Err(format!("{dosages:?}: {refused:?}").into());
        };
        assert_eq!(SUMMARY, context);
    }
    Ok(())
}
