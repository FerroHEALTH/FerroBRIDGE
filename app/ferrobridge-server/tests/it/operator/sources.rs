// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `/operator/sources`: a source and its tenants created, changed, disabled
//! and deleted with `If-Match`, a stale write answered `412` and a missing
//! precondition `428`, every version kept with its committer, a document
//! naming a missing secret refused, and no secret value in a row or an
//! answer. The sources live in the state store, so the cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness.
//!
//! Every source is synthetic: names, tenants and identifier systems invented
//! for the test.

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_operator_api::sources::{Source, Sources as Listing, UnitlessTests, Versions};
use ferrobridge_server::hl7v2::unitless::{Seen, Test};
use ferrobridge_server::inbound::intake::{Intake, routes};
use ferrobridge_server::inbound::store::InboxStore;
use ferrobridge_server::sources::Sources;
use ferrobridge_server::sources::store::SourceStore;
use ferrobridge_server::store::Store;
use ferrobridge_testkit::containers;
use http::{Method, StatusCode};
use serde_json::json;
use tower::ServiceExt as _;

use super::{Case, OPERATOR, bytes};
use crate::inbound::nedap_ons;

/// The value of the synthetic HMAC key, which no row or answer may carry.
const KEY_VALUE: &str = "synthetic-hmac-key-value-7f3a";

/// Why the cases write a source.
const REASON: &str = "the ward moved to another system";

/// A case over a state store and a `[secrets]` directory holding
/// `webhook-key`, with the container and the directory kept for it.
struct Sourced {
    /// The operator API.
    case: Case,
    /// The store.
    store: Store,
    /// The container and the secrets directory.
    _kept: (containers::Postgres, tempfile::TempDir),
}

/// Returns a case, `None` unless `FERROBRIDGE_E2E=1`.
async fn sourced() -> Result<Option<Sourced>, Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(None);
    }
    let postgres = containers::postgres().await?;
    let store = Store::open(&ferrobridge_server::store::Settings {
        numbers: None,
        connection: omop_cdm::connection::CdmConnection::new(postgres.url(), None)?,
        max_connections: 4,
        acquire_timeout: Duration::from_secs(30),
        identity_copy_entries: 0,
        seal: None,
    })
    .await?;
    let secrets = tempfile::tempdir()?;
    std::fs::write(secrets.path().join("webhook-key"), format!("{KEY_VALUE}\n"))?;
    let sources = Sources::open(
        &store,
        Some(&ferrohealth_secret::dir::SecretDirConfig {
            dir: secrets.path().to_path_buf(),
            poll_seconds: ferrohealth_secret::dir::PollSeconds::default(),
        }),
    )?;
    let case = Case::sourcing(Arc::new(sources)).await?;
    Ok(Some(Sourced {
        case,
        store,
        _kept: (postgres, secrets),
    }))
}

impl Case {
    /// Sends a write of a source as [`Case::send`] does, with [`REASON`] in
    /// the `ferrobridge-reason` header.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    async fn write_source(
        &self,
        method: Method,
        path: &str,
        scope: &str,
        if_match: Option<&str>,
        body: Option<&serde_json::Value>,
    ) -> Result<http::Response<axum::body::Body>, Box<dyn Error>> {
        let mut builder = http::Request::builder()
            .method(method)
            .uri(path)
            .header("ferrobridge-reason", REASON);
        if let Some(tag) = if_match {
            builder = builder.header(http::header::IF_MATCH, tag);
        }
        let body = match body {
            Some(body) => axum::body::Body::from(serde_json::to_vec(body)?),
            None => axum::body::Body::empty(),
        };
        let request = builder
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(body)?;
        Ok(self
            .app
            .clone()
            .oneshot(super::bearing(request, &self.token(scope)))
            .await?)
    }
}

/// A webhook source named `name` with one tenant per entry of `tenants`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn webhook(name: &str, enabled: bool, tenants: &[&str]) -> serde_json::Value {
    json!({
        "name": name,
        "kind": "webhook",
        "enabled": enabled,
        "document": {
            "verify": {"kind": "hmac", "header": "X-Signature"},
            "keys": [{"secret": "webhook-key"}],
            "events": {"tenant": "/tenant", "entity": "/id", "dedupe": {"pointers": ["/id"]}},
            "tenants": tenants.iter().map(|tenant| json!({
                "tenant": tenant,
                "identifier_system": format!("urn:example:{tenant}")
            })).collect::<Vec<_>>()
        }
    })
}

