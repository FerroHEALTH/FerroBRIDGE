// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The status of a care plan, from the later `ACTION`s of the record that
//! name it.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::Facade;
use ferrobridge_testkit::containers;
use ferrobridge_testkit::stubs::terminology;
use fhirconnect::engine::library::request::INSTRUCTION_STATES;
use fhirconnect::engine::library::request::STATES_TO_REQUEST_STATUS;
use http::Request;
use http::StatusCode;
use http::header;
use jsonwebtoken::Algorithm;
use openehr_mapping_core::composition::filled::Stated;
use serde_json::Value;
use serde_json::json;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::super::super::BASE_URL;
use super::super::super::CONTAINER;
use super::super::super::EHR_ID;
use super::super::super::Harness;
use super::super::super::VERSION_ONE;
use super::super::super::VERSION_TWO;
use super::super::super::app_over;
use super::super::super::auth::Issuer;
use super::super::super::auth::authority;
use super::super::super::auth::bearing;
use super::super::super::auth::ec_key;
use super::super::super::auth::mint;
use super::super::super::auth::secured;
use super::super::super::call;
use super::super::super::settings;
use super::super::super::stub::mount_ehr;
use super::super::super::stub::mount_read;
use super::super::super::stub::mount_version_read;
use super::super::AQL;
use super::super::SUBJECT;
use super::super::entry_update::EchoUpdate;
use super::super::entry_update::mount_version_two_read;
use super::super::entry_update::updated;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::super::result_set;
use super::Group;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::group_named;
use super::written::about;
use super::written::shipped_facade;
use crate::support::translator;

/// Whether `request` asks for the steps of an order.
fn asks_for_steps(request: &wiremock::Request) -> bool {
    String::from_utf8_lossy(&request.body).contains("CONTAINS ACTION a")
}

/// Starts a terminology server that holds the map from the instruction states
/// to a request's status, as the terminology server serves it.
async fn states() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/r4/ConceptMap/$translate"))
        .and(|request: &wiremock::Request| {
            let asked = String::from_utf8_lossy(&request.body);
            asked.contains(STATES_TO_REQUEST_STATUS) && asked.contains(INSTRUCTION_STATES)
        })
        .respond_with(|request: &wiremock::Request| {
            let asked = String::from_utf8_lossy(&request.body);
            let found = [
                ("245", "equivalent", "active"),
                ("529", "wider", "active"),
                ("530", "wider", "on-hold"),
                ("532", "equivalent", "completed"),
                ("528", "wider", "revoked"),
                ("531", "wider", "revoked"),
            ]
            .into_iter()
            .find(|(state, _, _)| asked.contains(&format!("\"{state}\"")));
            found.map_or_else(
                || terminology::translate_no_match("the map has no such state"),
                |(_, equivalence, status)| {
                    terminology::translate(
                        equivalence,
                        "http://hl7.org/fhir/request-status",
                        status,
                        status,
                    )
                },
            )
        })
        .mount(&server)
        .await;
    server
}

/// Returns `facade` asking the terminology server `server`.
fn asking(facade: Arc<Facade>, server: &MockServer) -> Result<Arc<Facade>, Box<dyn Error>> {
    let facade = Arc::into_inner(facade).ok_or("the facade has one holder")?;
    Ok(Arc::new(facade.with_translator(translator(server)?)))
}

/// Returns [`planned`] over a server that holds the map ([`states`]).
pub(super) async fn told(
    changed: impl FnOnce(&mut Value),
    steps: ResponseTemplate,
) -> Result<(Harness, MockServer), Box<dyn Error>> {
    let server = states().await;
    let harness = planned(changed, steps).await?;
    let facade = asking(harness.facade, &server)?;
    Ok((Harness { facade, ..harness }, server))
}

/// Returns the harness over a CDR that holds the group's care plan, as
/// `changed` leaves it, and answers a query for its steps with `steps`.
async fn planned(
    changed: impl FnOnce(&mut Value),
    steps: ResponseTemplate,
) -> Result<Harness, Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSCarePlan")?;
    let mut composition = composition_of(&harness, &group);
    changed(&mut composition);
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(asks_for_steps)
        .respond_with(steps)
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    Ok(harness)
}

