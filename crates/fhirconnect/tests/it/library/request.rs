// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `carePlanStatus`: the status of a plan from what became of it.

#![expect(
    clippy::disallowed_types,
    clippy::expect_used,
    reason = "the tests' steps and wire assertions are JSON, read by test plumbing"
)]

use core::fmt;
use std::collections::BTreeMap;

use fhir_types::r4::coding::Coding;
use fhir_types::r4::operations::concept_map_translate::ConceptMapTranslateRequest;
use fhir_types::r4::operations::concept_map_translate::ConceptMapTranslateResponse;
use fhir_types::r4::operations::concept_map_translate::ConceptMapTranslateResponseMatch;
use fhir_types::r4::primitives::Boolean;
use fhir_types::r4::primitives::Code;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::library::request::CARE_PLAN_STATUS;
use fhirconnect::engine::library::request::Following;
use fhirconnect::engine::library::request::INSTRUCTION_STATES;
use fhirconnect::engine::library::request::STATES_TO_REQUEST_STATUS;
use fhirconnect::engine::library::request::Standing;
use fhirconnect::engine::terminology::NoTerminology;
use fhirconnect::engine::terminology::Terminology;
use fhirconnect::engine::terminology::TerminologyError;
use fhirconnect::engine::traverse::functions::MappingCodeError;
use fhirconnect::engine::traverse::functions::MappingFunctions;
use fhirconnect::engine::traverse::functions::Ports;
use openehr_mapping_core::steps::Act;
use openehr_mapping_core::steps::Acts;
use openehr_mapping_core::steps::Later;
use openehr_mapping_core::steps::Request;
use openehr_mapping_core::steps::Source;
use serde_json::json;

use super::element;

/// The version of the plan. A link that names no version is a guess, and a guess never ends a
/// plan ([`openehr_mapping_core::steps`]).
const ORDER: &str = "order-1::cdr.example.org::1";

/// Returns the latest steps of a plan of which `states` were recorded in one
/// moment, each a state of `terminology`.
fn after(terminology: &str, states: &[&str]) -> Later {
    let acts = states
        .iter()
        .map(|state| {
            Act::read(
                &json!({
                    "instruction_id": { "id": { "value": ORDER } },
                    "activity_id": "activities[at0001]"
                }),
                &json!({ "current_state": { "defining_code": {
                    "terminology_id": { "value": terminology },
                    "code_string": state
                }}}),
                &json!({ "_type": "DV_DATE_TIME", "value": "2026-12-01T09:00:00Z" }),
                Source {
                    version: "action-1",
                    committed: None,
                    draft: false,
                },
            )
            .expect("the step reads")
        })
        .collect();
    let plan = json!({ "_type": "INSTRUCTION", "activities": [{}] });
    Request {
        composition: &plan,
        uid: ORDER,
        entry: &plan,
    }
    .later(&Acts::All(acts), &BTreeMap::new())
    .remove(0)
}

/// The rows of the map the terminology server holds.
const ROWS: [(&str, &str, &str); 9] = [
    ("524", "wider", "active"),
    ("526", "wider", "active"),
    ("529", "wider", "active"),
    ("245", "equivalent", "active"),
    ("527", "wider", "on-hold"),
    ("530", "wider", "on-hold"),
    ("532", "equivalent", "completed"),
    ("528", "wider", "revoked"),
    ("531", "wider", "revoked"),
];

/// A terminology server that holds [`ROWS`].
#[derive(Debug)]
struct States;

