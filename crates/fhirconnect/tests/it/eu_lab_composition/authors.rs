// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The persons who wrote one laboratory document together: one is the composer of the
//! composition, and the others take part in its context.

use core::error::Error;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::demographics::IssuerDemographics;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::origin::Origin;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::seam::BundleReferences;
use fhirconnect::engine::seam::NoReferences;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_openehr;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::CanonicalDocument as _;

use super::{BASE, DOCTOR, attested, authored, both, document, program};
use crate::laws;

/// The document of `stored`, as its Composition reads back.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn read_back(stored: &Outcome<CanonicalComposition>) -> Result<serde_json::Value, Box<dyn Error>> {
    out(stored.value())
}

/// The Composition the record `held` goes out as.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn out(held: &CanonicalComposition) -> Result<serde_json::Value, Box<dyn Error>> {
    let demographics = IssuerDemographics::new(BASE)?;
    let (program, index) = program()?;
    Ok(to_fhir(
        &program,
        &SCHEMAS,
        &index,
        held,
        &Seams::default()
            .with_functions(&Library)
            .with_demographics(&demographics),
        &CallContext::new(),
    )?
    .value()
    .to_serde_json(&mut fhir_types::codec::Path::root("Composition"))?)
}

/// The names of the authors of `composition`, in its order.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn names(composition: &serde_json::Value) -> Vec<&str> {
    composition["author"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|author| author["display"].as_str())
        .collect()
}

