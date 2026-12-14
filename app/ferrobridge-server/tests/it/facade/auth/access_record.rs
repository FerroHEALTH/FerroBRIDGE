// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access record of each facade interaction, as the Audit Record
//! Repository receives it over the ITI-20 ATX: FHIR Feed (ITI TF-2
//! §3.20.4.2): one BALP `AuditEvent` per access, naming the caller the token
//! verified (Regulation (EU) 2025/327 Annex II 3.2(a), (b)), the categories
//! the reached template is mapped to (c) and the CDR the data come from (e),
//! and an access refused before the CDR when its record has no place.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use ferrobridge_server::audit::AccessLog;
use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;
use ferrobridge_server::smart::Smart;
use ferrobridge_server::smart::SmartSettings;
use ferrobridge_server::state::AppState;
use ferrohealth_health::registry::Registry;
use http::Request;
use http::StatusCode;
use http::header;
use jsonwebtoken::Algorithm;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::AUDIENCE;
use super::CLIENT;
use super::Issuer;
use super::SigningKey;
use super::authority;
use super::bearing;
use super::condition_of;
use super::ec_key;
use super::get;
use super::mint;
use crate::facade::CONTAINER;
use crate::facade::EHR_ID;
use crate::facade::Harness;
use crate::facade::VERSION_ONE;
use crate::facade::VERSION_TWO;
use crate::facade::condition;
use crate::facade::harness;
use crate::facade::post_condition;
use crate::facade::raw;
use crate::facade::server_settings;
use crate::facade::stub::ECHOED;
use crate::facade::stub::Echo;
use crate::facade::stub::mount_create;
use crate::facade::stub::mount_echo;
use crate::facade::stub::mount_ehr;
use crate::facade::stub::mount_read;

/// The category the fixture template is mapped to in these cases.
const CATEGORY: &str = "Patient-Summaries";

/// One case: the facade, its issuer, the repository and the state store.
struct Recorded {
    /// The facade over the stub CDR.
    harness: Harness,
    /// The authorization server.
    issuer: Issuer,
    /// The key the tokens are signed with.
    key: SigningKey,
    /// The resource server over the issuer.
    authority: Arc<Smart>,
    /// The Audit Record Repository.
    arr: MockServer,
    /// The access-record lane.
    log: Arc<AccessLog>,
    /// The state store the outbox lives in.
    store: ferrobridge_server::store::Store,
    /// The state store's container, kept for the case.
    _postgres: ferrobridge_testkit::containers::Postgres,
}

/// Returns a case over `harness`, `None` unless `FERROBRIDGE_E2E=1`.
async fn recorded(harness: Harness) -> Result<Option<Recorded>, Box<dyn Error>> {
    recorded_under(harness, |issuer| Ok(issuer.settings())).await
}

/// Returns a case over `harness`, its resource server reading the issuer as
/// `settings` describe it; `None` unless `FERROBRIDGE_E2E=1`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn recorded_under(
    harness: Harness,
    settings: fn(&Issuer) -> Result<SmartSettings, Box<dyn Error>>,
) -> Result<Option<Recorded>, Box<dyn Error>> {
    let Some((postgres, store)) = crate::audit::state().await? else {
        return Ok(None);
    };
    let key = ec_key("k1", Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    let authority = authority(settings(&issuer)?).await;
    let arr = crate::audit::repository().await;
    let template = harness.composition()["archetype_details"]["template_id"]["value"]
        .as_str()
        .ok_or("the fixture composition names its template")?
        .to_owned();
    let categories = serde_json::json!({ "templates": { template: [CATEGORY] } });
    let log = crate::audit::access_log(
        &arr,
        &store,
        harness.facade.client().base_url(),
        Some(categories),
    )
    .await?;
    Ok(Some(Recorded {
        harness,
        issuer,
        key,
        authority,
        arr,
        log,
        store,
        _postgres: postgres,
    }))
}

impl Recorded {
    /// Returns the shipped router, guarded and recording.
    fn app(&self) -> Router {
        let state = AppState::with_health(Registry::default())
            .with_facade(Arc::clone(&self.harness.facade))
            .with_auth(Arc::clone(&self.authority))
            .with_access_log(Arc::clone(&self.log));
        ferrobridge_server::router(Arc::new(state), &server_settings())
    }

    /// Returns `request` under a practitioner's token granting `scope`, the
    /// person the record names, so a write names its composer (Regulation
    /// (EU) 2025/327 Art 13(4)).
    fn as_caller(&self, request: Request<Body>, scope: &str) -> Request<Body> {
        let mut claims = self.issuer.claims(scope);
        claims["fhirUser"] = serde_json::json!("Practitioner/pr-1");
        bearing(request, &mint(&self.key, &claims))
    }

    /// Returns the `AuditEvent`s the repository received, waiting until it
    /// holds `count` of them.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    async fn records(&self, count: usize) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
        crate::audit::records(&self.arr, count).await
    }
}