/// Returns the answer's `ETag` and its body as a source.
async fn read(
    response: http::Response<axum::body::Body>,
) -> Result<(String, Source), Box<dyn Error>> {
    let tag = response
        .headers()
        .get(http::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .ok_or("an ETag")?
        .to_owned();
    let body = bytes(response).await?;
    assert!(
        !String::from_utf8_lossy(&body).contains(KEY_VALUE),
        "no secret value in an answer"
    );
    Ok((tag, serde_json::from_slice(&body)?))
}

/// Returns the tenants the store holds for `id`, sorted.
async fn tenants(store: &Store, id: &str) -> Result<Vec<String>, Box<dyn Error>> {
    Ok(sqlx::query_scalar(
        "SELECT tenant FROM inbound_tenant WHERE source_id = $1::uuid ORDER BY tenant",
    )
    .bind(id)
    .fetch_all(store.pool())
    .await?)
}

/// Holds every version of `versions` to its committer and its reason.
fn attributed(versions: &Versions) {
    assert!(
        versions
            .versions
            .iter()
            .all(|version| !version.committer.is_empty() && version.committer != "-"),
        "every version names its committer: {versions:?}"
    );
    assert!(
        versions
            .versions
            .iter()
            .all(|version| version.reason.as_deref() == Some(REASON)),
        "every version names its reason, the deletion's too: {versions:?}"
    );
}

#[tokio::test]
async fn a_source_and_its_tenants_are_created_changed_disabled_and_deleted_with_if_match()
-> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, store, _kept }) = sourced().await? else {
        return Ok(());
    };
    let created = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&webhook("ons-test", true, &["t1"])),
        )
        .await?;
    assert_eq!(StatusCode::CREATED, created.status());
    let (tag, source) = read(created).await?;
    assert_eq!(("\"1\"", 1), (tag.as_str(), source.version));
    assert_eq!(vec!["t1"], tenants(&store, &source.id).await?);
    let path = format!("/operator/sources/{}", source.id);

    let changed = case
        .write_source(
            Method::PUT,
            &path,
            OPERATOR,
            Some(&tag),
            Some(&webhook("ons-test", true, &["t1", "t2"])),
        )
        .await?;
    assert_eq!(StatusCode::OK, changed.status());
    let (tag, source) = read(changed).await?;
    assert_eq!(("\"2\"", 2), (tag.as_str(), source.version));
    assert_eq!(vec!["t1", "t2"], tenants(&store, &source.id).await?);

    let stale = case
        .write_source(
            Method::PUT,
            &path,
            OPERATOR,
            Some("\"1\""),
            Some(&webhook("ons-test", false, &[])),
        )
        .await?;
    assert_eq!(StatusCode::PRECONDITION_FAILED, stale.status());
    let missing = case
        .write_source(
            Method::PUT,
            &path,
            OPERATOR,
            None,
            Some(&webhook("ons-test", false, &[])),
        )
        .await?;
    assert_eq!(StatusCode::PRECONDITION_REQUIRED, missing.status());

    let disabled = case
        .write_source(
            Method::PUT,
            &path,
            OPERATOR,
            Some(&tag),
            Some(&webhook("ons-test", false, &["t1", "t2"])),
        )
        .await?;
    assert_eq!(StatusCode::OK, disabled.status());
    let (tag, source) = read(disabled).await?;
    assert!(!source.enabled, "a PUT with enabled false disables it");

    let stale_delete = case
        .write_source(Method::DELETE, &path, OPERATOR, Some("\"2\""), None)
        .await?;
    assert_eq!(StatusCode::PRECONDITION_FAILED, stale_delete.status());
    let deleted = case
        .write_source(Method::DELETE, &path, OPERATOR, Some(&tag), None)
        .await?;
    assert_eq!(StatusCode::NO_CONTENT, deleted.status());
    let gone = case.get(&path, Some(OPERATOR)).await?;
    assert_eq!(StatusCode::NOT_FOUND, gone.status());
    assert!(
        tenants(&store, &source.id).await?.is_empty(),
        "the tenants go with the source"
    );

    let versions = case
        .get(&format!("{path}/versions"), Some(OPERATOR))
        .await?;
    assert_eq!(StatusCode::OK, versions.status());
    let versions: Versions = serde_json::from_slice(&bytes(versions).await?)?;
    let numbered: Vec<(u64, bool)> = versions
        .versions
        .iter()
        .map(|version| (version.version, version.deleted))
        .collect();
    assert_eq!(
        vec![(1, false), (2, false), (3, false), (4, true)],
        numbered
    );
    attributed(&versions);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_document_naming_a_missing_secret_or_a_taken_name_is_refused()
-> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, store, _kept }) = sourced().await? else {
        return Ok(());
    };
    let mut missing = webhook("ons-missing", true, &[]);
    missing["document"]["verify"]["keys"] = json!([{"secret": "no-such-key"}]);
    let refused = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&missing),
        )
        .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
    let mut malformed = webhook("ons-malformed", true, &[]);
    malformed["document"]["verify"]["scheme"] = json!("md5");
    let refused = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&malformed),
        )
        .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
    let first = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&webhook("ons-dup", true, &[])),
        )
        .await?;
    assert_eq!(StatusCode::CREATED, first.status());
    let again = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&webhook("ons-dup", true, &[])),
        )
        .await?;
    assert_eq!(StatusCode::CONFLICT, again.status());
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT document::text FROM inbound_source UNION ALL SELECT document::text FROM inbound_source_version WHERE document IS NOT NULL",
    )
    .fetch_all(store.pool())
    .await?;
    assert!(
        rows.iter().all(|row| !row.contains(KEY_VALUE)),
        "no secret value reaches a row"
    );
    let listing = case.get("/operator/sources", Some(OPERATOR)).await?;
    let listing: Listing = serde_json::from_slice(&bytes(listing).await?)?;
    assert_eq!(
        vec!["ons-dup"],
        listing
            .sources
            .iter()
            .map(|source| source.name.as_str())
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_write_without_a_reason_is_refused_and_changes_nothing() -> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, _kept, .. }) = sourced().await? else {
        return Ok(());
    };
    let body = webhook("ons-why", true, &[]);
    let created = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&body),
        )
        .await?;
    let (tag, source) = read(created).await?;
    let path = format!("/operator/sources/{}", source.id);
    let other = webhook("ons-why-not", true, &[]);
    for (method, path, tag, body) in [
        (Method::POST, "/operator/sources", None, Some(&other)),
        (Method::PUT, path.as_str(), Some(tag.as_str()), Some(&body)),
        (Method::DELETE, path.as_str(), Some(tag.as_str()), None),
    ] {
        let refused = case.send(method.clone(), path, OPERATOR, tag, body).await?;
        assert_eq!(StatusCode::BAD_REQUEST, refused.status(), "{method}");
        let problem: serde_json::Value = serde_json::from_slice(&bytes(refused).await?)?;
        assert!(
            problem.to_string().contains("reason-required"),
            "{method}: {problem}"
        );
    }
    let listing = case.get("/operator/sources", Some(OPERATOR)).await?;
    let listing: Listing = serde_json::from_slice(&bytes(listing).await?)?;
    assert_eq!(
        vec![("ons-why", 1)],
        listing
            .sources
            .iter()
            .map(|source| (source.name.as_str(), source.version))
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_mllp_source_without_patient_domains_is_refused() -> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, _kept, .. }) = sourced().await? else {
        return Ok(());
    };
    let refused = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&json!({
                "name": "northlab",
                "kind": "mllp",
                "enabled": true,
                "document": {"routes": [{
                    "sending_application": "LAB",
                    "sending_facility": "NORTHLAB",
                    "source_cidrs": ["127.0.0.0/8"]
                }]}
            })),
        )
        .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
    let body = bytes(refused).await?;
    assert!(String::from_utf8_lossy(&body).contains("patient_domains"));
    Ok(())
}

#[tokio::test]
async fn a_bridge_without_the_face_tries_no_message() -> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, _kept, .. }) = sourced().await? else {
        return Ok(());
    };
    let created = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&webhook("ons-try", true, &[])),
        )
        .await?;
    let (_tag, source) = read(created).await?;
    let path = format!("/operator/sources/{}/try", source.id);
    let refused = case.post(&path, "patient/*.read").await?;
    assert_eq!(StatusCode::FORBIDDEN, refused.status());
    let absent = case.post(&path, OPERATOR).await?;
    assert_eq!(StatusCode::NOT_FOUND, absent.status());
    assert!(String::from_utf8_lossy(&bytes(absent).await?).contains("no HL7 v2 face"));
    Ok(())
}

#[tokio::test]
async fn the_sources_need_the_operator_scope() -> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, _kept, .. }) = sourced().await? else {
        return Ok(());
    };
    let refused = case
        .write_source(
            Method::POST,
            "/operator/sources",
            "patient/*.read",
            None,
            Some(&webhook("ons-x", true, &[])),
        )
        .await?;
    assert_eq!(StatusCode::FORBIDDEN, refused.status());
    Ok(())
}

