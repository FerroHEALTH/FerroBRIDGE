// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person with two names, where the `PERSON` definition has one place for a
//! name: the given name of one never stands beside the family name of the
//! other, and neither is lost unsaid. No specification governs the refusal: our
//! own design.

use std::error::Error;

use axum::body::Body;
use fhirconnect::engine::demographics::IssuerDemographics;
use fhirconnect::engine::terminology::NoTerminology;
use fhirconnect::engine::traverse::error::EngineError;
use http::Request;
use http::StatusCode;
use http::header;
use openehr_mapping_core::party::CanonicalParty;

use super::super::super::call;
use super::BASE;
use super::annex_x;

/// The contexts of the shipped set that map a person, with their type.
const PERSONS: [(&str, &str); 3] = [
    ("ferrobridge_ehds_patient.context", "Patient"),
    (
        "ferrobridge_ehds_health_professional.context",
        "Practitioner",
    ),
    ("ferrobridge_ehds_related_person.context", "RelatedPerson"),
];

/// Maps a synthetic `kind` with `elements` through `context`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn person(
    (context, kind): (&str, &str),
    elements: &[(&str, serde_json::Value)],
) -> Result<Result<CanonicalParty, EngineError>, Box<dyn Error>> {
    let harness = annex_x().await?;
    let loaded = harness
        .facade
        .programs()
        .by_context(context)
        .cloned()
        .ok_or("the context compiled")?;
    let mut resource = serde_json::json!({ "resourceType": kind });
    for (element, value) in elements {
        resource[*element] = value.clone();
    }
    let document: fhir_types::codec::Value = serde_json::from_value(resource)?;
    Ok(ferrobridge_server::facade::engine::party_inbound(
        loaded.program(),
        loaded.index(),
        &document,
        &NoTerminology,
        &IssuerDemographics::new(crate::facade::BASE_URL)?,
    )
    .map(fhirconnect::engine::outcome::Outcome::into_value))
}

/// The name in use and the maiden name of a synthetic person.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn names() -> [serde_json::Value; 2] {
    [
        serde_json::json!({ "use": "official", "family": "Müller", "given": ["Anna"] }),
        serde_json::json!({ "use": "maiden", "family": "Schmidt" }),
    ]
}

#[tokio::test]
async fn two_names_of_a_person_are_never_one() -> Result<(), Box<dyn Error>> {
    let [current, maiden] = names();
    for of in PERSONS {
        for sent in [[&current, &maiden], [&maiden, &current]] {
            let sent = serde_json::json!(sent);
            let mapped = person(of, &[("name", sent.clone())]).await?;
            let Err(EngineError::SeveralInOne { elements, .. }) = mapped else {
                return Err(format!("{sent}: {mapped:?}").into());
            };
            let kind = of.1;
            assert_eq!(format!("{kind}.name[0] and {kind}.name[1]"), elements);
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_patient_with_two_names_is_refused_and_nothing_is_sent() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let patient = serde_json::json!({
        "resourceType": "Patient",
        "meta": { "profile": [format!("{BASE}/patient-eu-core")] },
        "identifier": [{
            "type": { "coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/v2-0203", "code": "NI"
            }]},
            "system": "http://example.org/fhir/sid/synthetic-national-id",
            "value": "SYN-NI-0004"
        }],
        "name": names(),
        "birthDate": "1970-01-01"
    });
    let (status, body) = call(
        harness.app(),
        Request::post("/fhir/Patient")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(patient.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let said = body.to_string();
    assert!(
        said.contains("Patient.name[0] and Patient.name[1]"),
        "{said}"
    );
    let requests = harness.cdr.received_requests().await.unwrap_or_default();
    assert!(
        requests
            .iter()
            .all(|request| request.url.path() != "/demographic/person"),
        "no person is sent"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn several_telecoms_and_addresses_of_one_name_are_all_kept() -> Result<(), Box<dyn Error>> {
    let [current, _] = names();
    let party = person(
        PERSONS[0],
        &[
            (
                "identifier",
                serde_json::json!([{
                    "system": "http://example.org/fhir/sid/synthetic-national-id",
                    "value": "SYN-NI-0005"
                }]),
            ),
            ("name", serde_json::json!([current])),
            ("birthDate", serde_json::json!("1970-01-01")),
            (
                "telecom",
                serde_json::json!([
                    { "system": "phone", "value": "+31 00 000 0001" },
                    { "system": "email", "value": "anna@synthetic.example" }
                ]),
            ),
            (
                "address",
                serde_json::json!([
                    { "line": ["Synthetic Street 1", "Floor 2"], "city": "Synthetic City" },
                    { "line": ["Synthetic Road 2"], "country": "NL" }
                ]),
            ),
        ],
    )
    .await??;
    let held = party.value().to_string();
    for value in [
        "Anna",
        "Müller",
        "+31 00 000 0001",
        "anna@synthetic.example",
        "Synthetic Street 1",
        "Floor 2",
        "Synthetic City",
        "Synthetic Road 2",
        "NL",
    ] {
        assert!(held.contains(value), "{value} is kept: {held}");
    }
    Ok(())
}
