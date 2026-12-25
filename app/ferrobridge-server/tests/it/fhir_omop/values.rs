// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The value maps of `terminology/omop-values/` (`docs/architecture.md`
//! §5.6): the package holds each map the route names, and a terminology
//! server that does not answer them stops the load.

#![expect(
    clippy::disallowed_types,
    reason = "the ConceptMaps and the server's answers are FHIR JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;

use ferrobridge_server::etl::RunError;
use ferrobridge_server::etl::fhir_omop::Resources;
use ferrobridge_server::etl::fhir_omop::tally::{NOT_A_CODE, OTHER_SYSTEM, Tally, Untranslated};
use ferrobridge_server::etl::fhir_omop::values::{
    Answer, ETHNICITY, RACE, ServerMaps, VALUE_MAPS, ValueError, ValueMap, ValueSource,
};
use ferrobridge_server::structuremap::engine::vocabulary::Systems;
use ferrobridge_term::client::Client;
use ferrobridge_term::config::{Config, RetryPolicy, WireVersion};
use ferrobridge_term::request::Translation;
use ferrobridge_testkit::containers;
use omop_cdm::vocabulary::ConceptId;
use serde_json::{Value, json};
use wiremock::matchers::path_regex;
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A code system the terminology server of the cases serves.
pub(super) const SERVED: &str = "http://unitsofmeasure.org";

/// The package's rows, by the map's URL, the source system and the code.
#[derive(Debug)]
pub(super) struct Package(BTreeMap<(String, String, String), i32>);

impl Package {
    /// Reads every `ConceptMap` of `terminology/omop-values/`.
    pub(super) fn load() -> Result<Self, Box<dyn Error>> {
        let mut rows = BTreeMap::new();
        for entry in std::fs::read_dir(super::workspace().join("terminology/omop-values"))? {
            let path = entry?.path();
            if !super::file_name(&path)?.starts_with("ConceptMap-") {
                continue;
            }
            let map: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            for group in map["group"].as_array().ok_or("a map with groups")? {
                for element in group["element"].as_array().ok_or("a group with elements")? {
                    let [target] = element["target"]
                        .as_array()
                        .ok_or("an element with targets")?
                        .as_slice()
                    else {
                        return Err(format!("{} maps a code twice", path.display()).into());
                    };
                    assert_eq!("equivalent", target["equivalence"], "{}", path.display());
                    let key = (
                        text(&map["url"]),
                        text(&group["source"]),
                        text(&element["code"]),
                    );
                    rows.insert(key, text(&target["code"]).parse()?);
                }
            }
        }
        Ok(Self(rows))
    }
}

impl ValueSource for Package {
    fn concept(
        &self,
        map: &'static ValueMap,
        code: &str,
    ) -> impl Future<Output = Result<Answer, ValueError>> + Send {
        let key = (map.url(), map.system().to_owned(), code.to_owned());
        std::future::ready(Ok(self
            .0
            .get(&key)
            .map_or(Answer::NoEquivalent, |concept| {
                Answer::Concept(ConceptId::new(*concept))
            })))
    }

    fn is_standard(
        &self,
        _concept: ConceptId,
    ) -> impl Future<Output = Result<bool, ValueError>> + Send {
        std::future::ready(Ok(true))
    }

    fn key_field(&self, _table: &str) -> Option<ConceptId> {
        None
    }

    fn is_system(&self, text: &str) -> impl Future<Output = bool> + Send {
        std::future::ready(text == SERVED)
    }

    fn is_code(&self, map: &'static ValueMap, text: &str) -> impl Future<Output = bool> + Send {
        let known = [("condition-status", "active"), ("patient-gender", "other")];
        std::future::ready(known.contains(&(map.name(), text)))
    }
}

/// A client of `server` that does not retry.
fn client(server: &MockServer) -> Result<Client, Box<dyn Error>> {
    Ok(Client::new(
        Config::new(server.uri().parse()?, WireVersion::R4).with_retry(RetryPolicy {
            max_attempts: 1,
            ..RetryPolicy::default()
        }),
    )?)
}

/// A server that answers every `$translate` with `answer`.
async fn answering(answer: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(path_regex("translate$"))
        .respond_with(answer)
        .mount(&server)
        .await;
    server
}