/// Returns the row of an `ACTION` that led the plan to `state` at `time`.
pub(super) fn step(state: &str, time: &str) -> Value {
    json!([
        {
            "_type": "INSTRUCTION_DETAILS",
            "instruction_id": {
                "_type": "LOCATABLE_REF",
                "id": { "_type": "OBJECT_VERSION_ID", "value": VERSION_ONE },
                "namespace": "local",
                "type": "INSTRUCTION"
            },
            "activity_id": "activities[at0001]"
        },
        {
            "_type": "ISM_TRANSITION",
            "current_state": {
                "_type": "DV_CODED_TEXT",
                "value": "a state",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                    "code_string": state
                }
            }
        },
        { "_type": "DV_DATE_TIME", "value": time },
        "0a1b2c3d-0000-4000-8000-0000000000aa::ferrobridge.test::1",
        time,
        "532"
    ])
}

/// Returns the answer of a CDR that found `rows`.
pub(super) fn found(rows: &[Value]) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(result_set(rows))
}

/// Returns the plan a search answers and the same plan as it is read.
pub(super) async fn answered(harness: &Harness) -> Result<[Value; 2], Box<dyn Error>> {
    let (status, body) = get(harness, &format!("CarePlan?patient={SUBJECT}")).await?;
    if status != StatusCode::OK {
        return Err(format!("the search answered {status}: {body}").into());
    }
    let plan = matches(&body)
        .first()
        .map(|entry| entry["resource"].clone())
        .ok_or("a plan")?;
    let id = plan["id"].as_str().ok_or("an id")?;
    let (status, read) = get(harness, &format!("CarePlan/{id}")).await?;
    if status != StatusCode::OK {
        return Err(format!("the read answered {status}: {read}").into());
    }
    Ok([plan, read])
}

