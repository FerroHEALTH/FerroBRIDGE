// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every clinical type of the shipped `annex-x` set against the reference
//! CDR, behind the `FERROBRIDGE_E2E` gate: written, found by each of its
//! searches, and read back, with only what the server ships.

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::Settings;
use ferrobridge_server::facade::programs;
use ferrobridge_server::facade::search;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::mappings::shipped;
use ferrobridge_server::mappings::shipped::Shipped;
use ferrobridge_server::mappings::shipped::provision::Keeper;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;

use super::Group;
use super::ensure;
use super::groups::diagnostic_report;
use super::groups::groups;
use super::groups::subject;
use super::matches;
use crate::facade::app_over;
use crate::facade::call;
use crate::facade::handle;
use crate::facade::settings;
use crate::support::PATIENT_SYSTEM;

/// Returns `value` with every reference to the suite's patient replaced by
/// the patient's number `number`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn about(value: serde_json::Value, number: &str) -> serde_json::Value {
    if value == subject() {
        return serde_json::json!({ "identifier": { "system": PATIENT_SYSTEM, "value": number } });
    }
    match value {
        serde_json::Value::Array(items) => {
            items.into_iter().map(|item| about(item, number)).collect()
        }
        serde_json::Value::Object(members) => members
            .into_iter()
            .map(|(name, member)| (name, about(member, number)))
            .collect(),
        other => other,
    }
}

/// Writes the resource of `group` for a patient of its own, holds each of its
/// searches to that one resource, and reads it back.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn written(facade: &Arc<Facade>, group: &Group) -> Result<(), Box<dyn Error>> {
    let number = format!("SYN-{}", group.name);
    let mut resource = about(group.resource.clone(), &number);
    if resource.get("meta").is_none() {
        resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    }
    let posted = resource["resourceType"].as_str().ok_or("a type")?;
    let (status, created) = call(
        app_over(facade),
        Request::post(format!("/fhir/{posted}"))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    ensure(status == StatusCode::CREATED, || {
        format!("the create answered {status}: {created}")
    })?;
    let patient = format!(
        "Patient/{}",
        crate::support::pseudonym_of(PATIENT_SYSTEM, &number)
    );
    let mut ids = Vec::new();
    for search in group.searches {
        let search = search.replace("Patient/p-1", &patient);
        let (status, body) = call(
            app_over(facade),
            Request::get(format!("/fhir/{}?{search}", group.resource_type)).body(Body::empty())?,
        )
        .await?;
        ensure(status == StatusCode::OK, || {
            format!("{search} answered {status}: {body}")
        })?;
        let found = matches(&body);
        ensure(found.len() == 1, || {
            format!("{search} answered {} matches", found.len())
        })?;
        ids.push(
            found[0]["resource"]["id"]
                .as_str()
                .ok_or("an id")?
                .to_owned(),
        );
    }
    ids.dedup();
    let [id] = ids.as_slice() else {
        return Err(format!("the searches answered the ids {ids:?}").into());
    };
    let (status, read) = call(
        app_over(facade),
        Request::get(format!("/fhir/{}/{id}", group.resource_type)).body(Body::empty())?,
    )
    .await?;
    ensure(status == StatusCode::OK, || {
        format!("the read answered {status}: {read}")
    })?;
    ensure(
        read["meta"]["profile"] == serde_json::json!([group.profile]),
        || format!("the read answered the profile {}", read["meta"]["profile"]),
    )
}

#[tokio::test]
async fn every_clinical_type_is_written_found_and_read_in_a_real_cdr() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let client = CdrClient::new(&CdrConfig::new(cdr.base_url().parse()?))?;
    let set = [Shipped::named("annex-x")
        .ok_or("the set is shipped")?
        .with_parties(false)];
    let keeper = Keeper::new(shipped::library(&set)?, client.clone(), true);
    keeper.settle().await?;
    let sets = programs::read_sets(&set, None)?;
    let templates = programs::fetch_templates(&sets, &client, Some(keeper.library())).await?;
    let compiled = programs::compile_sets(&sets, &templates)?;
    let searches = search::load_sets(&set, None, &compiled)?;
    let (_pix, link) = crate::support::per_identifier(&[]).await;
    let facade = Arc::new(
        Facade::new(
            compiled,
            handle(&Arc::new(MemoryStore::default())),
            client,
            Settings {
                ehr_policy: Policy::CreateOnFirstWrite,
                subject: link,
                ..settings()
            },
        )
        .with_search(searches, Limits::default()),
    );
    let mut failed = Vec::new();
    for group in groups().into_iter().chain([diagnostic_report()]) {
        if let Err(error) = written(&facade, &group).await {
            failed.push(format!("{}: {error}", group.name));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}