impl Terminology for States {
    fn translate(
        &self,
        request: &ConceptMapTranslateRequest,
    ) -> Result<ConceptMapTranslateResponse, TerminologyError> {
        let uri = |uri: &Option<fhir_types::r4::primitives::Uri>| {
            uri.as_ref().and_then(|uri| uri.value.clone())
        };
        assert_eq!(
            Some(STATES_TO_REQUEST_STATUS),
            uri(&request.url).as_deref(),
            "the map"
        );
        assert_eq!(
            Some(INSTRUCTION_STATES),
            uri(&request.system).as_deref(),
            "the system"
        );
        let code = request.code.as_ref().and_then(|code| code.value.as_deref());
        let row = ROWS.iter().find(|(state, _, _)| Some(*state) == code);
        Ok(ConceptMapTranslateResponse {
            result: Boolean {
                value: Some(row.is_some()),
                ..Boolean::default()
            },
            r#match: row
                .iter()
                .map(
                    |(_, equivalence, status)| ConceptMapTranslateResponseMatch {
                        equivalence: Some(Code::from(*equivalence)),
                        concept: Some(Coding {
                            code: Some(Code::from(*status)),
                            ..Coding::default()
                        }),
                        ..ConceptMapTranslateResponseMatch::default()
                    },
                )
                .collect(),
            ..ConceptMapTranslateResponse::default()
        })
    }
}

/// A terminology server that does not answer.
#[derive(Debug)]
struct Silent;

impl Terminology for Silent {
    fn translate(
        &self,
        _request: &ConceptMapTranslateRequest,
    ) -> Result<ConceptMapTranslateResponse, TerminologyError> {
        Err(TerminologyError::Upstream {
            source: Box::new(fmt::Error),
        })
    }
}

/// Returns the status written for `standing` with [`States`] to ask.
fn status(standing: &Standing) -> Result<String, Box<dyn core::error::Error>> {
    status_by(&States, standing)
}

/// Returns the status written for `standing` with `terminology` to ask.
fn status_by(
    terminology: &dyn Terminology,
    standing: &Standing,
) -> Result<String, Box<dyn core::error::Error>> {
    let written = Following {
        standing,
        terminology,
    }
    .to_fhir(CARE_PLAN_STATUS, &Ports::new())?
    .ok_or("a status")?;
    Ok(written
        .get("status")
        .and_then(fhir_types::codec::Value::as_str)
        .ok_or("a code")?
        .to_owned())
}

#[test]
fn each_state_of_the_latest_step_has_its_status() -> Result<(), Box<dyn core::error::Error>> {
    for (state, expected) in [
        ("524", "active"),
        ("526", "active"),
        ("529", "active"),
        ("245", "active"),
        ("527", "on-hold"),
        ("530", "on-hold"),
        ("532", "completed"),
        ("528", "revoked"),
        ("531", "revoked"),
        ("533", "unknown"),
        ("999", "unknown"),
    ] {
        for own in [true, false] {
            let standing = Standing {
                own,
                later: vec![after("openehr", &[state])],
            };
            assert_eq!(expected, status(&standing)?, "{state}, own {own}");
        }
    }
    let local = Standing {
        own: true,
        later: vec![after("local", &["532"])],
    };
    assert_eq!("unknown", status(&local)?, "a code of another terminology");
    Ok(())
}

#[test]
fn no_step_says_active_only_of_an_order_written_here() -> Result<(), Box<dyn core::error::Error>> {
    for (own, later, expected) in [
        (true, vec![Later::NoneFound], "active"),
        (false, vec![Later::NoneFound], "unknown"),
        (true, vec![Later::Unknown], "unknown"),
        (true, Vec::new(), "unknown"),
    ] {
        assert_eq!(
            expected,
            status(&Standing {
                own,
                later: later.clone()
            })?,
            "own {own}, {later:?}"
        );
    }
    let alone = Library
        .to_fhir(CARE_PLAN_STATUS, &Ports::new())?
        .ok_or("a status")?;
    assert_eq!(element(json!({ "status": "unknown" })), alone);
    Ok(())
}

