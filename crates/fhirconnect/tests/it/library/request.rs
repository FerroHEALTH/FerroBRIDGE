// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `carePlanStatus`: the status of a plan from what became of it.

#![expect(
    clippy::disallowed_types,
    clippy::expect_used,
    reason = "the tests' steps and wire assertions are JSON, read by test plumbing"
)]

use fhirconnect::engine::library::Library;
use fhirconnect::engine::library::request::CARE_PLAN_STATUS;
use fhirconnect::engine::library::request::Following;
use fhirconnect::engine::library::request::Standing;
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

/// Returns the latest steps of a plan of which `states` were recorded in one
/// moment, each a state of `terminology`.
fn after(terminology: &str, states: &[&str]) -> Later {
    let acts = states
        .iter()
        .map(|state| {
            Act::read(
                &json!({
                    "instruction_id": { "id": { "value": "order-1" } },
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
                },
            )
            .expect("the step reads")
        })
        .collect();
    let plan = json!({ "_type": "INSTRUCTION", "activities": [{}] });
    Request {
        composition: &plan,
        uid: "order-1",
        entry: &plan,
    }
    .later(&Acts::All(acts))
    .remove(0)
}

/// Returns the status written for `standing`.
fn status(standing: &Standing) -> Result<String, Box<dyn core::error::Error>> {
    let written = Following(standing)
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
    // Done and cancelled at once: nobody can say which.
    for both in [["532", "531"], ["528", "532"], ["533", "532"]] {
        assert_eq!("unknown", of(vec![after("openehr", &both)])?, "{both:?}");
    }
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
