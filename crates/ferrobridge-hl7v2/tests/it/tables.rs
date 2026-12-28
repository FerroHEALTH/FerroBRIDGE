// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A terminology stub answering `$translate`, alone or in a `batch`, from the
//! table maps of the guide and of FerroBRIDGE's value package, as a server
//! loaded with both does.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::Duration;

use ferrobridge_hl7v2::map::terminology::Terminology;
use ferrobridge_term::client::Client;
use ferrobridge_term::config::{Config, RetryPolicy, WireVersion};
use ferrobridge_testkit::stubs::terminology;
use wiremock::{MockServer, Request, Respond, ResponseTemplate};

use crate::support;

/// A `$translate` question: the table map's url, the source system, the code
/// and the target system.
type Question = (String, String, String, String);

/// One target of a table map row: its equivalence, code and display.
type Answer = (String, String, String);

/// A terminology server loaded with table maps: it answers `$translate` from
/// the `ConceptMap` the request names, by source system, code and target
/// system, and with `reverse` from the targets back to the source codes
/// (<https://hl7.org/fhir/R4/conceptmap-operation-translate.html>).
#[derive(Debug, Clone, Default)]
pub(crate) struct PackageTables {
    answers: BTreeMap<Question, Vec<Answer>>,
    reversed: BTreeMap<Question, Vec<Answer>>,
    shape: ReverseShape,
}

/// How the stub reports a `reverse` match.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum ReverseShape {
    /// `concept` is the code mapped to the sent one, the translation outcome
    /// R4 `$translate` names (`match.concept`).
    #[default]
    Outcome,
    /// `concept` is the sent code and `sourceConcept` the code mapped to it,
    /// the match as the map states it (tx-ecosystem `translate-reverse-r4`).
    AsMapStates,
    /// `concept` is the sent code and nothing else: no outcome at all.
    SentOnly,
}

impl PackageTables {
    /// Reads every `ConceptMap-table-*.json` of `packages`.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(crate) fn load(packages: &[&Path]) -> Result<Self, Box<dyn Error>> {
        let mut answers: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut reversed: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for entry in packages
            .iter()
            .map(fs::read_dir)
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
        {
            let path = entry?.path();
            let is_table = path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("ConceptMap-table-"));
            if !is_table {
                continue;
            }
            let map: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
            let url = map["url"].as_str().unwrap_or_default().to_owned();
            for group in map["group"].as_array().into_iter().flatten() {
                let source = group["source"].as_str().unwrap_or_default();
                let target = group["target"].as_str().unwrap_or_default();
                for element in group["element"].as_array().into_iter().flatten() {
                    let code = element["code"].as_str().unwrap_or_default();
                    let slot = answers
                        .entry((
                            url.clone(),
                            source.to_owned(),
                            code.to_owned(),
                            target.to_owned(),
                        ))
                        .or_default();
                    let display = element["display"].as_str().unwrap_or_default();
                    for found in element["target"].as_array().into_iter().flatten() {
                        let equivalence = found["equivalence"].as_str().unwrap_or_default();
                        let found_code = found["code"].as_str().unwrap_or_default();
                        slot.push((
                            equivalence.to_owned(),
                            found_code.to_owned(),
                            found["display"].as_str().unwrap_or_default().to_owned(),
                        ));
                        reversed
                            .entry((
                                url.clone(),
                                target.to_owned(),
                                found_code.to_owned(),
                                source.to_owned(),
                            ))
                            .or_default()
                            .push((equivalence.to_owned(), code.to_owned(), display.to_owned()));
                    }
                }
            }
        }
        Ok(Self {
            answers,
            reversed,
            shape: ReverseShape::Outcome,
        })
    }

    /// Reports each `reverse` match in `shape`.
    pub(crate) const fn with_reverse_shape(mut self, shape: ReverseShape) -> Self {
        self.shape = shape;
        self
    }

    /// Leaves out the table map `id`, as a server that does not hold it.
    pub(crate) fn without(mut self, id: &str) -> Self {
        let url = format!("http://hl7.org/fhir/uv/v2mappings/ConceptMap/{id}");
        self.answers.retain(|question, _| question.0 != url);
        self
    }

    /// Mounts the stub on a new server and returns a client of it.
    pub(crate) async fn serve(&self) -> Result<(MockServer, Terminology), Box<dyn Error>> {
        let server = MockServer::builder()
            .disable_request_recording()
            .start()
            .await;
        support::mount_translate(&server, self.clone()).await;
        let config = Config::new(format!("{}/r4", server.uri()).parse()?, WireVersion::R4)
            .with_timeout(Duration::from_secs(30))
            .with_retry(RetryPolicy {
                max_attempts: 1,
                initial_backoff: Duration::from_millis(1),
                max_backoff: Duration::from_millis(1),
            });
        Ok((server, Terminology::new(Client::new(config)?)))
    }
}

impl Respond for PackageTables {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        support::answer_each(request, |body| self.reply(body))
    }
}

impl PackageTables {
    /// Returns the `Parameters` answering the `$translate` `Parameters` `body`.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn reply(&self, body: &serde_json::Value) -> serde_json::Value {
        let parameter = |name: &str| {
            body["parameter"]
                .as_array()
                .and_then(|parameters| {
                    parameters
                        .iter()
                        .find(|parameter| parameter["name"] == name)
                        .and_then(|parameter| {
                            ["valueUri", "valueCode", "valueString"]
                                .iter()
                                .find_map(|kind| parameter[*kind].as_str())
                        })
                })
                .unwrap_or_default()
                .to_owned()
        };
        let target = parameter("targetsystem");
        let key = (
            parameter("url"),
            parameter("system"),
            parameter("code"),
            target.clone(),
        );
        // A target with no code (an `unmatched` row) is no match, and a
        // target with no display carries none: FHIR R4 refuses an empty string.
        let reverse = body["parameter"].as_array().is_some_and(|parameters| {
            parameters.iter().any(|parameter| {
                parameter["name"] == "reverse" && parameter["valueBoolean"] == true
            })
        });
        let index = if reverse {
            &self.reversed
        } else {
            &self.answers
        };
        let matches: Vec<serde_json::Value> = index
            .get(&key)
            .into_iter()
            .flatten()
            .filter(|(_, code, _)| !code.is_empty())
            .map(|(equivalence, code, display)| {
                let mut coding = serde_json::json!({"system": target, "code": code});
                if !display.is_empty() {
                    coding["display"] = serde_json::Value::from(display.as_str());
                }
                let sent = serde_json::json!({"system": key.1, "code": key.2});
                let equivalence =
                    serde_json::json!({"name": "equivalence", "valueCode": equivalence});
                let parts = match (reverse, self.shape) {
                    (true, ReverseShape::AsMapStates) => vec![
                        equivalence,
                        serde_json::json!({"name": "concept", "valueCoding": sent}),
                        serde_json::json!({"name": "sourceConcept", "valueCoding": coding}),
                    ],
                    (true, ReverseShape::SentOnly) => vec![
                        equivalence,
                        serde_json::json!({"name": "concept", "valueCoding": sent}),
                    ],
                    _ => vec![
                        equivalence,
                        serde_json::json!({"name": "concept", "valueCoding": coding}),
                    ],
                };
                serde_json::json!({"name": "match", "part": parts})
            })
            .collect();
        if matches.is_empty() {
            return support::no_match("the table map holds no such code");
        }
        let mut parameter = vec![serde_json::json!({"name": "result", "valueBoolean": true})];
        parameter.extend(matches);
        terminology::parameters_resource(&parameter)
    }
}
