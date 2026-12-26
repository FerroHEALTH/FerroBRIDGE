// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A read of a record another application wrote, its codes kept under the
//! openEHR name of their code system: the answer carries the address, which
//! FHIR R4 `Coding.system` is.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use eehrxf::terminology::system::OPENEHR_NAMES;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_term::client::Client;
use ferrobridge_term::config::Config;
use ferrobridge_term::config::WireVersion;
use ferrobridge_testkit::containers;
use ferrobridge_testkit::stubs::terminology;
use http::Request;
use http::StatusCode;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use crate::support::translator;

use super::FIXTURES;
use super::Harness;
use super::VERSION_ONE;
use super::call;
use super::create_one;
use super::facade_over;
use super::first_issue;
use super::handle;
use super::harness;
use super::settings;
use super::stub::mount_read;
use super::stub::mount_version_read;

/// The code system of the fixture's problem.
const PROBLEMS: &str = "http://example.org/fhir/CodeSystem/synthetic-problems";

/// The name a site gives that code system in its record.
const NAME: &str = "SITE-PROBLEMS";

/// The fixture composition with the problem's code kept under `name`.
fn kept_under(harness: &Harness, name: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let text = harness.composition().to_string();
    assert!(text.contains(PROBLEMS), "the problem is coded: {text}");
    Ok(serde_json::from_str(&text.replace(PROBLEMS, name))?)
}

/// A harness whose terminology server is `term`.
async fn asking(term: &MockServer) -> Result<Harness, Box<dyn Error>> {
    let store = Arc::new(MemoryStore::default());
    let (cdr, facade) = facade_over(
        FIXTURES,
        settings(),
        Some(Limits::default()),
        handle(&store),
        translator(term)?,
    )
    .await;
    Ok(Harness { cdr, store, facade })
}

/// Mounts the search for code systems of the name [`NAME`].
async fn mount_registry(term: &MockServer, answer: ResponseTemplate) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/r4/NamingSystem"))
        .and(matchers::query_param("kind", "codesystem"))
        .and(matchers::query_param("value", NAME))
        .respond_with(answer)
        .mount(term)
        .await;
}

/// Creates the fixture, then reads it with its code kept under `name`, at
/// `suffix` of its URL.
async fn read_under(
    harness: &Harness,
    name: &str,
    suffix: &str,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    let id = create_one(harness).await?;
    let stored = kept_under(harness, name)?;
    mount_read(&harness.cdr, VERSION_ONE, &stored).await;
    mount_version_read(&harness.cdr, VERSION_ONE, &stored).await;
    call(
        harness.app(),
        Request::get(format!("/fhir/Condition/{id}{suffix}")).body(Body::empty())?,
    )
    .await
}