/// `body` posted to the source `nedap-ons`, signed with `signature`.
fn notified(body: &str, signature: &str) -> Result<http::Request<axum::body::Body>, http::Error> {
    http::Request::post("/inbound/nedap-ons")
        .header(http::header::CONTENT_TYPE, "application/json")
        .header("X-Signature-SHA512", signature)
        .body(axum::body::Body::from(body.to_owned()))
}

/// The operator API and the intake over one state store whose secrets
/// directory holds the Nedap Ons template's secrets, the connector secret
/// being that of Nedap's Java sample.
struct Nedap {
    /// The operator API.
    case: Case,
    /// The intake, in the shipped stack.
    intake: axum::Router,
    /// The sources both serve.
    sources: Arc<Sources>,
    /// The inbox the intake stores into.
    inbox: InboxStore,
    /// The container and the secrets directory.
    _kept: (containers::Postgres, tempfile::TempDir),
}

/// Returns the case, `None` unless `FERROBRIDGE_E2E=1`.
async fn nedap() -> Result<Option<Nedap>, Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(None);
    }
    let postgres = containers::postgres().await?;
    let store = Store::open(&ferrobridge_server::store::Settings {
        numbers: None,
        connection: omop_cdm::connection::CdmConnection::new(postgres.url(), None)?,
        max_connections: 4,
        acquire_timeout: Duration::from_secs(30),
        identity_copy_entries: 0,
        seal: None,
    })
    .await?;
    let secrets = tempfile::tempdir()?;
    std::fs::write(
        secrets.path().join("nedap-ons-connector-secret"),
        format!("{}\n", nedap_ons::SAMPLE_SECRET),
    )?;
    for name in [
        "nedap-ons-environment-certificate",
        "nedap-ons-te1000-certificate",
    ] {
        std::fs::write(secrets.path().join(name), "synthetic\n")?;
    }
    let sources = Arc::new(Sources::open(
        &store,
        Some(&ferrohealth_secret::dir::SecretDirConfig {
            dir: secrets.path().to_path_buf(),
            poll_seconds: ferrohealth_secret::dir::PollSeconds::default(),
        }),
    )?);
    let inbox = InboxStore::new(store.pool().clone());
    let case = Case::sourcing(Arc::clone(&sources)).await?;
    let intake = crate::inbound::intake::app_with(routes(Arc::new(Intake::new(
        Arc::clone(&sources),
        inbox.clone(),
        1024 * 1024,
    ))));
    Ok(Some(Nedap {
        case,
        intake,
        sources,
        inbox,
        _kept: (postgres, secrets),
    }))
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_nedap_ons_template_creates_a_working_source_once_its_map_runs()
-> Result<(), Box<dyn Error>> {
    let Some(Nedap {
        case,
        intake,
        sources,
        inbox,
        _kept,
    }) = nedap().await?
    else {
        return Ok(());
    };
    let template = serde_json::to_value(nedap_ons::template()?)?;
    let refused = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&template),
        )
        .await?;
    assert_eq!(
        StatusCode::UNPROCESSABLE_ENTITY,
        refused.status(),
        "no map runs yet"
    );
    sources.structuremaps().replace(nedap_ons::set()?);
    let created = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&template),
        )
        .await?;
    assert_eq!(StatusCode::CREATED, created.status());
    let (tag, source) = read(created).await?;
    assert!(!source.enabled);

    let mut enabled = template;
    enabled["enabled"] = json!(true);
    enabled["document"]["tenants"] = json!([{
        "tenant": "TE1000",
        "identifier_system": "urn:oid:2.16.840.1.113883.2.4.3.11.999.1",
        "base": "https://api-development.ons.io",
        "credentials": {"secret": "nedap-ons-te1000-certificate"}
    }]);
    let changed = case
        .write_source(
            Method::PUT,
            &format!("/operator/sources/{}", source.id),
            OPERATOR,
            Some(&tag),
            Some(&enabled),
        )
        .await?;
    assert_eq!(StatusCode::OK, changed.status());
    let (_tag, source) = read(changed).await?;
    assert!(source.enabled);

    let nop = r#"{"eventType":"NOP"}"#;
    let good = intake
        .clone()
        .oneshot(notified(nop, &nedap_ons::signature(nop))?)
        .await?;
    assert_eq!(
        StatusCode::OK,
        good.status(),
        "the good NOP is answered 200"
    );
    let bad = intake
        .clone()
        .oneshot(notified(nop, &nedap_ons::signature("another body"))?)
        .await?;
    assert_eq!(
        StatusCode::UNAUTHORIZED,
        bad.status(),
        "the bad NOP is answered 401"
    );
    let id = uuid::Uuid::parse_str(&source.id)?;
    assert_eq!(0, inbox.pending(id).await?, "a probe stores nothing");

    let sample = intake
        .clone()
        .oneshot(notified(nedap_ons::SAMPLE, nedap_ons::SAMPLE_SIGNATURE)?)
        .await?;
    assert_eq!(StatusCode::OK, sample.status());
    assert_eq!(1, inbox.pending(id).await?, "the client CREATE is stored");
    Ok(())
}

