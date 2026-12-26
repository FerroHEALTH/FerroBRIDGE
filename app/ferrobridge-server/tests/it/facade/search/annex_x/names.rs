// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every name of a person: each stands in a `PARTY_IDENTITY` of its own, named
//! by its usage (RM Demographic IM, the `PARTY` class; FHIR R4 `HumanName.use`),
//! and the maiden name is never the first one.

use std::error::Error;

use axum::body::Body;
use fhirconnect::engine::demographics::IssuerDemographics;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::terminology::NoTerminology;
use fhirconnect::engine::traverse::error::EngineError;
use http::Request;
use http::StatusCode;
use http::header;
use openehr_mapping_core::party::CanonicalParty;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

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

/// The instant the cases map a person at.
const NOW: &str = "2026-06-15T12:00:00Z";

/// Maps a synthetic `kind` with `elements` through `context` at [`NOW`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn person(
    (context, kind): (&str, &str),
    elements: &[(&str, serde_json::Value)],
) -> Result<Result<Outcome<CanonicalParty>, EngineError>, Box<dyn Error>> {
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
        &NOW.parse()?,
        &NoTerminology,
        &IssuerDemographics::new(crate::facade::BASE_URL)?,
    ))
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

/// Maps `names` of a synthetic person into openEHR and back, and returns the
/// identities of the party and the names that came out.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn both_ways(
    of: (&str, &str),
    names: serde_json::Value,
) -> Result<(Vec<serde_json::Value>, serde_json::Value), Box<dyn Error>> {
    let party = person(of, &[("name", names)]).await??.into_value();
    let held = party.value()["identities"]
        .as_array()
        .cloned()
        .ok_or("the party holds identities")?;
    let harness = annex_x().await?;
    let loaded = harness
        .facade
        .programs()
        .by_context(of.0)
        .cloned()
        .ok_or("the context compiled")?;
    let read = ferrobridge_server::facade::engine::party_outbound(
        loaded.program(),
        loaded.index(),
        &party,
        &NoTerminology,
        &IssuerDemographics::new(crate::facade::BASE_URL)?,
    )?
    .into_value();
    Ok((held, serde_json::to_value(&read)?["name"].clone()))
}

/// Returns the `FHIRPath` of each part of `names` the record has no place for.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn not_stored(
    of: (&str, &str),
    names: serde_json::Value,
) -> Result<Vec<String>, Box<dyn Error>> {
    let built = person(of, &[("name", names)]).await??;
    Ok(built
        .warnings()
        .iter()
        .filter(|warning| *warning.loss() == Loss::NotStored)
        .filter_map(|warning| warning.location().fhir().map(String::from))
        .collect())
}

/// The extension that says what a name with no `use` of its own is used for.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn usage(words: &str) -> serde_json::Value {
    serde_json::json!([{
        "url": "https://ferrobridge.eu/fhir/StructureDefinition/name-usage",
        "valueString": words
    }])
}

