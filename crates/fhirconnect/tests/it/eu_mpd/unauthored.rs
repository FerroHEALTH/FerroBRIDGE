// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A prescription and a dispense for which nobody states an author: the record
//! needs a composer (RM EHR IM, `COMPOSITION.composer`), and no answer gives the
//! one that was filled in as who asked for the medicine or handed it over
//! (#3363).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use core::error::Error;

use fhir_types::codec::Path;
use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::origin::ItemId;
use fhirconnect::engine::origin::Origin;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::seam::BundleReferences;
use fhirconnect::engine::seam::NoReferences;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_openehr;
use fhirconnect::operations::issues::of_warning;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::template::Generation;
use serde_json::json;

use super::DISPENSE;
use super::REQUEST;
use super::dispense;
use super::medication;
use super::program;
use super::request;
use crate::laws;

/// The defaults of a run that records where the content came from.
fn defaults() -> Defaults {
    laws::defaults()
        .with_origin(Origin::new("ferrobridge.test"))
        .with_composer("FerroBRIDGE")
}

/// The defaults of a run whose caller stands as the composer.
fn sent_by(name: &str) -> Defaults {
    defaults()
        .with_composer(name)
        .with_composer_identifiers(vec![ItemId {
            id: String::from(name),
            kind: String::from("Practitioner"),
            issuer: Some(String::from("https://auth.example.org")),
        }])
}

/// Returns `resource` without its member `name`.
fn without(mut resource: serde_json::Value, name: &str) -> serde_json::Value {
    if let Some(members) = resource.as_object_mut() {
        members.remove(name);
    }
    resource
}

/// The composition `sent` becomes under `context` and `defaults`.
fn stored(
    context: &str,
    sent: serde_json::Value,
    defaults: &Defaults,
) -> Result<serde_json::Value, Box<dyn Error>> {
    Ok(run(context, sent, defaults)?.into_value().into_value())
}

/// The run of `sent` into openEHR under `context` and `defaults`.
fn run(
    context: &str,
    sent: serde_json::Value,
    defaults: &Defaults,
) -> Result<Outcome<CanonicalComposition>, Box<dyn Error>> {
    let (program, index) = program(context)?;
    let references = BundleReferences::new(
        vec![(
            Some(String::from("Medication/synthetic-product")),
            Value::from_serde_json(medication()),
        )],
        &NoReferences,
    );
    Ok(to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &Value::from_serde_json(sent),
        &Seams::default()
            .with_functions(&Library)
            .with_references(&references),
        defaults,
        &CallContext::new(),
    )?)
}

/// What the sender of `sent` is told of an author nobody stated.
fn told(context: &str, sent: serde_json::Value) -> Result<Vec<String>, Box<dyn Error>> {
    let outcome = run(context, sent, &sent_by("Practitioner/pr-1"))?;
    Ok(outcome
        .warnings()
        .iter()
        .filter_map(|warning| of_warning(warning).details?.text?.value)
        .filter(|text| text.contains("/composer"))
        .collect())
}

#[test]
fn a_sender_who_states_no_author_is_told_which_element_names_one() -> Result<(), Box<dyn Error>> {
    let mut absent = request();
    absent["requester"] = unknown();
    for (context, sent, element) in [
        (
            REQUEST,
            without(request(), "requester"),
            "MedicationRequest.requester",
        ),
        (REQUEST, absent, "MedicationRequest.requester"),
        (
            DISPENSE,
            without(dispense(), "performer"),
            "MedicationDispense.performer.actor",
        ),
    ] {
        assert_eq!(
            vec![format!(
                "the engine filled /composer because nobody stated {element}, which the resource can name"
            )],
            told(context, sent)?
        );
    }
    for (context, sent) in [(REQUEST, request()), (DISPENSE, dispense())] {
        assert_eq!(Vec::<String>::new(), told(context, sent)?);
    }
    Ok(())
}