/// An MLLP source that names `tests` as ones without a unit.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn mllp(tests: &serde_json::Value) -> serde_json::Value {
    json!({
        "name": "northlab",
        "kind": "mllp",
        "enabled": true,
        "document": {
            "routes": [{"sending_application": "LAB", "source_cidrs": ["192.0.2.1/32"]}],
            "patient_domains": ["urn:oid:2.999.1"],
            "tests_without_unit": tests,
        }
    })
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_list_of_tests_without_a_unit_names_code_and_system_once() -> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, _kept, .. }) = sourced().await? else {
        return Ok(());
    };
    let inr = json!({"code": "34714-6", "system": "LN"});
    for broken in [
        json!([{"code": "34714-6"}]),
        json!([{"code": "", "system": "LN"}]),
        json!([{"code": "34714-6", "system": "LN", "name": "INR"}]),
        json!([inr, inr]),
    ] {
        let refused = case
            .write_source(
                Method::POST,
                "/operator/sources",
                OPERATOR,
                None,
                Some(&mllp(&broken)),
            )
            .await?;
        assert_eq!(
            StatusCode::UNPROCESSABLE_ENTITY,
            refused.status(),
            "{broken}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_source_shows_the_tests_that_came_without_a_unit_until_they_are_named()
-> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, store, _kept }) = sourced().await? else {
        return Ok(());
    };
    let nobody = "/operator/sources/00000000-0000-4000-8000-000000000001/tests-without-unit";
    let unknown = case.get(nobody, Some(OPERATOR)).await?;
    assert_eq!(StatusCode::NOT_FOUND, unknown.status());

    let document = mllp(&json!([]));
    let created = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&document),
        )
        .await?;
    let (tag, source) = read(created).await?;
    let path = format!("/operator/sources/{}", source.id);
    let listed = format!("{path}/tests-without-unit");
    let unread = case.get(&listed, None).await?;
    assert_eq!(StatusCode::UNAUTHORIZED, unread.status());

    let kept = SourceStore::new(store.pool().clone()).unitless_tests();
    let id: uuid::Uuid = source.id.parse()?;
    let test = |code: String| Test {
        system: String::from("LN"),
        code,
    };
    let (inr, ph) = (test("34714-6".into()), test("2744-1".into()));
    let without = |test: &Test| Seen {
        test: test.clone(),
        has_unit: false,
        is_named: false,
    };
    kept.seen(id, &[without(&ph), without(&inr)]).await?;
    kept.seen(id, &[without(&inr)]).await?;
    let read_tests = async || -> Result<Vec<(String, u64)>, Box<dyn Error>> {
        let answer = case.get(&listed, Some(OPERATOR)).await?;
        assert_eq!(StatusCode::OK, answer.status());
        let tests: UnitlessTests = serde_json::from_slice(&bytes(answer).await?)?;
        let tests = tests.tests.into_iter();
        Ok(tests.map(|one| (one.code, one.messages)).collect())
    };
    let both = [("34714-6", 2), ("2744-1", 1)].map(|(code, times)| (code.to_owned(), times));
    assert_eq!(both.to_vec(), read_tests().await?);

    let named = mllp(&json!([{"code": "34714-6", "system": "LN"}]));
    let changed = case
        .write_source(Method::PUT, &path, OPERATOR, Some(&tag), Some(&named))
        .await?;
    assert_eq!(StatusCode::OK, changed.status());
    assert_eq!(vec![(String::from("2744-1"), 1)], read_tests().await?);

    // Those seen last stay, 500 at most.
    let many: Vec<Seen> = (0..510)
        .map(|one| without(&test(format!("9{one:04}-0"))))
        .collect();
    kept.seen(id, &many).await?;
    let left = read_tests().await?;
    assert_eq!(500, left.len());
    assert!(
        !left.iter().any(|(code, _)| code == "2744-1"),
        "the oldest goes"
    );
    Ok(())
}