#[tokio::test]
async fn a_maiden_name_is_kept_beside_the_name_in_use_and_never_goes_out_first()
-> Result<(), Box<dyn Error>> {
    let [current, maiden] = names();
    for of in PERSONS {
        for sent in [[&current, &maiden], [&maiden, &current]] {
            let (held, read) = both_ways(of, serde_json::json!(sent)).await?;
            assert_eq!(2, held.len(), "{}: {held:?}", of.1);
            assert_eq!("Legal name", held[0]["name"]["value"], "{}", of.1);
            assert_eq!("Maiden name", held[1]["name"]["value"], "{}", of.1);
            assert!(
                !held[1].to_string().contains("Anna"),
                "no part of one name stands in the other: {held:?}"
            );
            assert_eq!(serde_json::json!([current, maiden]), read, "{}", of.1);
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn each_use_of_a_name_goes_both_ways() -> Result<(), Box<dyn Error>> {
    for (code, words, at) in [
        ("usual", "Reporting name", Some("at20")),
        ("official", "Legal name", Some("at24")),
        ("temp", "Temporary name", None),
        ("maiden", "Maiden name", Some("at23")),
        ("nickname", "Nickname", None),
        ("anonymous", "Anonymous name", None),
        ("old", "Old name", None),
    ] {
        let sent = serde_json::json!([{ "use": code, "family": "Müller", "given": ["Anna"] }]);
        for of in PERSONS {
            let (held, read) = both_ways(of, sent.clone()).await?;
            assert_eq!(words, held[0]["name"]["value"], "{} {code}", of.1);
            // The related person's definition has no value set for the usage.
            let coded = at.filter(|_| of.1 != "RelatedPerson");
            assert_eq!(
                coded,
                held[0]["name"]["defining_code"]["code_string"].as_str(),
                "{} {code}",
                of.1
            );
            assert_eq!(sent, read, "{} {code}", of.1);
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn two_names_in_use_each_keep_their_own_use() -> Result<(), Box<dyn Error>> {
    let sent = serde_json::json!([
        { "use": "usual", "family": "Müller", "given": ["Anna"] },
        { "use": "official", "family": "Müller", "given": ["Annegret"] }
    ]);
    for of in PERSONS {
        let (_, read) = both_ways(of, sent.clone()).await?;
        assert_eq!(sent, read, "{}", of.1);
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_usage_fhir_has_no_code_for_goes_out_with_its_words_and_after_the_name_in_use()
-> Result<(), Box<dyn Error>> {
    for words in ["Professional or business name", "Other name"] {
        let other = serde_json::json!({
            "extension": usage(words), "family": "Weber", "given": ["Anna"]
        });
        let current = serde_json::json!({ "family": "Müller", "given": ["Anna"] });
        for of in PERSONS {
            let (held, read) = both_ways(of, serde_json::json!([other, current])).await?;
            assert_eq!(words, held[1]["name"]["value"], "{}", of.1);
            assert_eq!(serde_json::json!([current, other]), read, "{}", of.1);
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn several_given_names_keep_their_order() -> Result<(), Box<dyn Error>> {
    let sent = serde_json::json!([{ "family": "Müller", "given": ["Anna", "Maria"] }]);
    for of in PERSONS {
        let (held, read) = both_ways(of, sent.clone()).await?;
        assert!(held[0].to_string().contains("Anna Maria"), "{held:?}");
        assert_eq!(sent, read, "{}", of.1);
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_person_with_one_name_is_kept_as_before() -> Result<(), Box<dyn Error>> {
    let sent = serde_json::json!([{
        "text": "Anna Müller", "family": "Müller", "given": ["Anna"]
    }]);
    for of in PERSONS {
        let (held, read) = both_ways(of, sent.clone()).await?;
        assert_eq!(1, held.len(), "{}", of.1);
        assert_eq!(None, held[0]["name"].get("defining_code"), "{}", of.1);
        assert_eq!(sent, read, "{}", of.1);
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_title_sent_without_a_text_stands_in_the_full_name() -> Result<(), Box<dyn Error>> {
    let sent = serde_json::json!([{
        "family": "Müller", "given": ["Anna"], "prefix": ["Dr."], "suffix": ["MSc"]
    }]);
    for of in PERSONS {
        let (_, read) = both_ways(of, sent.clone()).await?;
        assert_eq!("Dr. Anna Müller MSc", read[0]["text"], "{}", of.1);
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_cdr_that_holds_one_name_refuses_the_second_and_the_answer_says_so()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/demographic/person"))
        .respond_with(ResponseTemplate::new(422).set_body_json(serde_json::json!({
            "message": "too many occurrences: found 2, expected at most 1"
        })))
        .mount(&harness.cdr)
        .await;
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
    let requests = harness.cdr.received_requests().await.unwrap_or_default();
    let sent = requests
        .iter()
        .find(|request| request.url.path() == "/demographic/person")
        .ok_or("the person is sent")?;
    let sent: serde_json::Value = serde_json::from_slice(&sent.body)?;
    assert_eq!(Some(2), sent["identities"].as_array().map(Vec::len));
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
    .await??
    .into_value();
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

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_temporary_name_is_a_newborns_only_when_it_says_so() -> Result<(), Box<dyn Error>> {
    let adult = serde_json::json!([{ "use": "temp", "family": "Unknown" }]);
    let newborn = serde_json::json!([{
        "extension": usage("Newborn name"), "use": "temp", "family": "Müller"
    }]);
    for of in PERSONS {
        let (held, read) = both_ways(of, adult.clone()).await?;
        assert_eq!("Temporary name", held[0]["name"]["value"], "{}", of.1);
        assert_eq!(None, held[0]["name"].get("defining_code"), "{}", of.1);
        assert_eq!(adult, read, "{}", of.1);

        let (held, read) = both_ways(of, newborn.clone()).await?;
        assert_eq!("Newborn name", held[0]["name"]["value"], "{}", of.1);
        assert_eq!(
            (of.1 != "RelatedPerson").then_some("at21"),
            held[0]["name"]["defining_code"]["code_string"].as_str(),
            "{}",
            of.1
        );
        assert_eq!(newborn, read, "{}", of.1);
        assert_eq!(
            Vec::<String>::new(),
            not_stored(of, newborn.clone()).await?,
            "{}",
            of.1
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_name_whose_period_has_ended_is_an_old_one() -> Result<(), Box<dyn Error>> {
    let current = serde_json::json!({ "use": "official", "family": "Weber", "given": ["Anna"] });
    let ended = serde_json::json!({
        "use": "official", "family": "Müller", "given": ["Anna"],
        "period": { "start": "1970-01-01", "end": "2020-05-01" }
    });
    let old = serde_json::json!({ "use": "old", "family": "Müller", "given": ["Anna"] });
    for of in PERSONS {
        for (at, sent) in [(1, [&current, &ended]), (0, [&ended, &current])] {
            let sent = serde_json::json!(sent);
            let (held, read) = both_ways(of, sent.clone()).await?;
            assert_eq!("Legal name", held[0]["name"]["value"], "{}", of.1);
            assert_eq!("Old name", held[1]["name"]["value"], "{}", of.1);
            assert_eq!(serde_json::json!([current, old]), read, "{}", of.1);
            assert_eq!(
                vec![
                    format!("{}.name[{at}].period", of.1),
                    format!("{}.name[{at}].use", of.1)
                ],
                not_stored(of, sent).await?
            );
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_maiden_name_whose_period_has_ended_is_a_maiden_name() -> Result<(), Box<dyn Error>> {
    // R4 valueset-name-use.html, maiden: "A name used prior to changing name because of marriage".
    let sent = serde_json::json!([
        { "use": "maiden", "family": "Müller", "period": { "end": "2015" } },
        { "use": "official", "family": "Weber" }
    ]);
    for of in PERSONS {
        let (held, read) = both_ways(of, sent.clone()).await?;
        assert_eq!("Maiden name", held[1]["name"]["value"], "{}", of.1);
        assert_eq!(
            serde_json::json!([
                { "use": "official", "family": "Weber" },
                { "use": "maiden", "family": "Müller" }
            ]),
            read,
            "{}",
            of.1
        );
        assert_eq!(
            vec![format!("{}.name[0].period", of.1)],
            not_stored(of, sent.clone()).await?
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_use_that_is_no_code_of_fhir_is_refused() -> Result<(), Box<dyn Error>> {
    for sent in [
        serde_json::json!([{ "use": "former", "family": "Müller" }]),
        serde_json::json!([{
            "extension": usage("Other name"), "use": "former", "family": "Müller"
        }]),
    ] {
        for of in PERSONS {
            let refused = person(of, &[("name", sent.clone())])
                .await?
                .err()
                .ok_or("the name is refused")?;
            let reason = refused.source().map_or_default(ToString::to_string);
            assert!(
                reason.contains(&format!("{}.name[0].use", of.1)),
                "{reason}"
            );
            assert!(!reason.contains("Müller"), "no part of the name: {reason}");
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_period_ends_with_the_last_day_it_names() -> Result<(), Box<dyn Error>> {
    // R4 datatypes.html, Period: "If the end of the period has a value of 2012-02-03, then this
    // includes that whole day"; the cases run on 2026-06-15 at noon.
    for (end, usage) in [
        ("2025", "Old name"),
        ("2026", "Legal name"),
        ("2026-05", "Old name"),
        ("2026-06", "Legal name"),
        ("2026-06-14", "Old name"),
        ("2026-06-15", "Legal name"),
        ("2026-06-15T11:59:59Z", "Old name"),
        ("2026-06-15T13:30:00+02:00", "Old name"),
        ("2026-06-15T12:00:01Z", "Legal name"),
        ("2030-01-01", "Legal name"),
    ] {
        let sent = serde_json::json!([{
            "use": "official", "family": "Müller", "period": { "end": end }
        }]);
        let (held, _) = both_ways(PERSONS[0], sent.clone()).await?;
        assert_eq!(usage, held[0]["name"]["value"], "{end}");
        let lost = not_stored(PERSONS[0], sent).await?;
        assert!(
            lost.contains(&String::from("Patient.name[0].period")),
            "{end}: {lost:?}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_use_wins_over_the_words_of_the_extension() -> Result<(), Box<dyn Error>> {
    for (code, words, stored, named) in [
        ("old", "Professional or business name", "Old name", true),
        ("maiden", "Other name", "Maiden name", true),
        ("maiden", "Maiden name", "Maiden name", false),
        ("official", "Other name", "Legal name", true),
    ] {
        let sent = serde_json::json!([{
            "extension": usage(words), "use": code, "family": "Müller", "given": ["Anna"]
        }]);
        for of in PERSONS {
            let (held, read) = both_ways(of, sent.clone()).await?;
            assert_eq!(1, held.len(), "{} {code}: {held:?}", of.1);
            assert_eq!(stored, held[0]["name"]["value"], "{} {code}", of.1);
            assert_eq!(
                serde_json::json!([{ "use": code, "family": "Müller", "given": ["Anna"] }]),
                read,
                "{} {code}",
                of.1
            );
            let lost: Vec<String> = named
                .then(|| format!("{}.name[0].extension[0]", of.1))
                .into_iter()
                .collect();
            assert_eq!(lost, not_stored(of, sent.clone()).await?, "{code}");
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_usage_in_words_no_entry_names_keeps_them_and_is_never_the_name_in_use()
-> Result<(), Box<dyn Error>> {
    let stage = serde_json::json!({ "extension": usage("Stage name"), "family": "Weber" });
    let other = serde_json::json!({ "extension": usage("Other name"), "family": "Müller" });
    let plain = serde_json::json!({ "family": "Bakker", "given": ["Anna"] });
    for of in PERSONS {
        let (held, read) = both_ways(of, serde_json::json!([stage, other, plain])).await?;
        assert_eq!(3, held.len(), "{}: {held:?}", of.1);
        assert_eq!("Stage name", held[1]["name"]["value"], "{}", of.1);
        assert_eq!(None, held[1]["name"].get("defining_code"), "{}", of.1);
        assert_eq!(serde_json::json!([plain, stage, other]), read, "{}", of.1);
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_extension_that_would_read_as_another_usage_is_refused() -> Result<(), Box<dyn Error>> {
    for words in ["Legal name", "Name", "at20", "Old name", "Newborn name"] {
        let sent = serde_json::json!([{ "extension": usage(words), "family": "Müller" }]);
        for of in PERSONS {
            let refused = person(of, &[("name", sent.clone())])
                .await?
                .err()
                .ok_or("the name is refused")?;
            let reason = refused.source().map_or_default(ToString::to_string);
            assert!(
                reason.contains(&format!("{}.name[0].extension[0]", of.1)),
                "{words}: {reason}"
            );
            assert!(!reason.contains("Müller"), "no part of the name: {reason}");
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn what_a_name_lost_is_named_in_the_answer() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/demographic/person"))
        .respond_with(
            ResponseTemplate::new(204).insert_header("ETag", format!("\"{}\"", super::VERSION_ONE)),
        )
        .mount(&harness.cdr)
        .await;
    let practitioner = serde_json::json!({
        "resourceType": "Practitioner",
        "name": [{
            "use": "official", "family": "Müller", "period": { "end": "2020-05-01" }
        }]
    });
    let (status, body) = call(
        harness.app(),
        Request::post("/fhir/Practitioner")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .header("Prefer", "return=OperationOutcome")
            .body(Body::from(practitioner.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!("OperationOutcome", body["resourceType"], "{body}");
    for path in ["Practitioner.name[0].period", "Practitioner.name[0].use"] {
        assert!(
            body["issue"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|issue| { issue["severity"] == "warning" && issue["expression"][0] == path }),
            "{path}: {body}"
        );
    }
    Ok(())
}
