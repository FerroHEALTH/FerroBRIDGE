// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The four party resources on the wire, over a `wiremock` Demographic API
//! (ITS-REST 1.1.0 Demographic API, DEVELOPMENT).
//!
//! `Patient`, `Practitioner`, `PractitionerRole` and `Organization` are served
//! from the party contexts under `tests/it/fixtures_demographic`, over the
//! testkit's synthetic party templates. The id is the party's
//! `versioned_object_uid` and `meta.versionId` its version tree id; every
//! status the Demographic API documents reaches the caller through the
//! facade's status table. No specification governs a party context: our own
//! design.

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::programs;
use ferrobridge_server::facade::programs::LoadError;
use ferrobridge_server::identity::store::MemoryStore;
use http::Request;
use http::StatusCode;
use http::header;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::app_over;
use super::call;
use super::handle;
use super::settings;

/// The demographic fixture mapping set.
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/fixtures_demographic");

/// The object id of the synthetic party every case reads or writes.
pub(super) const UID: &str = "a1b2c3d4-0000-4000-8000-000000000001";

/// The creating system of every version.
const SYSTEM: &str = "synthetic.example";

/// Returns the `OBJECT_VERSION_ID` of version `tree` of the party.
pub(super) fn version(tree: u32) -> String {
    format!("{UID}::{SYSTEM}::{tree}")
}

/// Returns the canonical `PARTY` of `class` and `template` the CDR holds,
/// with `name` on its identity and `id` on its details identifier.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn party(class: &str, concept: &str, template: &str, name: &str, tree: u32) -> serde_json::Value {
    serde_json::json!({
        "_type": class,
        "name": {"_type": "DV_TEXT", "value": "Synthetic party"},
        "archetype_node_id": format!("openEHR-DEMOGRAPHIC-{class}.{concept}.v1"),
        "uid": {"_type": "OBJECT_VERSION_ID", "value": version(tree)},
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": {"_type": "ARCHETYPE_ID", "value": format!("openEHR-DEMOGRAPHIC-{class}.{concept}.v1")},
            "template_id": {"_type": "TEMPLATE_ID", "value": template},
            "rm_version": "1.1.0"
        },
        "identities": [{
            "_type": "PARTY_IDENTITY",
            "name": {"_type": "DV_TEXT", "value": "Identity"},
            "archetype_node_id": "at0003",
            "details": {
                "_type": "ITEM_TREE",
                "name": {"_type": "DV_TEXT", "value": "Identity details"},
                "archetype_node_id": "at0004",
                "items": [{
                    "_type": "ELEMENT",
                    "name": {"_type": "DV_TEXT", "value": "Name"},
                    "archetype_node_id": "at0005",
                    "value": {"_type": "DV_TEXT", "value": name}
                }]
            }
        }]
    })
}

/// Returns the synthetic `PERSON` at version `tree`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn person(tree: u32) -> serde_json::Value {
    party(
        "PERSON",
        "ferrobridge_person",
        "ferrobridge.person.v1",
        "Synthetic Person",
        tree,
    )
}

/// Returns a synthetic `Patient` with a name.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn patient() -> serde_json::Value {
    serde_json::json!({
        "resourceType": "Patient",
        "identifier": [{"system": crate::support::PATIENT_SYSTEM, "value": "synthetic-1"}],
        "name": [{"text": "Synthetic Person"}]
    })
}

/// Returns the stub CDR and a facade over the demographic fixture set, with
/// `[cdr] demographic` on.
pub(super) async fn harness() -> Result<(MockServer, Arc<Facade>), Box<dyn Error>> {
    harness_with(settings()).await
}

/// Returns the stub CDR and a facade over the demographic fixture set that
/// runs with `facade_settings`, with `[cdr] demographic` on.
pub(super) async fn harness_with(
    facade_settings: ferrobridge_server::facade::Settings,
) -> Result<(MockServer, Arc<Facade>), Box<dyn Error>> {
    let (cdr, facade) = facade_over(facade_settings).await?;
    Ok((cdr, Arc::new(facade)))
}

