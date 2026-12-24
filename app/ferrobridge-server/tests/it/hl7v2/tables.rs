// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the terminology server holds the HL7 table maps the face asks
//! for: what a message waits for, what is asked again and what is reported by
//! name. No
//! specification governs this: our own design.

use std::error::Error;

use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_server::hl7v2::tables::{Tables, TablesError, asked};
use ferrobridge_term::client::Client;
use ferrobridge_term::config::{Config, RetryPolicy, WireVersion};
use ferrobridge_testkit::stubs::terminology;
use ferrohealth_health::document::State;
use ferrohealth_health::registry::HealthIndicator;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

/// The map of table 0001, administrative sex.
const SEX: &str = "table-hl70001-to-administrative-gender";

/// Returns the canonical URL of the map a search asks for.
fn searched(request: &Request) -> String {
    request
        .url
        .query_pairs()
        .find(|(name, _)| name == "url")
        .map_or_default(|(_, value)| value.into_owned())
}

/// Has `server` hold every map but those `lacks` accepts by their URL.
async fn holding(server: &MockServer, lacks: fn(&str) -> bool) {
    Mock::given(method("GET"))
        .and(path("/r4/ConceptMap"))
        .respond_with(move |request: &Request| {
            terminology::search_count(u32::from(!lacks(&searched(request))))
        })
        .mount(server)
        .await;
}

/// Returns a client of `server` that sends each request once.
fn client(server: &MockServer) -> Result<Client, Box<dyn Error>> {
    let base = format!("{}/r4", server.uri()).parse()?;
    Ok(Client::new(Config::new(base, WireVersion::R4).with_retry(
        RetryPolicy {
            max_attempts: 1,
            ..RetryPolicy::default()
        },
    ))?)
}

/// Returns the table maps of `server`, not asked for yet.
fn tables(server: &MockServer) -> Result<Tables, Box<dyn Error>> {
    Ok(Tables::new(client(server)?))
}

#[test]
fn the_maps_asked_for_are_those_a_message_is_read_through() {
    let asked = asked(Maps::corrected());
    assert!(asked.contains_key(SEX));
    assert!(
        !asked.contains_key("table-administrative-gender-to-hl70001"),
        "a map that writes a message is not asked for"
    );
}

#[tokio::test]
async fn a_server_with_every_map_is_up() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    holding(&server, |_| false).await;
    let tables = tables(&server)?;
    assert_eq!(Vec::<&str>::new(), tables.missing().await?);
    assert_eq!(State::Up, tables.check().await.state());
    Ok(())
}

#[tokio::test]
async fn a_map_of_a_licensed_system_is_the_sites_to_load() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    holding(&server, |url| {
        ["hl70165", "hl70276", "hl70443", "hl70488"]
            .iter()
            .any(|table| url.contains(table))
    })
    .await;
    let tables = tables(&server)?;
    assert_eq!(Vec::<&str>::new(), tables.missing().await?);
    assert_eq!(State::Up, tables.check().await.state());
    Ok(())
}

#[tokio::test]
async fn a_missing_map_is_named_until_it_is_loaded() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    holding(&server, |url| url.contains(SEX)).await;
    let tables = tables(&server)?;
    assert_eq!(vec![SEX], tables.missing().await?);
    let outcome = tables.check().await;
    assert_eq!(State::Degraded, outcome.state());
    assert!(
        outcome.detail().is_some_and(|text| text.contains(SEX)),
        "{outcome:?}"
    );

    server.reset().await;
    holding(&server, |_| false).await;
    assert_eq!(State::Up, tables.check().await.state());
    assert_eq!(
        Vec::<&str>::new(),
        tables.missing().await?,
        "it is not asked for again"
    );
    Ok(())
}

#[tokio::test]
async fn a_server_with_none_of_the_maps_is_asked_again() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    holding(&server, |_| true).await;
    let tables = tables(&server)?;
    let error = tables.missing().await.err().ok_or("no map is held")?;
    assert!(matches!(error, TablesError::NoneHeld { .. }), "{error:?}");
    assert!(
        error.to_string().contains("hl7.fhir.uv.v2mappings"),
        "{error}"
    );
    assert_eq!(
        State::Degraded,
        tables.check().await.state(),
        "the other lanes serve"
    );

    server.reset().await;
    holding(&server, |_| false).await;
    assert_eq!(Vec::<&str>::new(), tables.missing().await?);
    Ok(())
}

#[tokio::test]
async fn a_server_that_gives_no_answer_is_no_server_without_maps() -> Result<(), Box<dyn Error>> {
    for status in [401, 503] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
        let tables = tables(&server)?;
        let error = tables.missing().await.err().ok_or("no answer")?;
        assert!(matches!(error, TablesError::Unanswered { .. }), "{error:?}");
        assert_eq!(State::Degraded, tables.check().await.state(), "{status}");
    }
    Ok(())
}