#[test]
fn every_value_map_of_the_route_is_a_map_of_the_package() -> Result<(), Box<dyn Error>> {
    let package = Package::load()?;
    for map in VALUE_MAPS {
        assert!(
            package
                .0
                .keys()
                .any(|(url, system, _code)| *url == map.url() && system == map.system()),
            "{} maps {}",
            map.url(),
            map.system()
        );
    }
    let shipped: std::collections::BTreeSet<&String> =
        package.0.keys().map(|(url, ..)| url).collect();
    assert_eq!(VALUE_MAPS.len(), shipped.len(), "no map goes unused");
    Ok(())
}

#[test]
fn every_row_of_the_package_is_the_guides() -> Result<(), Box<dyn Error>> {
    let mut guide = BTreeMap::new();
    // HL7 FHIR to OMOP 2.0.0, "Populating Race and Ethnicity", "OMOP Target Fields and Standard
    // Concepts": the concepts by name, which US Core's categories carry too.
    for (map, code, concept) in [
        (&RACE, "1002-5", 8657),
        (&RACE, "2028-9", 8515),
        (&RACE, "2054-5", 8516),
        (&RACE, "2076-8", 8557),
        (&RACE, "2106-3", 8527),
        (&ETHNICITY, "2135-2", 38_003_563),
        (&ETHNICITY, "2186-5", 38_003_564),
    ] {
        guide.insert((map.url(), code.to_owned()), concept.to_string());
    }
    for entry in std::fs::read_dir(super::workspace().join("docs/specs/fhir-omop-ig"))? {
        let path = entry?.path();
        if !super::file_name(&path)?.starts_with("ConceptMap-") {
            continue;
        }
        let map: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        let Some(ours) = map["url"].as_str().and_then(ValueMap::of) else {
            continue;
        };
        for element in map["group"][0]["element"].as_array().ok_or("elements")? {
            for target in element["target"].as_array().into_iter().flatten() {
                if target["relationship"] == "equivalent" {
                    let code = element["code"].as_str().unwrap_or_default().to_owned();
                    guide.insert(
                        (ours.url(), code),
                        target["code"].as_str().unwrap_or_default().to_owned(),
                    );
                }
            }
        }
    }
    for ((url, _system, code), concept) in Package::load()?.0 {
        assert_eq!(
            Some(&concept.to_string()),
            guide.get(&(url.clone(), code.clone())),
            "{url} {code}"
        );
    }
    Ok(())
}

#[test]
fn a_map_the_vocabulary_answers_is_no_value_map() {
    for url in [
        "http://hl7.org/fhir/uv/omop/ConceptMap/ConditionConcepts",
        "https://athena.ohdsi.org/",
    ] {
        assert_eq!(None, ValueMap::of(url), "{url}");
    }
}

#[tokio::test]
async fn a_server_that_refuses_the_translation_stops_the_load() -> Result<(), Box<dyn Error>> {
    let server = answering(ResponseTemplate::new(404).set_body_json(json!({
        "resourceType": "OperationOutcome",
        "issue": [{"severity": "error", "code": "not-found"}]
    })))
    .await;
    let client = client(&server)?;
    let refused = ServerMaps::connect(&client)
        .await
        .err()
        .ok_or("the load stops")?;
    assert!(matches!(refused, ValueError::Server { .. }), "{refused:?}");
    Ok(())
}

#[tokio::test]
async fn a_server_that_is_not_there_stops_the_load() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    let client = client(&server)?;
    drop(server);
    let refused = ServerMaps::connect(&client)
        .await
        .err()
        .ok_or("the load stops")?;
    assert!(matches!(refused, ValueError::Server { .. }), "{refused:?}");
    Ok(())
}

#[tokio::test]
async fn a_server_without_the_package_stops_the_load() -> Result<(), Box<dyn Error>> {
    let server = answering(ResponseTemplate::new(200).set_body_json(json!({
        "resourceType": "Parameters",
        "parameter": [{"name": "result", "valueBoolean": false}]
    })))
    .await;
    let client = client(&server)?;
    let refused = ServerMaps::connect(&client)
        .await
        .err()
        .ok_or("the load stops")?;
    assert!(
        matches!(refused, ValueError::NotLoaded { .. }),
        "{refused:?}"
    );
    Ok(())
}

#[tokio::test]
async fn an_answer_that_is_no_concept_id_stops_the_load() -> Result<(), Box<dyn Error>> {
    let server = answering(ResponseTemplate::new(200).set_body_json(json!({
        "resourceType": "Parameters",
        "parameter": [
            {"name": "result", "valueBoolean": true},
            {"name": "match", "part": [
                {"name": "equivalence", "valueCode": "equivalent"},
                {"name": "concept", "valueCoding": {
                    "system": "https://fhir-terminology.ohdsi.org", "code": "male"}}]}]
    })))
    .await;
    let client = client(&server)?;
    let refused = ServerMaps::connect(&client)
        .await
        .err()
        .ok_or("the load stops")?;
    assert!(
        matches!(refused, ValueError::NoConcept { .. }),
        "{refused:?}"
    );
    Ok(())
}