/// A test by its code, with the messages that brought it without a unit and with one.
type Counted = (String, u64, u64);

/// A potassium named by mistake comes with its unit nearly every time, and that shows (#3654).
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_test_that_comes_with_a_unit_shows_both_counts_also_once_it_is_named()
-> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, store, _kept }) = sourced().await? else {
        return Ok(());
    };
    let named = json!([{"code": "2823-3", "system": "LN"}, {"code": "34714-6", "system": "LN"}]);
    let created = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&mllp(&named)),
        )
        .await?;
    let (_, source) = read(created).await?;
    let listed = format!("/operator/sources/{}/tests-without-unit", source.id);
    let kept = SourceStore::new(store.pool().clone()).unitless_tests();
    let id: uuid::Uuid = source.id.parse()?;
    let seen = |code: &str, has_unit, is_named| Seen {
        test: Test {
            system: String::from("LN"),
            code: code.to_owned(),
        },
        has_unit,
        is_named,
    };
    let counts = async || -> Result<Vec<Counted>, Box<dyn Error>> {
        let answer = case.get(&listed, Some(OPERATOR)).await?;
        let tests: UnitlessTests = serde_json::from_slice(&bytes(answer).await?)?;
        let tests = tests.tests.into_iter();
        Ok(tests
            .map(|one| (one.code, one.messages, one.with_unit))
            .collect())
    };
    let of = |code: &str, without, with| (code.to_owned(), without, with);

    // A test that always has its unit is no row, and a named one that never has asks nothing.
    kept.seen(
        id,
        &[seen("2951-2", true, false), seen("34714-6", false, true)],
    )
    .await?;
    assert_eq!(0, counts().await?.len());

    // The potassium came without once, was named, and comes with its unit from then on.
    kept.seen(id, &[seen("2823-3", false, false)]).await?;
    for _ in 0..3 {
        kept.seen(id, &[seen("2823-3", true, true)]).await?;
    }
    // One message can bring it both ways, and one more without.
    kept.seen(
        id,
        &[seen("2823-3", false, true), seen("2823-3", true, true)],
    )
    .await?;
    kept.seen(id, &[seen("2823-3", false, true)]).await?;
    assert_eq!(vec![of("2823-3", 3, 4)], counts().await?);
    Ok(())
}

/// Two messages that count the same tests lock their rows in one order, so neither waits for
/// a row the other has while it holds one the other needs. Here the last row is held: when the
/// count waits for it, it has every other one.
#[tokio::test]
async fn the_tests_of_a_message_are_counted_in_one_order() -> Result<(), Box<dyn Error>> {
    let Some(Sourced { case, store, _kept }) = sourced().await? else {
        return Ok(());
    };
    let created = case
        .write_source(
            Method::POST,
            "/operator/sources",
            OPERATOR,
            None,
            Some(&mllp(&json!([]))),
        )
        .await?;
    let (_, source) = read(created).await?;
    let id: uuid::Uuid = source.id.parse()?;
    let kept = SourceStore::new(store.pool().clone()).unitless_tests();
    let mut tests: Vec<Seen> = (10..60)
        .map(|number| Seen {
            test: Test {
                system: String::from("LN"),
                code: format!("{number}-1"),
            },
            has_unit: false,
            is_named: false,
        })
        .collect();
    tests.reverse();
    kept.seen(id, &tests).await?;
    let mut last = store.pool().begin().await?;
    sqlx::query("SELECT 1 FROM unitless_test WHERE code = '59-1' FOR UPDATE")
        .execute(&mut *last)
        .await?;
    let looked = async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE NOT granted)",
        )
        .fetch_one(store.pool())
        .await?
        {
            tokio::task::yield_now().await;
        }
        let free: Vec<String> =
            sqlx::query_scalar("SELECT code FROM unitless_test FOR UPDATE SKIP LOCKED")
                .fetch_all(store.pool())
                .await?;
        last.commit().await?;
        Ok::<_, sqlx::Error>(free)
    };
    let (counted, free) = tokio::join!(kept.seen(id, &tests), looked);
    counted?;
    assert_eq!(Vec::<String>::new(), free?, "rows not locked yet");
    let counts = kept.of(id).await?;
    assert!(counts.iter().all(|one| one.messages == 2), "{counts:?}");
    Ok(())
}
