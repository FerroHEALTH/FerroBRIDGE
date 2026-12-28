// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A search for persons on behalf of a caller, one of whom the CDR does not let that
//! caller see (#3529), and a create that would store that person a second time (#3546).
//!
//! The others are given, and one warning says that this is not all there is. When nobody
//! is given the answer is a `403`, since a program that counts the matches would take a
//! `200` for "not known here". Neither says who it is. No specification governs the words:
//! our own design, under the R4 issue type `suppressed`
//! (<https://hl7.org/fhir/R4/valueset-issue-type.html>).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::identity::store::Store as _;
use http::Method;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::Value;
use serde_json::json;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::super::authority;
use super::super::bearing;
use super::super::get;
use super::super::mint;
use super::super::secured;
use super::Grant;
use super::World;
use crate::facade::Harness;
use crate::facade::call;
use crate::facade::demographic::patient;
use crate::facade::search::party::OTHER;
use crate::facade::search::party::UID;
use crate::facade::search::party::facade_beside;
use crate::facade::search::party::facade_through;
use crate::facade::search::party::mount_party;
use crate::facade::search::party::mount_rows;
use crate::facade::search::party::mount_withheld;
use crate::facade::search::party::person;
use crate::facade::search::party::searching;
use crate::facade::search::party::searching_by_system;
use crate::facade::settings;

/// A CDR that gives the caller the person [`UID`] and refuses them [`OTHER`], and names
/// the persons of `rows` for a query.
struct Shielded {
    /// The authorization server and the CDR.
    world: World,
    /// The facade that searches for a `Patient`.
    harness: Harness,
}

impl Shielded {
    async fn start(rows: &[&str]) -> Result<Self, Box<dyn Error>> {
        let world = World::start(Grant::Standard, "").await?;
        let issued = mint(&world.key, &world.issued_claims(300));
        world
            .mount_token_endpoint(Grant::Standard, &issued, 300)
            .await;
        let cdr = &world.harness.cdr;
        let client = CdrClient::new(&world.cdr_config.clone().with_demographic(true))?;
        let search = searching(&["Patient"]);
        let harness = Harness {
            facade: facade_through(cdr, client, Some(search)).await?,
            cdr: MockServer::start().await,
            store: std::sync::Arc::default(),
        };
        mount_rows(cdr, rows).await;
        mount_party(cdr, "person", &person(UID), UID).await;
        mount_withheld(cdr, OTHER).await;
        Ok(Self { world, harness })
    }

    /// Sends `request` for a caller with the scope `scope`.
    async fn answered(
        &self,
        scope: &str,
        request: Request<Body>,
    ) -> Result<(StatusCode, Value), Box<dyn Error>> {
        let mut claims = self.world.person_claims();
        claims["scope"] = json!(scope);
        let token = mint(&self.world.key, &claims);
        let authority = authority(self.world.trusted.clone()).await;
        call(secured(&self.harness, &authority), bearing(request, &token)).await
    }

    /// Whether the CDR was asked to store a person.
    async fn stored(&self) -> bool {
        let asked = self.world.harness.cdr.received_requests().await;
        asked.unwrap_or_default().iter().any(|request| {
            request.method == Method::POST && request.url.path().starts_with("/demographic/")
        })
    }
}

impl Shielded {
    /// Returns the same CDR, which stores the person [`UID`] and finds nobody, with the state
    /// store of the facade.
    async fn storing() -> Result<(Self, Arc<MemoryStore>), Box<dyn Error>> {
        let Self { world, harness } = Self::start(&[]).await?;
        let cdr = &world.harness.cdr;
        let store = Arc::new(MemoryStore::default());
        let client = CdrClient::new(&world.cdr_config.clone().with_demographic(true))?;
        let settings = crate::support::served_identity(&harness.cdr, settings()).await;
        let search = Some(searching_by_system());
        let harness = Harness {
            facade: facade_beside(cdr, client, search, (&store, settings)).await?,
            ..harness
        };
        Mock::given(matchers::method("POST"))
            .and(matchers::path("/demographic/person"))
            .respond_with(
                ResponseTemplate::new(204)
                    .insert_header("ETag", format!("\"{UID}::synthetic.example::1\"")),
            )
            .mount(cdr)
            .await;
        Ok((Self { world, harness }, store))
    }