#[tokio::test]
async fn the_reference_server_answers_every_value_map_of_the_package() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let server =
        containers::terminology_with_values("omop-values", &containers::V2_PACKAGES, &[]).await?;
    let client = Client::new(Config::new(server.base_url("r4").parse()?, WireVersion::R4))?;
    let maps = ServerMaps::connect(&client).await?;
    let class = map("EncounterClass")?;
    assert!(maps.is_code(class, "OBSENC").await, "a code of v3-ActCode");
    assert!(!maps.is_code(class, TYPED_NAME).await, "a name is no code");
    Ok(())
}

/// The name a sender typed into a code element, invented for these cases.
const TYPED_NAME: &str = "Synthetica";

/// Returns the value map of the guide's `ConceptMap` `name`.
fn map(name: &str) -> Result<&'static ValueMap, Box<dyn Error>> {
    ValueMap::of(&format!("http://hl7.org/fhir/uv/omop/ConceptMap/{name}"))
        .ok_or_else(|| format!("{name} is a value map").into())
}

/// The values a server at the `client`'s address answers, without the
/// vocabulary the cases here do not reach.
struct Unchecked<'a>(ServerMaps<'a>);

impl ValueSource for Unchecked<'_> {
    fn concept(
        &self,
        _map: &'static ValueMap,
        _code: &str,
    ) -> impl Future<Output = Result<Answer, ValueError>> + Send {
        std::future::ready(Ok(Answer::NoEquivalent))
    }

    fn is_standard(
        &self,
        _concept: ConceptId,
    ) -> impl Future<Output = Result<bool, ValueError>> + Send {
        std::future::ready(Ok(false))
    }

    fn key_field(&self, _table: &str) -> Option<ConceptId> {
        None
    }

    async fn is_code(&self, map: &'static ValueMap, text: &str) -> bool {
        self.0.is_code(map, text).await
    }

    async fn is_system(&self, text: &str) -> bool {
        self.0.is_system(text).await
    }
}

