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

use ferrobridge_server::etl::fhir_omop::values::{
    ServerMaps, VALUE_MAPS, ValueError, ValueMap, ValueSource,
};
use ferrobridge_term::client::Client;
use ferrobridge_term::config::{Config, RetryPolicy, WireVersion};
use ferrobridge_testkit::containers;
use omop_cdm::value::CdmDate;
use omop_cdm::vocabulary::ConceptId;
use serde_json::{Value, json};
use wiremock::matchers::path_regex;
use wiremock::{Mock, MockServer, ResponseTemplate};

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
        _date: &CdmDate,
    ) -> impl Future<Output = Result<Option<ConceptId>, ValueError>> + Send {
        let key = (map.url(), map.system().to_owned(), code.to_owned());
        std::future::ready(Ok(self.0.get(&key).copied().map(ConceptId::new)))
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
    for map in &VALUE_MAPS {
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
        containers::terminology_with_values("omop-values", &containers::V2_PACKAGES).await?;
    let client = Client::new(Config::new(server.base_url("r4").parse()?, WireVersion::R4))?;
    ServerMaps::connect(&client).await?;
    Ok(())
}