    /// Sends the create of the one patient.
    async fn create(&self) -> Result<(StatusCode, Value), Box<dyn Error>> {
        let request = Request::post("/fhir/Patient")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(patient().to_string()))?;
        self.answered("user/Patient.c", request).await
    }

    /// Returns how many persons the CDR was sent.
    async fn sent(&self) -> usize {
        let asked = self.world.harness.cdr.received_requests().await;
        (asked.unwrap_or_default().iter())
            .filter(|request| request.method == Method::POST)
            .filter(|request| request.url.path() == "/demographic/person")
            .count()
    }
}

/// ITS-REST answers a deleted party `204`. A `404` to a caller can hide a person, so nobody
/// is stored again and who they are is not forgotten.
#[tokio::test]
async fn a_patient_the_cdr_does_not_show_a_caller_is_not_stored_again() -> Result<(), Box<dyn Error>>
{
    let (shielded, store) = Shielded::storing().await?;
    let (status, body) = shielded.create().await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!("/demographic/person/{UID}")))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
        .mount(&shielded.world.harness.cdr)
        .await;
    let (status, body) = shielded.create().await?;
    assert_eq!(StatusCode::FORBIDDEN, status, "{body}");
    assert!(!body.to_string().contains(UID), "nobody is named: {body}");
    assert!(store.person_of_party(UID).await?.is_some(), "still known");
    assert_eq!(1, shielded.sent().await);
    Ok(())
}

/// A search for a caller that finds nobody is no proof either.
#[tokio::test]
async fn a_search_for_a_caller_that_finds_nobody_leaves_it_to_a_person()
-> Result<(), Box<dyn Error>> {
    let (shielded, store) = Shielded::storing().await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/demographic/person"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&shielded.world.harness.cdr)
        .await;
    let (status, body) = shielded.create().await?;
    assert!(status.is_server_error(), "{status}: {body}");
    store.grow_older(Duration::from_mins(6))?;
    let (status, body) = shielded.create().await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    assert_eq!(1, shielded.sent().await);
    Ok(())
}

/// Answers the query for the page from `offset` with one row per uid of `uids`.
async fn mount_page(cdr: &MockServer, offset: i64, uids: &[&str]) {
    let rows: Vec<Value> = uids
        .iter()
        .map(|uid| json!([format!("{uid}::synthetic.example::1")]))
        .collect();
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/query/aql"))
        .and(matchers::body_partial_json(json!({ "offset": offset })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "q": "synthetic",
            "columns": [{ "name": "uid", "path": "/uid/value" }],
            "rows": rows
        })))
        .with_priority(1)
        .mount(cdr)
        .await;
}

/// Checks that the one issue of `outcome` says, as a `severity`, that somebody is withheld,
/// and not who.
fn says_not_all(outcome: &Value, severity: &str) -> Result<(), Box<dyn Error>> {
    let issues = outcome["issue"].as_array().ok_or("issues")?;
    assert_eq!(1, issues.len(), "{outcome}");
    assert_eq!(severity, issues[0]["severity"], "{outcome}");
    assert_eq!("suppressed", issues[0]["code"], "{outcome}");
    let said = outcome.to_string();
    assert!(said.contains("this is not all there is"), "{said}");
    assert!(!said.contains(OTHER), "nobody is named: {said}");
    Ok(())
}

