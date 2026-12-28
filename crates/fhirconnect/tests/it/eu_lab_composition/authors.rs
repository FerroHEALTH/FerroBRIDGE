// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The persons who wrote one laboratory document together: one is the composer of the
//! composition, and the others take part in its context.

use core::error::Error;

use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::demographics::IssuerDemographics;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::to_fhir;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::CanonicalDocument as _;

use super::{BASE, DOCTOR, attested, authored, both, program};

/// The document of `stored`, as its Composition reads back.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn read_back(stored: &Outcome<CanonicalComposition>) -> Result<serde_json::Value, Box<dyn Error>> {
    let demographics = IssuerDemographics::new(BASE)?;
    let (program, index) = program()?;
    Ok(to_fhir(
        &program,
        &SCHEMAS,
        &index,
        stored.value(),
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