/// Returns the `subtype` codes of `record`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn subtypes(record: &serde_json::Value) -> Vec<String> {
    record["subtype"]
        .as_array()
        .map(|codes| {
            codes
                .iter()
                .filter_map(|code| code["code"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Asserts what every record of a facade access names: the caller, the
/// category of the fixture template, the EHR and the CDR as the origin.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn assert_access(record: &serde_json::Value, cdr: &str) {
    assert_eq!(
        Some("AuditEvent"),
        record["resourceType"].as_str(),
        "the repository receives an AuditEvent"
    );
    let text = record.to_string();
    assert!(
        text.contains("synthetic-client-sub"),
        "the token's sub names the person (Annex II 3.2(b)): {record}"
    );
    assert!(
        text.contains(CATEGORY),
        "the category of the template is named (3.2(c)): {record}"
    );
    assert!(text.contains(EHR_ID), "the EHR is named: {record}");
    assert!(
        text.contains(cdr),
        "the CDR is the origin (3.2(e)): {record}"
    );
}

#[tokio::test]
async fn a_create_is_recorded_as_a_create() -> Result<(), Box<dyn Error>> {
    let Some(case) = recorded(harness().await).await? else {
        return Ok(());
    };
    mount_ehr(&case.harness.cdr).await;
    mount_create(&case.harness.cdr, VERSION_ONE, &case.harness.composition()).await;
    let response = raw(
        case.app(),
        case.as_caller(post_condition(&condition()), "system/Condition.c"),
    )
    .await?;
    assert_eq!(StatusCode::CREATED, response.status());
    let records = case.records(1).await?;
    assert_eq!(1, records.len(), "one access, one record");
    let record = &records[0];
    assert_eq!(Some("C"), record["action"].as_str(), "{record}");
    assert!(
        subtypes(record).contains(&String::from("create")),
        "{record}"
    );
    assert_eq!(Some("0"), record["outcome"].as_str(), "{record}");
    assert_access(record, &case.harness.cdr.uri());
    Ok(())
}

/// Creates the fixture Condition on the open facade, which records nothing,
/// and returns its id.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn created(case: &Recorded) -> Result<String, Box<dyn Error>> {
    mount_ehr(&case.harness.cdr).await;
    mount_create(&case.harness.cdr, VERSION_ONE, &case.harness.composition()).await;
    let response = raw(case.harness.app(), post_condition(&condition())).await?;
    assert_eq!(
        StatusCode::CREATED,
        response.status(),
        "the open facade creates the fixture"
    );
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    let body: serde_json::Value = serde_json::from_slice(&bytes)?;
    Ok(body["id"].as_str().ok_or("an id")?.to_owned())
}

#[tokio::test]
async fn a_read_is_recorded_as_a_read_of_the_resource() -> Result<(), Box<dyn Error>> {
    let Some(case) = recorded(harness().await).await? else {
        return Ok(());
    };
    let id = created(&case).await?;
    mount_read(&case.harness.cdr, VERSION_ONE, &case.harness.composition()).await;
    let response = raw(
        case.app(),
        case.as_caller(get(&format!("/fhir/Condition/{id}")), "system/Condition.r"),
    )
    .await?;
    assert_eq!(StatusCode::OK, response.status());
    let records = case.records(1).await?;
    let record = &records[0];
    assert_eq!(Some("R"), record["action"].as_str(), "{record}");
    assert!(subtypes(record).contains(&String::from("read")), "{record}");
    assert!(
        record.to_string().contains(&format!("Condition/{id}")),
        "the resource read is the data entity: {record}"
    );
    assert_access(record, &case.harness.cdr.uri());
    Ok(())
}

#[tokio::test]
async fn an_update_is_recorded_as_an_update() -> Result<(), Box<dyn Error>> {
    let Some(case) = recorded(harness().await).await? else {
        return Ok(());
    };
    let id = created(&case).await?;
    mount_read(&case.harness.cdr, VERSION_ONE, &case.harness.composition()).await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("ETag", format!("W/\"{VERSION_TWO}\""))
                .insert_header("Content-Type", "application/json")
                .set_body_string(case.harness.composition().to_string()),
        )
        .mount(&case.harness.cdr)
        .await;
    let mut resource = condition();
    resource["id"] = serde_json::json!(id);
    let request = Request::put(format!("/fhir/Condition/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header(header::IF_MATCH, "W/\"1\"")
        .body(Body::from(resource.to_string()))?;
    let response = raw(case.app(), case.as_caller(request, "system/Condition.u")).await?;
    assert_eq!(StatusCode::OK, response.status());
    let records = case.records(1).await?;
    let record = &records[0];
    assert_eq!(Some("U"), record["action"].as_str(), "{record}");
    assert!(
        subtypes(record).contains(&String::from("update")),
        "{record}"
    );
    assert_access(record, &case.harness.cdr.uri());
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_transaction_of_creates_is_recorded_as_a_create() -> Result<(), Box<dyn Error>> {
    let Some(case) = recorded(harness().await).await? else {
        return Ok(());
    };
    mount_ehr(&case.harness.cdr).await;
    mount_echo(&case.harness.cdr, ECHOED, Echo::Sent).await;
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            { "fullUrl": "urn:uuid:0000-good", "resource": condition(),
              "request": { "method": "POST", "url": "Condition" } }
        ]
    });
    let request = Request::post("/fhir")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(bundle.to_string()))?;
    let response = raw(case.app(), case.as_caller(request, "system/Condition.c")).await?;
    assert_eq!(StatusCode::OK, response.status());
    let records = case.records(1).await?;
    let record = &records[0];
    assert_eq!(Some("C"), record["action"].as_str(), "{record}");
    assert_access(record, &case.harness.cdr.uri());
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_search_is_recorded_as_a_query() -> Result<(), Box<dyn Error>> {
    let harness =
        crate::facade::search_harness(ferrobridge_server::facade::search::Limits::default()).await;
    let Some(case) = recorded(harness).await? else {
        return Ok(());
    };
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/query/aql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "q": "synthetic",
            "rows": []
        })))
        .mount(&case.harness.cdr)
        .await;
    let response = raw(
        case.app(),
        case.as_caller(get("/fhir/Condition"), "system/Condition.s"),
    )
    .await?;
    assert_eq!(StatusCode::OK, response.status());
    let records = case.records(1).await?;
    let record = &records[0];
    assert_eq!(Some("E"), record["action"].as_str(), "{record}");
    assert!(
        subtypes(record).contains(&String::from("search")),
        "{record}"
    );
    assert!(
        record.to_string().contains("synthetic-client-sub"),
        "{record}"
    );
    Ok(())
}