/// A server that translates every code to `8507` and knows the code `OBSENC`
/// alone.
async fn knowing_obsenc() -> MockServer {
    let server = answering(ResponseTemplate::new(200).set_body_json(json!({
        "resourceType": "Parameters",
        "parameter": [
            {"name": "result", "valueBoolean": true},
            {"name": "match", "part": [
                {"name": "equivalence", "valueCode": "equivalent"},
                {"name": "concept", "valueCoding": {
                    "system": "https://fhir-terminology.ohdsi.org", "code": "8507"}}]}]
    })))
    .await;
    Mock::given(path_regex("lookup$"))
        .respond_with(|request: &wiremock::Request| {
            let asked = format!("{} {}", request.url, String::from_utf8_lossy(&request.body));
            if asked.contains("OBSENC") {
                ResponseTemplate::new(200).set_body_json(json!({
                    "resourceType": "Parameters",
                    "parameter": [
                        {"name": "name", "valueString": "ActCode"},
                        {"name": "display", "valueString": "observation encounter"}]
                }))
            } else {
                ResponseTemplate::new(404).set_body_json(json!({
                    "resourceType": "OperationOutcome",
                    "issue": [{"severity": "error", "code": "not-found"}]
                }))
            }
        })
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn a_name_typed_into_a_code_element_is_counted_and_never_shown() -> Result<(), Box<dyn Error>>
{
    let logs = crate::support::Logs::default();
    let _capture = tracing::subscriber::set_default(crate::support::subscriber(
        ferrohealth_telemetry::section::Rendering::Json,
        "trace",
        false,
        logs.clone(),
    ));
    let server = knowing_obsenc().await;
    let client = client(&server)?;
    let values = Unchecked(ServerMaps::connect(&client).await?);
    let code = |map, code: &str, not_standard| Untranslated {
        map,
        code: code.to_owned(),
        not_standard,
    };
    let (class, gender) = (map("EncounterClass")?, map("GenderClass")?);
    let codes = vec![
        code(class, "OBSENC", false),
        code(class, "OBSENC", false),
        code(class, TYPED_NAME, false),
        code(gender, "other", false),
        code(gender, TYPED_NAME, false),
        code(class, TYPED_NAME, true),
    ];
    let untold = format!("{codes:?}");
    let mut tally = Tally::default();
    tally.add(codes);
    tally.add_operators(&["<", "<", NOT_A_CODE]);
    let untold = format!("{untold}{tally:?}");
    let (no_equivalent, not_standard) = tally.counts(&values).await;
    client
        .translate(&Translation::new(class.system(), TYPED_NAME).with_concept_map(class.url()))
        .await?;
    let sent = server
        .received_requests()
        .await
        .ok_or("the server records its requests")?;
    let naming: Vec<&str> = sent
        .iter()
        .filter(|request| String::from_utf8_lossy(&request.body).contains(TYPED_NAME))
        .filter_map(|request| request.url.path().rsplit('$').next())
        .collect();
    assert_eq!(
        vec!["lookup", "translate"],
        naming,
        "each asks once, in the body"
    );
    for request in &sent {
        // NOTE: a server and a proxy log the request line, never the body.
        assert_eq!(wiremock::http::Method::POST, request.method);
        assert_eq!(None, request.url.query(), "{}", request.url.path());
        assert!(!request.url.as_str().contains(TYPED_NAME));
    }
    let counted = |pairs: &[(&str, u64)]| -> BTreeMap<String, u64> {
        pairs
            .iter()
            .map(|(code, count)| ((*code).to_owned(), *count))
            .collect()
    };
    assert_eq!(
        BTreeMap::from([
            (
                String::from("encounter-class"),
                counted(&[("OBSENC", 2), (NOT_A_CODE, 1)])
            ),
            (
                String::from("patient-gender"),
                counted(&[("other", 1), (NOT_A_CODE, 1)])
            ),
            (
                String::from("quantity-comparator"),
                counted(&[("<", 2), (NOT_A_CODE, 1)])
            ),
        ]),
        no_equivalent
    );
    let resources = Resources {
        no_equivalent,
        not_standard,
        ..Resources::default()
    };
    let shown = format!(
        "{untold}{resources}{resources:?}{}",
        serde_json::to_string(&resources)?
    );
    assert!(!shown.contains(TYPED_NAME), "{shown}");
    let logged = logs.text();
    assert!(
        logged.contains("the terminology server answered"),
        "the lookups are logged"
    );
    assert!(!logged.contains(TYPED_NAME), "{logged}");
    Ok(())
}

#[tokio::test]
async fn an_error_that_stops_the_load_shows_no_typed_name() -> Result<(), Box<dyn Error>> {
    for status in [400, 404, 500] {
        // A server that repeats what it was asked in the text of its answer.
        let server = MockServer::start().await;
        Mock::given(path_regex("translate$"))
            .respond_with(move |request: &wiremock::Request| {
                let asked = format!("{} {}", request.url, String::from_utf8_lossy(&request.body));
                ResponseTemplate::new(status).set_body_json(json!({
                    "resourceType": "OperationOutcome",
                    "issue": [{"severity": "error", "code": "invalid", "diagnostics": asked}]
                }))
            })
            .mount(&server)
            .await;
        let client = client(&server)?;
        let map = map("EncounterClass")?;
        let source = client
            .translate(&Translation::new(map.system(), TYPED_NAME).with_concept_map(map.url()))
            .await
            .err()
            .ok_or("the server refuses")?;
        let stopped = RunError::Value(Box::new(ValueError::Server {
            url: map.url(),
            source: Box::new(source),
        }));
        let shown = ferrohealth_server::run::chain(&stopped);
        assert!(!shown.contains(TYPED_NAME), "{status}: {shown}");
    }
    Ok(())
}

#[tokio::test]
async fn the_report_names_a_code_system_only_when_somebody_knows_it() -> Result<(), Box<dyn Error>>
{
    let (stated, unknown) = (
        "http://hl7.org/fhir/sid/icd-10-nl",
        "https://example.org/fhir/Synthetica",
    );
    let mut tally = Tally::default();
    tally.add_systems(&[stated, TYPED_NAME, stated, SERVED, unknown].map(String::from));
    let counts = tally
        .systems(&Systems::default().without(stated), &Package::load()?)
        .await;
    assert_eq!(
        BTreeMap::from([
            (stated.to_owned(), 2),
            (SERVED.to_owned(), 1),
            (OTHER_SYSTEM.to_owned(), 2)
        ]),
        counts
    );
    Ok(())
}