/// Returns the stub CDR and the facade over the demographic fixture set that
/// runs with `facade_settings`, unshared so a case can configure it further,
/// asking the identity source the stub CDR also serves.
pub(super) async fn facade_over(
    facade_settings: ferrobridge_server::facade::Settings,
) -> Result<(MockServer, Facade), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    let facade_settings = crate::support::served_identity(&cdr, facade_settings).await;
    for (id, opt) in [
        (
            "ferrobridge.person.v1",
            ferrobridge_testkit::fixtures::PERSON_OPT,
        ),
        (
            "ferrobridge.organisation.v1",
            ferrobridge_testkit::fixtures::ORGANISATION_OPT,
        ),
        (
            "ferrobridge.role.v1",
            ferrobridge_testkit::fixtures::ROLE_OPT,
        ),
    ] {
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!("/definition/template/adl1.4/{id}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("Content-Type", "application/xml")
                    .set_body_string(opt),
            )
            .mount(&cdr)
            .await;
    }
    let client = demographic_client(&cdr, true)?;
    let set = programs::read_set(std::path::Path::new(FIXTURES))?;
    let templates = programs::fetch_templates(std::slice::from_ref(&set), &client, None).await?;
    let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
    crate::conform::checked(&cdr, &compiled).await;
    programs::check_parties(&compiled, true)?;
    let store = Arc::new(MemoryStore::default());
    Ok((
        cdr,
        Facade::new(compiled, handle(&store), client, facade_settings),
    ))
}

/// Returns a client for `cdr` with `[cdr] demographic` set as `on`.
fn demographic_client(cdr: &MockServer, on: bool) -> Result<CdrClient, Box<dyn Error>> {
    let base = format!("{}/", cdr.uri()).parse()?;
    Ok(CdrClient::new(&CdrConfig::new(base).with_demographic(on))?)
}

/// Mounts `GET /demographic/person/{uid}` answering `200` with `body`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn mount_person(cdr: &MockServer, uid: &str, body: &serde_json::Value, tree: u32) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!("/demographic/person/{uid}")))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/json")
                .insert_header("ETag", format!("\"{}\"", version(tree)))
                .set_body_json(body),
        )
        .mount(cdr)
        .await;
}

/// Returns an openEHR error answer with `status`, carrying `etag` when given.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn refusal(status: u16, etag: Option<&str>) -> ResponseTemplate {
    let answer = ResponseTemplate::new(status)
        .insert_header("Content-Type", "application/json")
        .set_body_json(serde_json::json!({"message": "synthetic refusal", "validationErrors": ["synthetic detail"]}));
    match etag {
        Some(tag) => answer.insert_header("ETag", tag),
        None => answer,
    }
}

/// Sends a request with a FHIR JSON body.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn with_body(
    method: http::Method,
    uri: &str,
    body: &serde_json::Value,
) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(body.to_string()))?)
}