#[tokio::test]
async fn a_plan_has_the_status_its_latest_step_gives_it() -> Result<(), Box<dyn Error>> {
    let morning = "2026-12-01T09:00:00Z";
    let evening = "2026-12-01T21:00:00Z";
    for (rows, expected) in [
        (vec![], "active"),
        (vec![step("245", morning)], "active"),
        (
            vec![step("532", evening), step("245", morning)],
            "completed",
        ),
        (vec![step("531", evening), step("245", morning)], "revoked"),
        (vec![step("530", evening)], "on-hold"),
        // Booked for January, and cancelled today.
        (
            vec![step("529", "2027-01-10T09:00:00Z"), step("528", morning)],
            "revoked",
        ),
        // Completed, and reviewed later.
        (
            vec![step("245", evening), step("532", morning)],
            "completed",
        ),
    ] {
        let (harness, _server) = told(|_| {}, found(&rows)).await?;
        for plan in answered(&harness).await? {
            assert_eq!(expected, plan["status"], "{rows:?}: {plan}");
            assert_eq!("plan", plan["intent"], "{plan}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_plan_nobody_can_say_of_is_unknown() -> Result<(), Box<dyn Error>> {
    // A record that does not answer, and a step that does not read.
    for steps in [
        ResponseTemplate::new(500),
        found(&[json!([null, null, null, null, null])]),
    ] {
        let harness = planned(|_| {}, steps).await?;
        for plan in answered(&harness).await? {
            assert_eq!("unknown", plan["status"], "{plan}");
        }
    }
    // A plan of another application, which may end one without a step.
    let harness = planned(
        |composition| {
            composition["feeder_audit"] = json!({
                "_type": "FEEDER_AUDIT",
                "originating_system_audit": {
                    "_type": "FEEDER_AUDIT_DETAILS",
                    "system_id": "another.example.org"
                }
            });
        },
        found(&[]),
    )
    .await?;
    for plan in answered(&harness).await? {
        assert_eq!("unknown", plan["status"], "{plan}");
    }
    Ok(())
}

#[tokio::test]
async fn a_state_nobody_translates_leaves_the_status_unknown_and_refuses_its_update()
-> Result<(), Box<dyn Error>> {
    let harness = planned(|_| {}, found(&[step("532", "2026-12-01T21:00:00Z")])).await?;
    let [mut plan, read] = answered(&harness).await?;
    assert_eq!("unknown", plan["status"], "{plan}");
    assert_eq!("unknown", read["status"], "{read}");
    let id = plan["id"].as_str().ok_or("an id")?.to_owned();
    plan["status"] = json!("completed");
    let (status, body) = call(harness.app(), update(&id, &plan)?).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(body.to_string().contains("CarePlan.status"), "{body}");
    Ok(())
}

#[tokio::test]
async fn a_terminology_server_that_does_not_answer_is_no_unknown_status()
-> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/r4/ConceptMap/$translate"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let harness = planned(|_| {}, found(&[step("532", "2026-12-01T21:00:00Z")])).await?;
    let [plan, _] = answered(&harness).await?;
    let id = plan["id"].as_str().ok_or("an id")?;
    let harness = Harness {
        facade: asking(harness.facade, &server)?,
        ..harness
    };
    for path in [
        format!("CarePlan?patient={SUBJECT}"),
        format!("CarePlan/{id}"),
    ] {
        let (status, body) = get(&harness, &path).await?;
        assert_eq!(StatusCode::BAD_GATEWAY, status, "{path}: {body}");
        assert_eq!("transient", body["issue"][0]["code"], "{path}: {body}");
    }
    Ok(())
}

#[tokio::test]
async fn a_page_asks_once_and_a_type_without_orders_never() -> Result<(), Box<dyn Error>> {
    let asked = async |harness: &Harness| -> Result<usize, Box<dyn Error>> {
        let requests = harness.cdr.received_requests().await.ok_or("recorded")?;
        Ok(requests
            .iter()
            .filter(|request| asks_for_steps(request))
            .count())
    };
    let harness = planned(|_| {}, found(&[])).await?;
    let (status, body) = get(&harness, &format!("CarePlan?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, asked(&harness).await?);

    let harness = annex_x().await?;
    let group = group_named("EHDSCondition")?;
    let composition = composition_of(&harness, &group);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    let (status, body) = get(&harness, &format!("Condition?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(0, asked(&harness).await?);
    Ok(())
}

/// The request that sends `plan` back as the plan `id`.
pub(super) fn update(id: &str, plan: &Value) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::put(format!("/fhir/CarePlan/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(plan.to_string()))?)
}

/// The transaction that sends `plan` back as the plan `id`.
pub(super) fn update_in_bundle(id: &str, plan: &Value) -> Result<Request<Body>, Box<dyn Error>> {
    let bundle = json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{
            "fullUrl": format!("{BASE_URL}/CarePlan/{id}"),
            "resource": plan,
            "request": { "method": "PUT", "url": format!("CarePlan/{id}") }
        }]
    });
    Ok(Request::post("/fhir")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(bundle.to_string()))?)
}

// A step ended the plan, so one sent as `active` would read as `completed` all the same.
#[tokio::test]
async fn a_plan_that_ended_is_not_opened_again_by_an_update() -> Result<(), Box<dyn Error>> {
    let ended = [step("532", "2026-12-01T21:00:00Z")];
    let (harness, _server) = told(|_| {}, found(&ended)).await?;
    let [mut plan, _] = answered(&harness).await?;
    let id = plan["id"].as_str().ok_or("an id")?.to_owned();
    plan["status"] = json!("active");
    for request in [update(&id, &plan)?, update_in_bundle(&id, &plan)?] {
        let (status, body) = call(harness.app(), request).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
        let told = body.to_string();
        assert!(told.contains("CarePlan.status"), "{body}");
        assert!(told.contains("a later entry of the record"), "{body}");
    }
    let requests = harness.cdr.received_requests().await.ok_or("recorded")?;
    assert!(
        !requests.iter().any(|request| {
            request.method.as_str() == "PUT" || request.url.path().ends_with("/contribution")
        }),
        "nothing is stored"
    );
    Ok(())
}

#[tokio::test]
async fn an_update_waits_for_a_cdr_that_does_not_say_what_became_of_the_plan()
-> Result<(), Box<dyn Error>> {
    let harness = planned(|_| {}, ResponseTemplate::new(500)).await?;
    let [mut plan, _] = answered(&harness).await?;
    let id = plan["id"].as_str().ok_or("an id")?.to_owned();
    plan["status"] = json!("completed");
    for request in [update(&id, &plan)?, update_in_bundle(&id, &plan)?] {
        let (status, body) = call(harness.app(), request).await?;
        assert_eq!(StatusCode::BAD_GATEWAY, status, "{body}");
        assert!(!body.to_string().contains("CarePlan.status"), "{body}");
    }
    Ok(())
}

#[tokio::test]
async fn a_draft_of_a_step_ends_no_plan() -> Result<(), Box<dyn Error>> {
    let mut draft = step("532", "2026-12-01T21:00:00Z");
    for state in ["553", "801"] {
        draft[5] = json!(state);
        let harness = planned(|_| {}, found(&[draft.clone()])).await?;
        for plan in answered(&harness).await? {
            assert_eq!("active", plan["status"], "{state}: {plan}");
        }
    }
    // Over a finished version, whose word the query does not give.
    draft[3] = json!("0a1b2c3d-0000-4000-8000-0000000000aa::ferrobridge.test::2");
    let harness = planned(|_| {}, found(&[draft])).await?;
    for plan in answered(&harness).await? {
        assert_eq!("unknown", plan["status"], "{plan}");
    }
    Ok(())
}

/// What the plan A is of.
const WALK: &str = "Physiotherapy twice a week";

/// What the plan B is of, which stands beside A.
const SWIM: &str = "Swimming every day";

/// Puts the plan B after the plan A in `composition`.
fn beside(composition: &mut Value) -> Result<(), Box<dyn Error>> {
    let walk = composition["content"][0].to_string();
    let swim = walk.replace(WALK, SWIM);
    assert_ne!(walk, swim, "the plan says what it is of");
    composition["content"]
        .as_array_mut()
        .ok_or("the composition has content")?
        .push(swim.parse()?);
    Ok(())
}

/// Returns the step that completed the plan A, by its place.
fn walked() -> Value {
    let mut step = step("532", "2026-12-01T21:00:00Z");
    step[0]["instruction_id"]["path"] = json!("/content[1]");
    step
}

/// Returns the plan of `body` that is of `aim`.
fn plan_of(body: &Value, aim: &str) -> Result<Value, Box<dyn Error>> {
    Ok(matches(body)
        .into_iter()
        .map(|entry| &entry["resource"])
        .find(|plan| plan["description"] == aim)
        .ok_or(format!("the plan `{aim}` in {body}"))?
        .clone())
}

// Plans A and B stand in one composition, A is completed by its place, and B runs.
#[tokio::test]
async fn an_update_of_a_running_plan_never_takes_the_end_of_the_one_beside_it()
-> Result<(), Box<dyn Error>> {
    let mut held = Value::Null;
    let mut placed = Ok(());
    let (harness, _server) = told(
        |composition| {
            placed = beside(composition);
            held = composition.clone();
        },
        found(&[walked()]),
    )
    .await?;
    placed?;
    mount_version_read(&harness.cdr, VERSION_ONE, &held).await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;

    let (status, body) = get(&harness, &format!("CarePlan?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let walk = plan_of(&body, WALK)?;
    let mut swim = plan_of(&body, SWIM)?;
    assert_eq!("completed", walk["status"], "{walk}");
    assert_eq!("active", swim["status"], "{swim}");

    let id = swim["id"].as_str().ok_or("an id")?.to_owned();
    swim["description"] = json!("Swimming every other day");
    let mut request = update(&id, &swim)?;
    request
        .headers_mut()
        .insert("Prefer", "return=representation".parse()?);
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!("active", body["status"], "{body}");
    assert_eq!("Swimming every other day", body["description"], "{body}");

    mount_version_two_read(&harness, &updated(&harness).await?).await;
    let walk = walk["id"].as_str().ok_or("an id")?;
    for (id, expected) in [(id.as_str(), "active"), (walk, "completed")] {
        let (status, read) = get(&harness, &format!("CarePlan/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(expected, read["status"], "{read}");
    }
    Ok(())
}

// The bridge keeps the uid of a plan, so its own change of a completed one leaves it completed.
#[tokio::test]
async fn a_completed_plan_that_is_changed_here_stays_completed() -> Result<(), Box<dyn Error>> {
    let uid = json!({
        "_type": "HIER_OBJECT_ID",
        "value": "0a1b2c3d-0000-4000-8000-000000000101"
    });
    let mut held = Value::Null;
    let (harness, _server) = told(
        |composition| {
            composition["content"][0]["uid"] = uid.clone();
            held = composition.clone();
        },
        found(&[step("532", "2026-12-01T21:00:00Z")]),
    )
    .await?;
    mount_version_read(&harness.cdr, VERSION_ONE, &held).await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let [mut plan, _] = answered(&harness).await?;
    assert_eq!("completed", plan["status"], "{plan}");
    let id = plan["id"].as_str().ok_or("an id")?.to_owned();
    plan["description"] = json!("Physiotherapy three times a week");
    let (status, body) = call(harness.app(), update(&id, &plan)?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");

    let sent = updated(&harness).await?;
    assert_eq!(uid, sent["content"][0]["uid"], "{sent}");
    let (before, after) = (Stated::of(&held), Stated::of(&sent));
    assert_eq!(
        before.value().get("composer"),
        after.value().get("composer"),
        "the author is stated after the update only when they were before"
    );
    assert_eq!(before.start(), after.start(), "and so is the start");
    mount_version_two_read(&harness, &sent).await;
    let (status, read) = get(&harness, &format!("CarePlan/{id}")).await?;
    assert_eq!(StatusCode::OK, status, "{read}");
    assert_eq!("completed", read["status"], "{read}");
    assert_eq!(
        "Physiotherapy three times a week", read["description"],
        "{read}"
    );
    Ok(())
}

// Another application drops the completed plan A, so B stands where A stood.
#[tokio::test]
async fn a_plan_never_takes_the_end_of_one_that_is_gone() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSCarePlan")?;
    let mut before = composition_of(&harness, &group);
    beside(&mut before)?;
    let mut after = before.clone();
    after["content"]
        .as_array_mut()
        .ok_or("the composition has content")?
        .remove(0);
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(asks_for_steps)
        .respond_with(found(&[walked()]))
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    let mut row = entry_row(&after, group.archetype)?;
    row[1] = json!(VERSION_TWO);
    mount_rows(&harness.cdr, &[row]).await;
    mount_read(&harness.cdr, VERSION_TWO, &after).await;
    // Without the version the step names nobody can say whose end it was.
    for plan in answered(&harness).await? {
        assert_eq!("unknown", plan["status"], "{plan}");
    }
    mount_version_read(&harness.cdr, VERSION_ONE, &before).await;
    for plan in answered(&harness).await? {
        assert_eq!("active", plan["status"], "{plan}");
        assert_eq!(SWIM, plan["description"], "{plan}");
    }
    Ok(())
}

// A machine is the originating system of what it writes, and the bridge the feeder.
#[tokio::test]
async fn a_plan_a_machine_wrote_through_the_bridge_is_active() -> Result<(), Box<dyn Error>> {
    let key = ec_key("k1", Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    let harness = annex_x().await?;
    let group = group_named("EHDSCarePlan")?;
    mount_ehr(&harness.cdr).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(asks_for_steps)
        .respond_with(found(&[]))
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/composition")))
        .respond_with(|request: &wiremock::Request| {
            ResponseTemplate::new(201)
                .insert_header("ETag", format!("W/\"{VERSION_ONE}\""))
                .insert_header("Content-Type", "application/json")
                .set_body_bytes(request.body.clone())
        })
        .mount(&harness.cdr)
        .await;
    let mut resource = group.resource;
    resource["meta"] = json!({ "profile": [group.profile] });
    let request = Request::post("/fhir/CarePlan")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header("Prefer", "return=representation")
        .body(Body::from(resource.to_string()))?;
    let token = mint(&key, &issuer.machine_claims("system/CarePlan.c"));
    let app = secured(&harness, &authority(issuer.settings()).await);
    let (status, plan) = call(app, bearing(request, &token)).await?;
    assert_eq!(StatusCode::CREATED, status, "{plan}");
    assert_eq!("active", plan["status"], "{plan}");
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/composition"))
        .await
        .ok_or("the plan was committed")?;
    assert_ne!(
        settings().system_id,
        sent["feeder_audit"]["originating_system_audit"]["system_id"],
        "the machine is the originating system"
    );
    let uid = &sent["content"][0]["uid"];
    assert_eq!("HIER_OBJECT_ID", uid["_type"], "the plan has a uid: {sent}");
    Ok(())
}

/// Writes the resource of `group` for the patient `number` and returns it as
/// the server answers it.
async fn created(
    facade: &Arc<Facade>,
    group: &Group,
    number: &str,
) -> Result<Value, Box<dyn Error>> {
    let mut resource = about(group.resource.clone(), number);
    resource["meta"] = json!({ "profile": [group.profile] });
    let (status, body) = call(
        app_over(facade),
        Request::post(format!("/fhir/{}", group.resource_type))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .header("Prefer", "return=representation")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    if status != StatusCode::CREATED {
        return Err(format!("the create answered {status}: {body}").into());
    }
    Ok(body)
}

/// Commits an `ACTION` that carries out the order in the composition `order` of
/// the EHR `ehr`: a completed procedure of the same template.
async fn carry_out(facade: &Facade, ehr: &str, order: &str) -> Result<(), Box<dyn Error>> {
    let group = group_named("EHDSProcedure")?;
    let program = facade
        .programs()
        .by_context(group.context)
        .cloned()
        .ok_or("the context compiled")?;
    let built = ferrobridge_server::facade::engine::inbound(
        program.program(),
        program.index(),
        &serde_json::from_value(group.resource)?,
        "2026-12-01T09:00:00Z",
        &settings(),
        &fhirconnect::engine::terminology::NoTerminology,
        &fhirconnect::engine::demographics::IssuerDemographics::new(BASE_URL)?,
    )?;
    let mut composition = built.into_value().into_value();
    composition["content"][0]["items"][0]["instruction_details"] = json!({
        "_type": "INSTRUCTION_DETAILS",
        "instruction_id": {
            "_type": "LOCATABLE_REF",
            "id": { "_type": "OBJECT_VERSION_ID", "value": order },
            "namespace": "local",
            "type": "INSTRUCTION",
            "path": "/content[openEHR-EHR-INSTRUCTION.care_plan_request.v0]"
        },
        "activity_id": "activities[at0001]"
    });
    let composition = openehr_its::json::from_canonical_json::<
        openehr_rm::v1_2::composition::composition::Composition,
    >(&composition.to_string())
    .map_err(|error| format!("the step is no canonical COMPOSITION: {error}"))?;
    let commit = ferrobridge_server::facade::commit::context(
        ferrobridge_server::facade::commit::Change::Creation,
        "ferrobridge.e2e",
        program.index().template_id(),
    )?;
    let committed = facade
        .client()
        .create_composition(
            &EhrId::new(ehr)?,
            &composition,
            &commit,
            ferrobridge_server::cdr::Prefer::Minimal,
        )
        .await?;
    if !matches!(
        committed.outcome,
        openehr_its::rest::generated::ehr::client::CompositionCreateOutcome::Created { .. }
    ) {
        return Err(format!(
            "the step answered {}: {}",
            committed.upstream.status(),
            committed.upstream.body()
        )
        .into());
    }
    Ok(())
}

#[tokio::test]
async fn a_step_in_a_real_cdr_ends_the_plan_it_names() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let server = states().await;
    let facade = asking(facade, &server)?;
    let plan = created(&facade, &group_named("EHDSCarePlan")?, "SYN-PLAN").await?;
    assert_eq!("active", plan["status"], "{plan}");
    let id = plan["id"].as_str().ok_or("an id")?;
    let source = plan["meta"]["source"].as_str().ok_or("a source")?;
    let (head, order) = source.rsplit_once("/composition/").ok_or("a version")?;
    let (_, ehr) = head.rsplit_once('/').ok_or("an EHR")?;

    carry_out(&facade, ehr, order).await?;
    let (status, mut read) = call(
        app_over(&facade),
        Request::get(format!("/fhir/CarePlan/{id}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{read}");
    assert_eq!("completed", read["status"], "{read}");

    // Sent back as completed with other words, it is stored; sent as open again, it is refused.
    read["description"] = json!("Physiotherapy three times a week");
    let mut open = read.clone();
    open["status"] = json!("active");
    for (request, expected) in [
        (update(id, &read)?, StatusCode::OK),
        (update_in_bundle(id, &read)?, StatusCode::OK),
        (update(id, &open)?, StatusCode::UNPROCESSABLE_ENTITY),
        (
            update_in_bundle(id, &open)?,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let (status, body) = call(app_over(&facade), request).await?;
        assert_eq!(expected, status, "{body}");
    }
    let (_, still) = call(
        app_over(&facade),
        Request::get(format!("/fhir/CarePlan/{id}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!("completed", still["status"], "{still}");
    assert_eq!(read["description"], still["description"], "{still}");
    Ok(())
}