#[test]
fn a_plan_stands_while_one_activity_does_and_an_end_wins_in_one_moment()
-> Result<(), Box<dyn core::error::Error>> {
    let of = |later: Vec<Later>| status(&Standing { own: true, later });
    let done = after("openehr", &["532"]);
    let aborted = after("openehr", &["531"]);
    assert_eq!("active", of(vec![done.clone(), Later::NoneFound])?);
    assert_eq!("completed", of(vec![done.clone(), done.clone()])?);
    assert_eq!("revoked", of(vec![done.clone(), aborted])?);
    assert_eq!("unknown", of(vec![done, Later::Unknown])?);
    let expired = after("openehr", &["533"]);
    assert_eq!("active", of(vec![expired.clone(), Later::NoneFound])?);
    assert_eq!(
        "unknown",
        of(vec![expired.clone(), after("openehr", &["532"])])?
    );
    assert_eq!("unknown", of(vec![expired, after("openehr", &["528"])])?);
    assert_eq!("completed", of(vec![after("openehr", &["245", "532"])])?);
    assert_eq!("revoked", of(vec![after("openehr", &["530", "531"])])?);
    // RM EHR 1.1.0, §The Standard Instruction State Machine: an expired order
    // may still be found completed, and a completed one is at its end.
    assert_eq!("completed", of(vec![after("openehr", &["533", "532"])])?);
    // Done and cancelled at once: nobody can say which.
    for both in [["532", "531"], ["528", "532"]] {
        assert_eq!("unknown", of(vec![after("openehr", &both)])?, "{both:?}");
    }
    Ok(())
}

#[test]
fn on_hold_beside_a_state_the_map_does_not_know_is_unknown()
-> Result<(), Box<dyn core::error::Error>> {
    let of = |later: Vec<Later>| status(&Standing { own: true, later });
    let postponed = after("openehr", &["527"]);
    for unmapped in ["533", "999"] {
        let beside = after("openehr", &[unmapped]);
        assert_eq!(
            "unknown",
            of(vec![postponed.clone(), beside])?,
            "{unmapped}"
        );
        assert_eq!(
            "unknown",
            of(vec![after("openehr", &["527", unmapped])])?,
            "{unmapped} in one moment"
        );
    }
    let suspended = after("openehr", &["530"]);
    let done = after("openehr", &["532"]);
    assert_eq!("on-hold", of(vec![postponed, suspended, done])?);
    Ok(())
}

#[test]
fn a_status_has_no_place_in_the_archetype() {
    let refused = Library.to_openehr(
        CARE_PLAN_STATUS,
        &element(json!({ "resourceType": "CarePlan", "status": "active" })),
    );
    assert!(
        matches!(refused, Err(MappingCodeError::Refused { .. })),
        "{refused:?}"
    );
}

#[test]
fn a_state_nobody_translates_is_unknown_and_a_server_that_fails_is_a_failure()
-> Result<(), Box<dyn core::error::Error>> {
    let completed = Standing {
        own: true,
        later: vec![after("openehr", &["532"])],
    };
    assert_eq!("unknown", status_by(&NoTerminology, &completed)?);
    let refused = Following {
        standing: &completed,
        terminology: &Silent,
    }
    .to_fhir(CARE_PLAN_STATUS, &Ports::new());
    assert!(
        matches!(refused, Err(MappingCodeError::Translation { map, .. }) if map == STATES_TO_REQUEST_STATUS),
        "{refused:?}"
    );
    // No step, no question.
    let unbegun = Standing {
        own: true,
        later: vec![Later::NoneFound],
    };
    assert_eq!("active", status_by(&Silent, &unbegun)?);
    Ok(())
}

#[test]
fn every_function_that_reads_no_order_is_the_one_of_the_library() {
    let standing = Standing::default();
    let following = Following {
        standing: &standing,
        terminology: &NoTerminology,
    };
    let one = [element(json!("one"))];
    for code in Library::codes() {
        assert_eq!(
            Library.takes_whole_list(code),
            following.takes_whole_list(code),
            "{code} takes the list"
        );
        assert_eq!(
            Library.chosen(code, &one, &one[0]),
            following.chosen(code, &one, &one[0]),
            "{code} chooses"
        );
        assert_eq!(
            Library.leaves_one_to_the_cell(code),
            following.leaves_one_to_the_cell(code),
            "{code} leaves one entry"
        );
        assert_eq!(Library.reads(code), following.reads(code), "{code} reads");
        assert_eq!(Library.joins(code), following.joins(code), "{code} joins");
        assert_eq!(
            Library.join(code, None, &one).ok(),
            following.join(code, None, &one).ok(),
            "what {code} joins"
        );
    }
}