#[tokio::test]
async fn a_shielded_person_hides_no_other_and_is_not_named() -> Result<(), Box<dyn Error>> {
    let shielded = Shielded::start(&[UID, OTHER]).await?;
    let request = get("/fhir/Patient?identifier=SYN-0001");
    let (status, body) = shielded.answered("user/Patient.rs", request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let entries = body["entry"].as_array().ok_or("entries")?;
    let of = |mode: &str| -> Vec<&Value> {
        let of_mode = entries
            .iter()
            .filter(|entry| entry["search"]["mode"] == mode);
        of_mode.map(|entry| &entry["resource"]).collect()
    };
    let found: Vec<_> = of("match").iter().map(|one| one["id"].clone()).collect();
    assert_eq!(vec![UID], found, "{body}");
    let told = of("outcome");
    says_not_all(told.first().ok_or("an outcome")?, "warning")
}

#[tokio::test]
async fn a_search_that_finds_shielded_persons_alone_is_a_403() -> Result<(), Box<dyn Error>> {
    let shielded = Shielded::start(&[OTHER]).await?;
    for query in [
        String::from("identifier=SYN-0001"),
        format!("_id={OTHER}"),
        format!("_id={OTHER}&_count=0"),
    ] {
        let request = get(&format!("/fhir/Patient?{query}"));
        let (status, body) = shielded.answered("user/Patient.rs", request).await?;
        assert_eq!(StatusCode::FORBIDDEN, status, "{query}: {body}");
        says_not_all(&body, "error")?;
    }
    Ok(())
}

/// The last page holds the shielded person alone. The caller has the page before it, so this
/// one is a `200` with the warning: a program that collects the pages would throw the others
/// away with an error.
#[tokio::test]
async fn a_later_page_with_shielded_persons_alone_is_no_error() -> Result<(), Box<dyn Error>> {
    let shielded = Shielded::start(&[]).await?;
    let cdr = &shielded.world.harness.cdr;
    mount_page(cdr, 0, &[UID, OTHER]).await;
    mount_page(cdr, 1, &[OTHER]).await;
    let first = get("/fhir/Patient?identifier=SYN-0001&_count=1");
    let (status, body) = shielded.answered("user/Patient.rs", first).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(UID, body["entry"][0]["resource"]["id"], "{body}");
    let next = body["link"]
        .as_array()
        .and_then(|links| links.iter().find(|link| link["relation"] == "next"))
        .and_then(|link| link["url"].as_str())
        .and_then(|url| url.split_once("/Patient?"))
        .map(|(_, query)| get(&format!("/fhir/Patient?{query}")))
        .ok_or("a next page")?;
    let (status, body) = shielded.answered("user/Patient.rs", next).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let entries = body["entry"].as_array().ok_or("entries")?;
    assert_eq!(1, entries.len(), "{body}");
    assert_eq!("outcome", entries[0]["search"]["mode"], "{body}");
    says_not_all(&entries[0]["resource"], "warning")
}

/// A create with `If-None-Exist` finds the shielded person. It is no "no match", so nobody
/// is stored, and the answer says what that of the search says. With another person beside
/// them there are several, and a caller who may not search is refused as such.
#[tokio::test]
async fn a_shielded_person_is_not_registered_again() -> Result<(), Box<dyn Error>> {
    for (rows, scope, expected) in [
        (vec![OTHER], "user/Patient.crs", StatusCode::FORBIDDEN),
        (
            vec![UID, OTHER],
            "user/Patient.crs",
            StatusCode::PRECONDITION_FAILED,
        ),
        (vec![UID], "user/Patient.c", StatusCode::FORBIDDEN),
    ] {
        let shielded = Shielded::start(&rows).await?;
        let request = Request::post("/fhir/Patient")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .header("If-None-Exist", "identifier=SYN-0001")
            .body(Body::from(patient().to_string()))?;
        let (status, body) = shielded.answered(scope, request).await?;
        assert_eq!(expected, status, "{rows:?}, {scope}: {body}");
        assert!(!body.to_string().contains(OTHER), "nobody is named: {body}");
        assert!(
            !shielded.stored().await,
            "{rows:?}, {scope}: nobody is stored"
        );
        if rows == [OTHER] {
            says_not_all(&body, "error")?;
        }
    }
    Ok(())
}