/// `COMPOSITION.composer` is one party and `EVENT_CONTEXT.participations` holds the
/// other persons (openEHR RM 1.1.0 ehr), so each of three persons is stored, the
/// answer names each who is not the composer, and the document reads back with the
/// same authors, again and again (#3291).
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn of_several_persons_one_is_the_composer_and_the_others_take_part() -> Result<(), Box<dyn Error>> {
    let person = |id: &str, name: &str| serde_json::json!({ "reference": format!("Practitioner/{id}"), "display": name });
    let authors = [
        person("doctor", "Synthetic Doctor"),
        person("second", "Synthetic Second"),
        person("third", "Synthetic Third"),
    ];
    let stored = authored(&authors, both())?;
    assert!(stored.displaced().is_empty(), "{:?}", stored.displaced());
    let told: Vec<(&Loss, Option<&str>)> = stored
        .warnings()
        .iter()
        .filter(|warning| {
            matches!(
                *warning.loss(),
                Loss::FurtherAuthor | Loss::NotStored | Loss::LastOfMany { .. }
            )
        })
        .map(|warning| (warning.loss(), warning.location().fhir()))
        .collect();
    assert_eq!(
        told,
        [
            (&Loss::FurtherAuthor, Some("Composition.author[1]")),
            (&Loss::FurtherAuthor, Some("Composition.author[2]")),
        ]
    );
    let document = stored.value().document();
    assert_eq!(document["composer"]["name"], "Synthetic Doctor");
    let taking_part = document["context"]["participations"]
        .as_array()
        .ok_or("the participations")?;
    let others: Vec<(Option<&str>, Option<&str>)> = taking_part
        .iter()
        .map(|one| {
            (
                one["function"]["value"].as_str(),
                one["performer"]["name"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        others,
        [
            (Some("author"), Some("Synthetic Second")),
            (Some("author"), Some("Synthetic Third")),
        ]
    );

    let back = read_back(&stored)?;
    let everyone = ["Synthetic Doctor", "Synthetic Second", "Synthetic Third"];
    assert_eq!(names(&back), everyone, "{back}");
    let returned = back["author"].as_array().ok_or("the authors")?;
    let again = read_back(&authored(returned, both())?)?;
    assert_eq!(again["author"], back["author"]);
    Ok(())
}

/// Who attests a document stands for it, so of two authors that one is the composer,
/// one with legal responsibility before any other. An attester who is no author
/// becomes none (R4 `Composition.attester`, `composition-attestation-mode`).
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_author_who_attests_the_document_is_its_composer() -> Result<(), Box<dyn Error>> {
    let first = serde_json::json!({ "reference": DOCTOR, "display": "Synthetic Doctor" });
    let second =
        serde_json::json!({ "reference": "Practitioner/second", "display": "Synthetic Second" });
    let attests = |mode: &str, reference: &str| serde_json::json!({ "mode": mode, "party": { "reference": reference } });
    for (attesters, composer, other) in [
        (
            vec![attests("professional", "Practitioner/second")],
            "Synthetic Second",
            "Synthetic Doctor",
        ),
        (
            vec![
                attests("professional", DOCTOR),
                attests("legal", "Practitioner/second"),
            ],
            "Synthetic Second",
            "Synthetic Doctor",
        ),
        (
            vec![attests("legal", "Practitioner/third")],
            "Synthetic Doctor",
            "Synthetic Second",
        ),
    ] {
        let stored = attested(&[first.clone(), second.clone()], &attesters, both())?;
        let document = stored.value().document();
        assert_eq!(document["composer"]["name"], composer, "{attesters:?}");
        let back = read_back(&stored)?;
        assert_eq!(names(&back), [composer, other], "{attesters:?}");
    }
    Ok(())
}

/// What each author of `composition` says it is, in its order.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn types(composition: &serde_json::Value) -> Vec<Option<&str>> {
    composition["author"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|author| author["type"].as_str())
        .collect()
}

/// The record of a document of two persons, the first without an address, with
/// `composer` in the place of the first one.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn composed_by(composer: &serde_json::Value) -> Result<CanonicalComposition, Box<dyn Error>> {
    let authors = [
        serde_json::json!({ "reference": DOCTOR, "display": "Synthetic Doctor" }),
        serde_json::json!({ "type": "Practitioner", "display": "Synthetic Second" }),
    ];
    let stored = authored(&authors, both())?;
    let held = stored.value();
    let mut document = held.document().clone();
    document
        .as_object_mut()
        .ok_or("the composition")?
        .insert(String::from("composer"), composer.clone());
    Ok(CanonicalComposition::new(
        document,
        held.template_id(),
        held.generation(),
    ))
}

/// A composer that wrote with another person is a person too, so it goes out as one,
/// unless the record says that it is something else (openEHR RM 1.1.0 ehr
/// `COMPOSITION.composer`, base `PARTY_REF.type`; R4 `Reference.type`).
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_composer_states_the_type_the_record_gives_it() -> Result<(), Box<dyn Error>> {
    let referenced = |kind: &str, scheme: &str, value: &str| {
        serde_json::json!({
            "_type": "PARTY_IDENTIFIED",
            "name": "Synthetic Composer",
            "external_ref": {
                "_type": "PARTY_REF",
                "namespace": "https://other.example/fhir",
                "type": kind,
                "id": { "_type": "GENERIC_ID", "value": value, "scheme": scheme }
            }
        })
    };
    let identified = |kind: &str| {
        serde_json::json!({
            "_type": "PARTY_IDENTIFIED",
            "name": "Synthetic Composer",
            "identifiers": [{ "_type": "DV_IDENTIFIER", "id": "SYN-1", "type": kind }]
        })
    };
    let named = serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": "Synthetic Composer" });
    for (composer, stated) in [
        (named, Some("Practitioner")),
        (referenced("PERSON", "local", "7"), Some("Practitioner")),
        (referenced("ORGANISATION", "local", "7"), None),
        (referenced("AGENT", "local", "7"), None),
        (
            referenced("PERSON", "fhir-reference", "Device/7"),
            Some("Device"),
        ),
        (
            referenced("PERSON", "fhir-reference", "RelatedPerson/7"),
            Some("RelatedPerson"),
        ),
        (identified("hp_identifier"), Some("Practitioner")),
        (identified("device"), None),
        (identified("healthcare_provider_identifier"), None),
        (identified("Patient"), None),
    ] {
        let back = out(&composed_by(&composer)?)?;
        assert_eq!(names(&back), ["Synthetic Composer", "Synthetic Second"]);
        assert_eq!(types(&back), [stated, Some("Practitioner")], "{composer}");
    }
    Ok(())
}

/// The patient as the composer is a `PARTY_SELF`, and a party known by its
/// relationship to the patient a `PARTY_RELATED` (openEHR RM 1.1.0 ehr, §Composer):
/// neither is ever given as a professional.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_patient_or_a_relative_who_composed_is_never_a_professional() -> Result<(), Box<dyn Error>> {
    for composer in [
        serde_json::json!({ "_type": "PARTY_SELF" }),
        serde_json::json!({
            "_type": "PARTY_RELATED",
            "name": "Synthetic Mother",
            "relationship": {
                "_type": "DV_CODED_TEXT",
                "value": "mother",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": "10"
                }
            }
        }),
    ] {
        let refused = out(&composed_by(&composer)?).map_err(|error| {
            error
                .downcast::<EngineError>()
                .is_ok_and(|error| matches!(*error, EngineError::Rm { .. }))
        });
        assert_eq!(refused, Err(true), "{composer}");
    }
    Ok(())
}