#[tokio::test]
async fn an_access_whose_record_the_outbox_cannot_take_is_refused_before_the_cdr()
-> Result<(), Box<dyn Error>> {
    let Some(case) = recorded(harness().await).await? else {
        return Ok(());
    };
    case.store.pool().close().await;
    mount_ehr(&case.harness.cdr).await;
    mount_create(&case.harness.cdr, VERSION_ONE, &case.harness.composition()).await;
    let response = raw(
        case.app(),
        case.as_caller(post_condition(&condition()), "system/Condition.c"),
    )
    .await?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, response.status());
    assert_eq!(
        (0, 0),
        (
            case.harness.received("GET", "/ehr").await,
            case.harness.received("POST", "/ehr").await
        ),
        "an access with no record never reaches the CDR"
    );
    Ok(())
}

#[tokio::test]
async fn a_request_the_guard_refuses_leaves_no_record() -> Result<(), Box<dyn Error>> {
    let Some(case) = recorded(harness().await).await? else {
        return Ok(());
    };
    let response = raw(case.app(), post_condition(&condition())).await?;
    assert_eq!(StatusCode::UNAUTHORIZED, response.status());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        case.arr
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "no access, no record"
    );
    Ok(())
}

#[tokio::test]
async fn a_machine_s_access_is_recorded_naming_its_client() -> Result<(), Box<dyn Error>> {
    let Some(case) = recorded(harness().await).await? else {
        return Ok(());
    };
    mount_ehr(&case.harness.cdr).await;
    mount_create(&case.harness.cdr, VERSION_ONE, &case.harness.composition()).await;
    let token = mint(&case.key, &case.issuer.machine_claims("system/Condition.c"));

    let response = raw(case.app(), bearing(post_condition(&condition()), &token)).await?;

    assert_eq!(
        StatusCode::CREATED,
        response.status(),
        "the machine creates"
    );
    let records = case.records(1).await?;
    let record = records.first().ok_or("one record")?;
    // Regulation (EU) 2025/327 Annex II 3.2(a): the record names who accessed,
    // here the inbound client the bridge names as the originating system.
    assert!(
        record.to_string().contains(CLIENT),
        "the record names the machine's client: {record}"
    );
    Ok(())
}