#[tokio::test]
async fn the_names_openehr_publishes_are_answered_by_address_with_no_server()
-> Result<(), Box<dyn Error>> {
    // openEHR RM 1.1.0 Support IM and BASE 1.1.0 give the names, FHIR R4
    // terminologies-systems.html and icd.html the addresses.
    for (name, address) in [
        ("SNOMED-CT", "http://snomed.info/sct"),
        ("LOINC", "http://loinc.org"),
        ("ICD10", "http://hl7.org/fhir/sid/icd-10"),
    ] {
        for suffix in ["", "/_history/1"] {
            let (status, body) = read_under(&harness().await, name, suffix).await?;
            assert_eq!(StatusCode::OK, status, "{body}");
            assert_eq!(body["code"]["coding"][0]["system"], address, "{body}");
            assert_eq!(body["code"]["coding"][0]["code"], "SYN-001", "{body}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_name_the_terminology_server_registers_is_answered_by_address()
-> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    mount_registry(&term, terminology::code_system_names(&[(NAME, PROBLEMS)])).await;
    let (status, body) = read_under(&asking(&term).await?, NAME, "").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(body["code"]["coding"][0]["system"], PROBLEMS, "{body}");
    Ok(())
}

#[tokio::test]
async fn a_name_nobody_registers_stays_as_recorded() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    mount_registry(&term, terminology::code_system_names(&[])).await;
    for harness in [harness().await, asking(&term).await?] {
        let (status, body) = read_under(&harness, NAME, "").await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        assert_eq!(body["code"]["coding"][0]["system"], NAME, "{body}");
    }
    Ok(())
}

#[tokio::test]
async fn a_terminology_server_that_does_not_say_is_a_502() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    mount_registry(&term, ResponseTemplate::new(503)).await;
    let (status, body) = read_under(&asking(&term).await?, NAME, "").await?;
    assert_eq!(StatusCode::BAD_GATEWAY, status, "{body}");
    assert_eq!(first_issue(&body)["code"], "transient", "{body}");
    Ok(())
}

#[tokio::test]
async fn the_names_openehr_publishes_are_the_ones_the_real_server_registers()
-> Result<(), Box<dyn Error>> {
    // The three stand in the code so that a bridge with no terminology server knows them;
    // this holds them to what the server answers.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let server = containers::terminology(&[], &[containers::CARRIED_V2]).await?;
    let client = Client::new(Config::new(server.base_url("r4").parse()?, WireVersion::R4))?;
    for (name, address) in OPENEHR_NAMES {
        // TODO(#3332): FerroTERM 0.8.4 registers ICD-10 as `retired`, which the client skips.
        let registered: &[&str] = if name == "ICD10" { &[] } else { &[address] };
        assert_eq!(
            registered,
            client.code_systems(name).await?.as_slice(),
            "{name}"
        );
    }
    Ok(())
}

/// Reads the fixture with its code kept under `name`, searches with exactly
/// the system and the code the read gave, and answers the ids of the query
/// and the entries of the searchset.
async fn searched_as_read(
    harness: &Harness,
    name: &str,
) -> Result<(Vec<String>, serde_json::Value), Box<dyn Error>> {
    let (status, body) = read_under(harness, name, "").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let coding = &body["code"]["coding"][0];
    let system = coding["system"].as_str().ok_or("the read gives a system")?;
    let code = coding["code"].as_str().ok_or("the read gives a code")?;
    let held = kept_under(harness, name)?;
    let row = super::search::node_row(VERSION_ONE, &held, &super::search::diagnosis(&held));
    super::search::mount_rows(&harness.cdr, &[row]).await;
    let (status, found) = call(
        harness.app(),
        Request::get(format!("/fhir/Condition?code={system}%7C{code}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{found}");
    let sent = super::search::queries(harness).await;
    let query = sent.last().ok_or("the search reached the CDR")?;
    Ok((super::search::bound(query), found))
}

/// The entries of `searchset` with the search mode `mode`.
fn entries_of<'a>(searchset: &'a serde_json::Value, mode: &str) -> Vec<&'a serde_json::Value> {
    searchset["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["search"]["mode"] == mode)
        .collect()
}

/// Mounts the search for the names of the address `uri`.
async fn mount_names_of(term: &MockServer, uri: &str, answer: ResponseTemplate) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/r4/NamingSystem"))
        .and(matchers::query_param("kind", "codesystem"))
        .and(matchers::query_param("value", uri))
        .respond_with(answer)
        .mount(term)
        .await;
}

#[tokio::test]
async fn a_search_with_what_a_read_gave_asks_for_the_name_of_the_record()
-> Result<(), Box<dyn Error>> {
    let registered = || terminology::code_system_names(&[(NAME, PROBLEMS)]);
    let term = MockServer::start().await;
    mount_registry(&term, registered()).await;
    mount_names_of(&term, PROBLEMS, registered()).await;
    for name in [NAME, "SNOMED-CT", "http://example.org/fhir/unregistered"] {
        let (asked, found) = searched_as_read(&asking(&term).await?, name).await?;
        assert!(asked.contains(&name.to_owned()), "{name}: {asked:?}");
        assert_eq!(1, entries_of(&found, "match").len(), "{name}: {found}");
        assert!(entries_of(&found, "outcome").is_empty(), "{name}: {found}");
    }
    Ok(())
}

#[tokio::test]
async fn a_search_by_a_name_no_server_registers_finds_the_record() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    let (asked, found) = searched_as_read(&asking(&term).await?, NAME).await?;
    assert!(asked.contains(&NAME.to_owned()), "{asked:?}");
    assert_eq!(1, entries_of(&found, "match").len(), "{found}");
    Ok(())
}

#[tokio::test]
async fn a_name_registered_for_two_addresses_is_not_searched() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    mount_names_of(
        &term,
        PROBLEMS,
        terminology::code_system_names(&[(NAME, PROBLEMS)]),
    )
    .await;
    mount_registry(
        &term,
        terminology::code_system_names(&[(NAME, PROBLEMS), (NAME, "http://example.org/other")]),
    )
    .await;
    let (asked, _found) = searched_as_read(&asking(&term).await?, PROBLEMS).await?;
    assert!(asked.contains(&PROBLEMS.to_owned()), "{asked:?}");
    assert!(!asked.contains(&NAME.to_owned()), "{asked:?}");
    Ok(())
}

#[tokio::test]
async fn a_search_the_registry_does_not_answer_is_a_502() -> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    mount_names_of(&term, PROBLEMS, ResponseTemplate::new(503)).await;
    let harness = asking(&term).await?;
    let (status, body) = call(
        harness.app(),
        Request::get(format!("/fhir/Condition?code={PROBLEMS}%7CSYN-001")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::BAD_GATEWAY, status, "{body}");
    assert_eq!(first_issue(&body)["code"], "transient", "{body}");
    Ok(())
}

#[tokio::test]
async fn a_search_with_no_terminology_server_says_what_it_searched_by_address_alone()
-> Result<(), Box<dyn Error>> {
    let (_asked, found) =
        searched_as_read(&super::search_harness(Limits::default()).await, PROBLEMS).await?;
    assert_eq!(1, entries_of(&found, "match").len(), "{found}");
    let told = entries_of(&found, "outcome");
    let issue = &told.first().ok_or("the answer says so")?["resource"]["issue"][0];
    assert_eq!(issue["severity"], "warning", "{found}");
    assert!(
        issue["diagnostics"]
            .as_str()
            .is_some_and(|text| text.contains(PROBLEMS) && text.contains("address alone")),
        "{found}"
    );

    // openEHR publishes the name of SNOMED CT, so nothing is searched by address alone.
    let (_asked, found) =
        searched_as_read(&super::search_harness(Limits::default()).await, "SNOMED-CT").await?;
    assert!(entries_of(&found, "outcome").is_empty(), "{found}");
    Ok(())
}