/// Nobody stated the composer the bridge filled in, so a document whose record names
/// one further author goes out by that person alone.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_composer_nobody_stated_is_no_author_beside_another() -> Result<(), Box<dyn Error>> {
    let (mut composition, referenced) = document();
    composition
        .as_object_mut()
        .ok_or("the composition")?
        .remove("author");
    let bundle = BundleReferences::new(
        referenced
            .into_iter()
            .map(|(reference, resource)| (Some(reference), Value::from_serde_json(resource)))
            .collect(),
        &NoReferences,
    );
    let (program, index) = program()?;
    let unnamed = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &Value::from_serde_json(composition),
        &Seams::default()
            .with_functions(&Library)
            .with_references(&bundle),
        &laws::defaults()
            .with_origin(Origin::new("ferrobridge.test"))
            .with_composer("synthetic-machine-client"),
        &CallContext::new(),
    )?;
    let held = unnamed.value();
    let mut document = held.document().clone();
    assert_eq!(document["composer"]["name"], "synthetic-machine-client");
    document["context"]["participations"] = serde_json::json!([{
        "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": "author" },
        "performer": { "_type": "PARTY_IDENTIFIED", "name": "Synthetic Second" }
    }]);
    let back = out(&CanonicalComposition::new(
        document,
        held.template_id(),
        held.generation(),
    ))?;
    assert_eq!(names(&back), ["Synthetic Second"], "{back}");
    Ok(())
}

/// The record keeps no type beside a name, so of several persons a patient or a
/// relative who has no address is named as not stored, and never comes back as a
/// professional. One with an address is stored and comes back by it.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_relative_beside_a_professional_is_kept_only_with_an_address() -> Result<(), Box<dyn Error>> {
    const RELATIVE: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000a294";
    let doctor = serde_json::json!({ "reference": DOCTOR, "display": "Synthetic Doctor" });
    let relative = |reference: &str| serde_json::json!({ "reference": reference, "display": "Synthetic Relative" });
    let members = || {
        let mut members = both();
        members.push((
            RELATIVE,
            serde_json::json!({ "resourceType": "RelatedPerson", "id": "relative" }),
        ));
        members
    };
    for (author, told, authors) in [
        (
            relative(RELATIVE),
            Loss::NotStored,
            vec!["Synthetic Doctor"],
        ),
        (
            serde_json::json!({ "type": "RelatedPerson", "display": "Synthetic Relative" }),
            Loss::NotStored,
            vec!["Synthetic Doctor"],
        ),
        (
            relative("RelatedPerson/elsewhere"),
            Loss::FurtherAuthor,
            vec!["Synthetic Doctor", "Synthetic Relative"],
        ),
    ] {
        let stored = authored(&[doctor.clone(), author.clone()], members())?;
        let composer = &stored.value().document()["composer"]["name"];
        assert_eq!(composer, "Synthetic Doctor", "{author}");
        assert!(
            stored.warnings().iter().any(|warning| {
                *warning.loss() == told
                    && warning.location().fhir() == Some("Composition.author[1]")
            }),
            "{author}: {:?}",
            stored.warnings()
        );
        assert_eq!(names(&read_back(&stored)?), authors, "{author}");
    }
    Ok(())
}