/// Returns the resource-server settings of a bridge behind the `FerroSMART` at
/// `issuer`, a table naming only the issuer, as `[auth]` reads them.
fn behind_ferrosmart(issuer: &Issuer) -> Result<SmartSettings, Box<dyn Error>> {
    let text = format!(
        concat!(
            "[mappings]\ndirectory = \"/srv/mappings\"\ntemplates = \"/srv/templates\"\n\n",
            "[auth]\nenabled = true\n\n",
            "[facade]\nbase_url = \"{audience}\"\n\n",
            "[auth.issuer.ferrosmart]\nissuer = \"{issuer}\"\n",
            "jwks_refresh_interval = \"0s\"\n",
        ),
        issuer = issuer.uri(),
        audience = AUDIENCE,
    );
    Config::from_sources(Some(&text), &BTreeMap::new())?
        .resolve(Process::Server)?
        .auth
        .ok_or_else(|| "auth is on".into())
}

/// Returns the `valueString` of every `entity.detail` of `record` whose
/// `type` is `kind`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn details(record: &serde_json::Value, kind: &str) -> Vec<String> {
    record["entity"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entity| entity["detail"].as_array())
        .flatten()
        .filter(|detail| detail["type"].as_str() == Some(kind))
        .filter_map(|detail| detail["valueString"].as_str().map(str::to_owned))
        .collect()
}