/// The resource `composition` reads back as under `context`.
fn read(
    context: &str,
    composition: serde_json::Value,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let (program, index) = program(context)?;
    let composition = CanonicalComposition::new(composition, index.template_id(), Generation::Adl2);
    let back = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default().with_functions(&Library),
        &CallContext::new(),
    )?;
    Ok(back.value().to_serde_json(&mut Path::root("Resource"))?)
}

/// A requester nobody stated.
fn unknown() -> serde_json::Value {
    json!({"extension": [{
        "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
        "valueCode": "unknown"
    }]})
}

#[test]
fn a_prescription_without_a_requester_names_nobody() -> Result<(), Box<dyn Error>> {
    // MedicationRequest-eu-mpd has `requester` 1..1, so the answer says that it is unknown.
    for (defaults, composer) in [
        (defaults(), "FerroBRIDGE"),
        (sent_by("Practitioner/pr-1"), "Practitioner/pr-1"),
    ] {
        let composition = stored(REQUEST, without(request(), "requester"), &defaults)?;
        assert_eq!(composer, composition["composer"]["name"]);
        let read = read(REQUEST, composition)?;
        assert_eq!(unknown(), read["requester"], "{read}");
        assert!(!read.to_string().contains(composer), "{read}");
    }
    Ok(())
}

#[test]
fn a_prescription_without_a_requester_can_be_sent_back_as_it_was_read() -> Result<(), Box<dyn Error>>
{
    let mut sent = request();
    sent["requester"] = unknown();
    let composition = stored(REQUEST, sent, &defaults())?;
    assert_eq!("FerroBRIDGE", composition["composer"]["name"]);
    assert_eq!(unknown(), read(REQUEST, composition)?["requester"]);
    Ok(())
}

#[test]
fn a_stated_requester_is_read_back_whoever_sent_it() -> Result<(), Box<dyn Error>> {
    let composition = stored(REQUEST, request(), &sent_by("Practitioner/pr-1"))?;
    assert!(
        !composition["feeder_audit"]
            .to_string()
            .contains("/composer"),
        "nothing says that the requester was filled in"
    );
    let read = read(REQUEST, composition)?;
    assert_eq!(request()["requester"], read["requester"], "{read}");
    Ok(())
}

#[test]
fn a_clinician_the_message_names_is_the_requester() -> Result<(), Box<dyn Error>> {
    let named = sent_by("Dana Doctor").with_stated_composer();
    let composition = stored(REQUEST, without(request(), "requester"), &named)?;
    let read = read(REQUEST, composition)?;
    assert_eq!("Dana Doctor", read["requester"]["display"], "{read}");
    Ok(())
}

#[test]
fn a_requester_corrected_in_the_record_is_read_back() -> Result<(), Box<dyn Error>> {
    let sent = without(request(), "requester");
    let mut composition = stored(REQUEST, sent, &sent_by("Practitioner/pr-1"))?;
    composition["composer"]["name"] = json!("Dr. Invented");
    let read = read(REQUEST, composition)?;
    assert_eq!("Dr. Invented", read["requester"]["display"], "{read}");
    Ok(())
}

#[test]
fn a_composer_an_earlier_release_lists_is_no_requester() -> Result<(), Box<dyn Error>> {
    let sent = without(request(), "requester");
    let mut composition = stored(REQUEST, sent, &sent_by("Practitioner/pr-1"))?;
    let audit = composition["feeder_audit"]["feeder_system_audit"]
        .as_object_mut()
        .ok_or("the audit")?;
    audit.remove("time");
    audit.remove("other_details");
    let read = read(REQUEST, composition)?;
    assert_eq!(unknown(), read["requester"], "{read}");
    Ok(())
}

#[test]
fn a_dispense_without_a_performer_names_nobody() -> Result<(), Box<dyn Error>> {
    // MedicationDispense-eu-mpd has `performer` 0..*, so the answer leaves it out.
    let sent = without(dispense(), "performer");
    let composition = stored(DISPENSE, sent, &sent_by("Practitioner/pr-1"))?;
    assert_eq!("Practitioner/pr-1", composition["composer"]["name"]);
    let read = read(DISPENSE, composition)?;
    assert_eq!(None, read.get("performer"), "{read}");
    Ok(())
}