#[tokio::test]
async fn the_statement_declares_the_party_types_as_development() -> Result<(), Box<dyn Error>> {
    let (_cdr, facade) = harness().await?;
    let (status, body) = call(
        app_over(&facade),
        Request::get("/fhir/metadata").body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let resources = body["rest"][0]["resource"]
        .as_array()
        .ok_or("the statement lists resources")?;
    for wanted in [
        "Organization",
        "Patient",
        "Practitioner",
        "PractitionerRole",
    ] {
        let entry = resources
            .iter()
            .find(|entry| entry["type"] == wanted)
            .ok_or(format!("{wanted} is declared"))?;
        let codes: Vec<&str> = entry["interaction"]
            .as_array()
            .ok_or("interactions")?
            .iter()
            .filter_map(|interaction| interaction["code"].as_str())
            .collect();
        assert_eq!(
            codes,
            [
                "read",
                "vread",
                "history-instance",
                "create",
                "update",
                "delete"
            ],
            "{wanted}"
        );
        assert!(
            entry.get("searchParam").is_none(),
            "{wanted} offers no search"
        );
        let documentation = entry["documentation"].as_str().unwrap_or_default();
        assert!(
            documentation.contains("ITS-REST 1.1.0 Demographic API, DEVELOPMENT"),
            "{wanted}: {documentation}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_patient_creates_a_person() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/demographic/person"))
        .respond_with(
            ResponseTemplate::new(204).insert_header("ETag", format!("\"{}\"", version(1))),
        )
        .mount(&cdr)
        .await;
    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Patient", &patient())?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(body["id"], UID);
    assert_eq!(body["meta"]["versionId"], "1");
    assert_eq!(body["name"][0]["text"], "Synthetic Person");
    let requests = cdr.received_requests().await.unwrap_or_default();
    let sent = requests
        .iter()
        .find(|request| request.url.path() == "/demographic/person")
        .ok_or("the CDR received the person")?;
    let sent: serde_json::Value = serde_json::from_slice(&sent.body)?;
    assert_eq!(sent["_type"], "PERSON");
    assert!(sent["identities"].is_array(), "{sent}");
    assert_eq!(
        sent["archetype_details"]["template_id"]["value"],
        "ferrobridge.person.v1"
    );
    assert!(sent.get("category").is_none(), "{sent}");
    Ok(())
}

#[tokio::test]
async fn a_patient_reads_from_its_person() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    mount_person(&cdr, UID, &person(2), 2).await;
    let (status, body) = call(
        app_over(&facade),
        Request::get(format!("/fhir/Patient/{UID}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(body["resourceType"], "Patient");
    assert_eq!(body["id"], UID);
    assert_eq!(body["meta"]["versionId"], "2");
    assert_eq!(body["name"][0]["text"], "Synthetic Person");
    Ok(())
}

#[tokio::test]
async fn one_person_reads_as_a_practitioner_under_the_same_id() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    mount_person(&cdr, UID, &person(1), 1).await;
    let (status, body) = call(
        app_over(&facade),
        Request::get(format!("/fhir/Practitioner/{UID}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(body["resourceType"], "Practitioner");
    assert_eq!(body["id"], UID);
    Ok(())
}

#[tokio::test]
async fn a_patient_vreads_one_version() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    mount_person(&cdr, UID, &person(2), 2).await;
    mount_person(&cdr, &version(1), &person(1), 1).await;
    let (status, body) = call(
        app_over(&facade),
        Request::get(format!("/fhir/Patient/{UID}/_history/1")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(body["meta"]["versionId"], "1");
    Ok(())
}

/// Mounts the two versions of the person and the revision history that lists them.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn mount_two_versions(cdr: &MockServer) {
    mount_person(cdr, &version(1), &person(1), 1).await;
    mount_person(cdr, &version(2), &person(2), 2).await;
    let audit = serde_json::json!({
        "_type": "AUDIT_DETAILS",
        "system_id": SYSTEM,
        "time_committed": {"_type": "DV_DATE_TIME", "value": "2026-10-19T08:00:00Z"},
        "change_type": {"_type": "DV_CODED_TEXT", "value": "creation", "defining_code": {"_type": "CODE_PHRASE", "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"}, "code_string": "249"}},
        "committer": {"_type": "PARTY_SELF"}
    });
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/demographic/versioned_party/{UID}/revision_history"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/json")
                .set_body_json(serde_json::json!({
                    "_type": "REVISION_HISTORY",
                    "items": [
                        {"_type": "REVISION_HISTORY_ITEM", "version_id": {"_type": "OBJECT_VERSION_ID", "value": version(1)}, "audits": [audit]},
                        {"_type": "REVISION_HISTORY_ITEM", "version_id": {"_type": "OBJECT_VERSION_ID", "value": version(2)}, "audits": [audit]}
                    ]
                })),
        )
        .mount(cdr)
        .await;
}

#[tokio::test]
async fn a_patient_lists_its_history() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    mount_two_versions(&cdr).await;
    let (status, body) = call(
        app_over(&facade),
        Request::get(format!("/fhir/Patient/{UID}/_history")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(body["type"], "history");
    assert_eq!(body["total"], 2);
    assert_eq!(body["entry"][0]["resource"]["meta"]["versionId"], "2");
    assert_eq!(body["entry"][0]["request"]["method"], "PUT");
    assert_eq!(body["entry"][1]["resource"]["meta"]["versionId"], "1");
    assert_eq!(body["entry"][1]["request"]["method"], "POST");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_patient_updates_over_the_version_if_match_names() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    mount_person(&cdr, UID, &person(1), 1).await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(format!("/demographic/person/{UID}")))
        .and(matchers::header(
            "If-Match",
            format!("\"{}\"", version(1)).as_str(),
        ))
        .respond_with(
            ResponseTemplate::new(204).insert_header("ETag", format!("\"{}\"", version(2))),
        )
        .mount(&cdr)
        .await;
    let mut resource = patient();
    resource["id"] = serde_json::Value::from(UID);
    let mut request = with_body(
        http::Method::PUT,
        &format!("/fhir/Patient/{UID}"),
        &resource,
    )?;
    request
        .headers_mut()
        .insert(header::IF_MATCH, http::HeaderValue::from_static("W/\"1\""));
    let (status, body) = call(app_over(&facade), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(body["meta"]["versionId"], "2");
    Ok(())
}

/// R4 http.html, `concurrency`: a colleague corrected the person since, so the version the
/// sender names is not the latest and the correction is not deleted. A batch entry names it
/// in `request.ifMatch` (`Bundle.entry.request.ifMatch`).
#[tokio::test]
async fn a_person_is_deleted_only_in_the_version_if_match_names() -> Result<(), Box<dyn Error>> {
    for (tag, deleted) in [("W/\"2\"", false), ("W/\"3\"", true)] {
        for is_batch in [false, true] {
            let (cdr, facade) = harness().await?;
            mount_person(&cdr, UID, &person(3), 3).await;
            Mock::given(matchers::method("DELETE"))
                .respond_with(ResponseTemplate::new(204))
                .mount(&cdr)
                .await;
            let request = if is_batch {
                let mut entry = super::batch::entry("DELETE", &format!("Patient/{UID}"), None);
                entry["request"]["ifMatch"] = serde_json::json!(tag);
                let batch = super::batch::batch_of(&[entry]);
                with_body(http::Method::POST, "/fhir", &batch)?
            } else {
                Request::delete(format!("/fhir/Patient/{UID}"))
                    .header(header::IF_MATCH, tag)
                    .body(Body::empty())?
            };
            let (status, body) = call(app_over(&facade), request).await?;
            let expected = if deleted {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::PRECONDITION_FAILED
            };
            if is_batch {
                assert_eq!(
                    vec![expected.to_string()],
                    super::batch::statuses(&body),
                    "{tag}: {body}"
                );
            } else {
                assert_eq!(expected, status, "{tag}: {body}");
            }
            let asked = cdr.received_requests().await.unwrap_or_default();
            assert_eq!(
                deleted,
                asked
                    .iter()
                    .any(|request| request.method == http::Method::DELETE),
                "{tag}, {is_batch}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_patient_deletes_its_latest_version() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    mount_person(&cdr, UID, &person(1), 1).await;
    Mock::given(matchers::method("DELETE"))
        .and(matchers::path(format!(
            "/demographic/person/{}",
            version(1)
        )))
        .respond_with(ResponseTemplate::new(204))
        .mount(&cdr)
        .await;
    let (status, body) = call(
        app_over(&facade),
        Request::delete(format!("/fhir/Patient/{UID}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::NO_CONTENT, status, "{body}");
    // RM Common IM, Logical Deletion: a delete commits a version whose lifecycle state is
    // `deleted` (523), and its audit's change type is `deleted` (523).
    let requests = cdr.received_requests().await.unwrap_or_default();
    let sent = requests
        .iter()
        .find(|request| request.method.as_str() == "DELETE")
        .ok_or("the CDR received the delete")?;
    let version = sent
        .headers
        .get("openehr-version")
        .and_then(|value| value.to_str().ok())
        .ok_or("the delete carries openehr-version")?;
    assert!(
        version.contains("lifecycle_state.code_string=\"523\""),
        "{version}"
    );
    let audit = sent
        .headers
        .get("openehr-audit-details")
        .and_then(|value| value.to_str().ok())
        .ok_or("the delete carries openehr-audit-details")?;
    assert!(audit.contains("change_type.code_string=\"523\""), "{audit}");
    Ok(())
}

#[tokio::test]
async fn a_party_of_another_template_is_not_found() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    let other = party(
        "PERSON",
        "ferrobridge_person",
        "another.template.v1",
        "Synthetic Person",
        1,
    );
    mount_person(&cdr, UID, &other, 1).await;
    let (status, body) = call(
        app_over(&facade),
        Request::get(format!("/fhir/Patient/{UID}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    Ok(())
}

#[tokio::test]
async fn a_demographic_400_is_a_500() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/demographic/person"))
        .respond_with(refusal(400, None))
        .mount(&cdr)
        .await;
    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Patient", &patient())?,
    )
    .await?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, status, "{body}");
    assert_diagnoses(&body);
    Ok(())
}

#[tokio::test]
async fn a_demographic_404_is_a_404() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!("/demographic/person/{UID}")))
        .respond_with(refusal(404, None))
        .mount(&cdr)
        .await;
    let (status, body) = call(
        app_over(&facade),
        Request::get(format!("/fhir/Patient/{UID}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    assert_diagnoses(&body);
    Ok(())
}

#[tokio::test]
async fn a_demographic_409_is_a_409() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    mount_person(&cdr, UID, &person(1), 1).await;
    Mock::given(matchers::method("DELETE"))
        .and(matchers::path(format!(
            "/demographic/person/{}",
            version(1)
        )))
        .respond_with(refusal(409, Some(&format!("\"{}\"", version(2)))))
        .mount(&cdr)
        .await;
    let (status, body) = call(
        app_over(&facade),
        Request::delete(format!("/fhir/Patient/{UID}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    assert_diagnoses(&body);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_demographic_412_is_a_412() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    mount_person(&cdr, UID, &person(2), 2).await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(format!("/demographic/person/{UID}")))
        .respond_with(refusal(412, Some(&format!("\"{}\"", version(2)))))
        .mount(&cdr)
        .await;
    let mut resource = patient();
    resource["id"] = serde_json::Value::from(UID);
    let mut request = with_body(
        http::Method::PUT,
        &format!("/fhir/Patient/{UID}"),
        &resource,
    )?;
    request
        .headers_mut()
        .insert(header::IF_MATCH, http::HeaderValue::from_static("W/\"1\""));
    let (status, body) = call(app_over(&facade), request).await?;
    assert_eq!(StatusCode::PRECONDITION_FAILED, status, "{body}");
    assert_diagnoses(&body);
    Ok(())
}

#[tokio::test]
async fn a_demographic_422_is_a_422() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/demographic/person"))
        .respond_with(refusal(422, None))
        .mount(&cdr)
        .await;
    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Patient", &patient())?,
    )
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert_diagnoses(&body);
    Ok(())
}

/// Asserts that the CDR's error body travels in the issue's diagnostics.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn assert_diagnoses(body: &serde_json::Value) {
    let diagnostics = body["issue"][0]["diagnostics"].as_str().unwrap_or_default();
    assert!(
        diagnostics.contains("synthetic refusal") && diagnostics.contains("synthetic detail"),
        "{body}"
    );
}

#[tokio::test]
async fn a_party_context_with_the_gate_off_does_not_load() -> Result<(), Box<dyn Error>> {
    let (_cdr, facade) = harness().await?;
    let refused = programs::check_parties(&facade.programs(), false);
    assert!(
        matches!(refused, Err(LoadError::DemographicOff { .. })),
        "{refused:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_type_no_party_context_serves_has_no_delete_or_history() -> Result<(), Box<dyn Error>> {
    let facade = super::harness().await.facade;
    let deleted = call(
        app_over(&facade),
        Request::delete(format!("/fhir/Patient/{UID}")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::NOT_FOUND, deleted.0, "{}", deleted.1);
    assert_eq!(
        deleted.1["issue"][0]["code"], "not-supported",
        "{}",
        deleted.1
    );
    let history = call(
        app_over(&facade),
        Request::get(format!("/fhir/Patient/{UID}/_history")).body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::NOT_FOUND, history.0, "{}", history.1);
    assert_eq!(
        history.1["issue"][0]["code"], "not-supported",
        "{}",
        history.1
    );
    Ok(())
}

/// A synthetic `PractitionerRole` whose practitioner is `reference`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn practitioner_role(reference: &str) -> serde_json::Value {
    serde_json::json!({
        "resourceType": "PractitionerRole",
        "code": [{"text": "Synthetic Role"}],
        "practitioner": {"reference": reference}
    })
}

/// RM Demographic IM, the `ROLE` class: `performer` names the actor playing
/// the role, here the `Practitioner` the facade serves under `UID`.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_practitioner_role_creates_a_role_performed_by_its_practitioner()
-> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/demographic/role"))
        .respond_with(
            ResponseTemplate::new(204).insert_header("ETag", format!("\"{}\"", version(1))),
        )
        .mount(&cdr)
        .await;
    let (status, body) = call(
        app_over(&facade),
        with_body(
            http::Method::POST,
            "/fhir/PractitionerRole",
            &practitioner_role(&format!("Practitioner/{UID}")),
        )?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(
        body["practitioner"]["reference"],
        format!("Practitioner/{UID}")
    );
    let requests = cdr.received_requests().await.unwrap_or_default();
    let sent = requests
        .iter()
        .find(|request| request.method.as_str() == "POST")
        .ok_or("the CDR received the role")?;
    let sent: serde_json::Value = serde_json::from_slice(&sent.body)?;
    assert_eq!(sent["_type"], "ROLE");
    assert_eq!(
        sent["performer"],
        serde_json::json!({
            "_type": "PARTY_REF",
            "namespace": "demographic",
            "type": "ACTOR",
            "id": {"_type": "HIER_OBJECT_ID", "value": UID}
        })
    );
    Ok(())
}

#[tokio::test]
async fn a_practitioner_of_another_server_is_a_422_and_reaches_no_cdr() -> Result<(), Box<dyn Error>>
{
    let (cdr, facade) = harness().await?;
    let (status, body) = call(
        app_over(&facade),
        with_body(
            http::Method::POST,
            "/fhir/PractitionerRole",
            &practitioner_role(&format!("https://other.example/r4/Practitioner/{UID}")),
        )?,
    )
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let requests = cdr.received_requests().await.unwrap_or_default();
    assert!(
        !requests
            .iter()
            .any(|request| request.method.as_str() == "POST"),
        "the refused role reached the CDR"
    );
    Ok(())
}

/// Deletes the person the CDR holds as `body` over `resource_type`, and returns
/// the answer and whether the CDR was asked to delete anything.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn deleted(
    (cdr, facade): (&MockServer, &Arc<Facade>),
    resource_type: &str,
    body: &serde_json::Value,
) -> Result<(StatusCode, serde_json::Value, bool), Box<dyn Error>> {
    mount_person(cdr, UID, body, 1).await;
    let path = format!("/fhir/{resource_type}/{UID}");
    let (status, answer) =
        call(app_over(facade), Request::delete(path).body(Body::empty())?).await?;
    let asked = cdr.received_requests().await.unwrap_or_default();
    let sent = asked
        .iter()
        .any(|request| request.method.as_str() == "DELETE");
    Ok((status, answer, sent))
}

/// R4 http.html, `delete`: a server may refuse one for referential integrity.
#[tokio::test]
async fn a_person_a_record_is_about_is_not_deleted() -> Result<(), Box<dyn Error>> {
    // The map knows the record: under either type the one PERSON reads as.
    for resource_type in ["Patient", "Practitioner"] {
        let (cdr, facade) = harness().await?;
        let person_id = facade
            .settings()
            .subject
            .person_of_pseudonym("8c1d6b1e-5f0a-4c52-9a77-0b6f2f6f0a11")?;
        facade.store().record_party(UID, &person_id).await?;
        let ehr = ferrobridge_server::cdr::ids::EhrId::new("7d44b88c-4199-4bad-97dc-d78268e01398")?;
        facade.store().record_ehr(&person_id, &ehr).await?;
        let (status, answer, sent) = deleted((&cdr, &facade), resource_type, &person(1)).await?;
        assert_eq!(StatusCode::CONFLICT, status, "{resource_type}: {answer}");
        assert!(!sent, "{resource_type}: the CDR is asked nothing");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_person_that_names_its_record_is_not_deleted() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    let mut body = person(1);
    body["details"] = serde_json::json!({
        "_type": "ITEM_TREE",
        "name": {"_type": "DV_TEXT", "value": "Details"},
        "archetype_node_id": "at0001",
        "items": [{
            "_type": "ELEMENT",
            "archetype_node_id": "at0002",
            "name": {
                "_type": "DV_CODED_TEXT",
                "value": "record_subject",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr_access"},
                    "code_string": "record_subject"
                }
            },
            "value": {"_type": "DV_IDENTIFIER", "issuer": "urn:oid:2.999.30", "id": "p-1"}
        }]
    });
    let (status, answer, sent) = deleted((&cdr, &facade), "Patient", &body).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{answer}");
    assert!(!sent, "the CDR is asked nothing");
    Ok(())
}