/// Creates the Condition of `p-1` behind `FerroSMART` under a `patient/`
/// token naming `fhir_user`, and returns the one record of the access;
/// `None` unless `FERROBRIDGE_E2E=1`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn created_behind_ferrosmart(
    fhir_user: &str,
) -> Result<Option<serde_json::Value>, Box<dyn Error>> {
    let Some(case) = recorded_under(harness().await, behind_ferrosmart).await? else {
        return Ok(None);
    };
    let own = condition_of("p-1");
    mount_ehr(&case.harness.cdr).await;
    mount_create(
        &case.harness.cdr,
        VERSION_ONE,
        &case.harness.composition_of(&own),
    )
    .await;
    let mut claims = case.issuer.claims("patient/Condition.c");
    claims["patient"] = serde_json::json!("p-1");
    claims["fhirUser"] = serde_json::json!(fhir_user);
    let response = raw(
        case.app(),
        bearing(post_condition(&own), &mint(&case.key, &claims)),
    )
    .await?;
    assert_eq!(StatusCode::CREATED, response.status(), "the create");
    let records = case.records(1).await?;
    Ok(Some(records.first().ok_or("one record")?.clone()))
}

#[tokio::test]
async fn a_ferrosmart_patient_s_own_access_is_recorded_as_the_person_s_own()
-> Result<(), Box<dyn Error>> {
    // Regulation (EU) 2025/327 Art 9: the access record names the patient's own access.
    let Some(record) = created_behind_ferrosmart("Patient/p-1").await? else {
        return Ok(());
    };
    assert_eq!(
        vec![String::from("self")],
        details(&record, "binding"),
        "{record}"
    );
    Ok(())
}

#[tokio::test]
async fn a_professional_with_patient_scopes_is_not_the_person_s_own() -> Result<(), Box<dyn Error>>
{
    let Some(record) = created_behind_ferrosmart("Practitioner/pr-1").await? else {
        return Ok(());
    };
    assert!(details(&record, "binding").is_empty(), "{record}");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_record_classified_while_the_register_is_unreadable_names_the_revision_it_used()
-> Result<(), Box<dyn Error>> {
    let Some(case) = recorded(harness().await).await? else {
        return Ok(());
    };
    let template = case.harness.composition()["archetype_details"]["template_id"]["value"]
        .as_str()
        .ok_or("the fixture composition names its template")?
        .to_owned();
    let revised = serde_json::json!({
        "templates": { template: [CATEGORY] },
        "archetypes": { "openEHR-EHR-COMPOSITION.synthetic.v1": "none" },
    });
    ferrobridge_server::settings::Registers::new(&case.store)
        .write(
            ferrobridge_server::settings::Register::AuditCategories,
            1,
            &revised,
            "synthetic-client-sub",
        )
        .await?;
    let outage = |sql: &'static str| sqlx::query(sql).execute(case.store.pool());
    outage("ALTER TABLE settings_register RENAME TO settings_register_away").await?;
    mount_ehr(&case.harness.cdr).await;
    mount_create(&case.harness.cdr, VERSION_ONE, &case.harness.composition()).await;
    let response = raw(
        case.app(),
        case.as_caller(post_condition(&condition()), "system/Condition.c"),
    )
    .await?;
    assert_eq!(StatusCode::CREATED, response.status());
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    let body: serde_json::Value = serde_json::from_slice(&bytes)?;
    let id = body["id"].as_str().ok_or("an id")?.to_owned();
    let during = case.records(1).await?;
    let record = during[0].to_string();
    assert!(
        record.contains(CATEGORY),
        "the record keeps its category: {record}"
    );
    assert!(
        record.contains("audit-categories/1"),
        "the record names the revision it was classified under: {record}"
    );
    outage("ALTER TABLE settings_register_away RENAME TO settings_register").await?;
    // A re-sent create replays from the CDR's copy, so the next access is a read.
    mount_read(&case.harness.cdr, VERSION_ONE, &case.harness.composition()).await;
    let read = case.as_caller(get(&format!("/fhir/Condition/{id}")), "system/Condition.r");
    assert_eq!(StatusCode::OK, raw(case.app(), read).await?.status());
    let after = case.records(2).await?;
    assert!(
        after
            .iter()
            .any(|record| record.to_string().contains("audit-categories/2")),
        "the next record is classified under the newest revision: {after:?}"
    );
    Ok(())
}
