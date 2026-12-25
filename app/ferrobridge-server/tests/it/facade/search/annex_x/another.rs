// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every clinical type of the shipped `annex-x` set with an entry about the
//! mother beside the patient's own, in the reference CDR behind the
//! `FERROBRIDGE_E2E` gate: no search, read or count gives the mother's as the
//! patient's (openEHR RM 1.1.0 EHR IM, `ENTRY.subject`), and the query the
//! release note gives a site finds each of them.

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::facade::Facade;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;

use super::Group;
use super::ensure;
use super::groups::diagnostic_report;
use super::groups::groups;
use super::matches;
use super::written::about;
use super::written::shipped_facade;
use crate::facade::app_over;
use crate::facade::call;
use crate::support::PATIENT_SYSTEM;
use crate::support::about_mother;

/// The query that finds every entry about somebody else than the patient.
///
/// The changelog and the book give it to a site.
const FINDER: &str = "SELECT e/ehr_id/value AS ehr_id, c/uid/value AS composition, \
     x/archetype_node_id AS archetype, x/subject/relationship/value AS relationship \
     FROM EHR e CONTAINS COMPOSITION c CONTAINS ENTRY x \
     WHERE EXISTS x/subject/relationship/value OR EXISTS x/subject/name \
     OR EXISTS x/subject/identifiers/id";

/// The query that finds each version of a composition that held such an entry.
///
/// A composition it names and [`FINDER`] does not is one whose entry is gone
/// from the latest version, as after an update that wrote the patient's
/// resource over it.
const EVERY_VERSION: &str = "SELECT e/ehr_id/value AS ehr_id, c/uid/value AS composition, \
     x/archetype_node_id AS archetype, x/subject/relationship/value AS relationship \
     FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c CONTAINS ENTRY x \
     WHERE EXISTS x/subject/relationship/value OR EXISTS x/subject/name \
     OR EXISTS x/subject/identifiers/id";

/// Makes every entry of `content` one about the mother and returns how many
/// it holds, in its sections too.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn all_about_mother(content: &mut serde_json::Value) -> usize {
    content
        .as_array_mut()
        .into_iter()
        .flatten()
        .map(|item| {
            if item["_type"] == "SECTION" {
                return all_about_mother(&mut item["items"]);
            }
            about_mother(item);
            1
        })
        .sum()
}

/// Removes the `uid` of the composition and of each entry, which a new
/// composition takes from the CDR.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn unidentified(node: &mut serde_json::Value) {
    match node {
        serde_json::Value::Object(members) => {
            members.remove("uid");
            members.values_mut().for_each(unidentified);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(unidentified),
        _ => {}
    }
}

/// Answers `GET /fhir/{path}`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn get(
    facade: &Arc<Facade>,
    path: &str,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    call(
        app_over(facade),
        Request::get(format!("/fhir/{path}")).body(Body::empty())?,
    )
    .await
}

/// Searches with `query`, holds the answer to `expected` matches with the word
/// that something was left out, and returns the first match's id.
async fn searched(
    facade: &Arc<Facade>,
    query: &str,
    expected: usize,
) -> Result<Option<String>, Box<dyn Error>> {
    let (status, body) = get(facade, query).await?;
    ensure(status == StatusCode::OK, || {
        format!("{query} answered {status}: {body}")
    })?;
    let found = matches(&body);
    ensure(found.len() == expected, || {
        format!("{query} answered {} matches: {body}", found.len())
    })?;
    ensure(body.to_string().contains("\"suppressed\""), || {
        format!("{query} does not say what it left out: {body}")
    })?;
    Ok(found
        .first()
        .and_then(|entry| entry["resource"]["id"].as_str())
        .map(str::to_owned))
}

/// Stores `composition` as the version after `version` of `container`, its
/// address in the CDR, and returns the version it became.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn next_version(
    http: &reqwest::Client,
    container: &str,
    version: &str,
    composition: &serde_json::Value,
) -> Result<String, Box<dyn Error>> {
    let stored = http
        .put(container)
        .header("Content-Type", "application/json")
        .header("If-Match", format!("\"{version}\""))
        .body(composition.to_string())
        .send()
        .await?;
    let status = stored.status();
    let next = stored
        .headers()
        .get("ETag")
        .and_then(|tag| tag.to_str().ok())
        .map(|tag| tag.trim_start_matches("W/").trim_matches('"').to_owned());
    let answer = stored.text().await?;
    ensure(status.is_success(), || {
        format!("the CDR refused a version after {version}: {status} {answer}")
    })?;
    next.ok_or_else(|| "the new version has no ETag".into())
}

/// Answers a query the release note gives as `(ehr, composition, archetype,
/// relationship)` rows.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn rows_of(base: &str, query: &str) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let answered = reqwest::Client::new()
        .post(format!("{base}/query/aql"))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .body(serde_json::json!({ "q": query }).to_string())
        .send()
        .await?;
    let status = answered.status();
    let text = answered.text().await?;
    ensure(status.is_success(), || format!("{query}: {status} {text}"))?;
    let body: serde_json::Value = serde_json::from_str(&text)?;
    let rows = body["rows"].as_array().ok_or("the query answers rows")?;
    ensure(rows.iter().all(|row| row[3] == "mother"), || {
        format!("a row does not say who the entry is about: {body}")
    })?;
    Ok(rows.clone())
}

/// Commits `mothers`, a composition of `entries` entries about the mother, below
/// `compositions` and holds the CDR to have stored it as such.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn stored_as_mothers(
    http: &reqwest::Client,
    compositions: &str,
    mothers: &serde_json::Value,
    entries: usize,
) -> Result<(), Box<dyn Error>> {
    let stored = http
        .post(compositions)
        .header("Content-Type", "application/json")
        .body(mothers.to_string())
        .send()
        .await?;
    let status = stored.status();
    let location = stored
        .headers()
        .get("Location")
        .and_then(|at| at.to_str().ok())
        .map(str::to_owned);
    let answer = stored.text().await?;
    ensure(status.is_success(), || {
        format!("the CDR refused the mother's: {status} {answer}")
    })?;

    let held: serde_json::Value = http
        .get(location.ok_or("the create names what it stored")?)
        .header("Accept", "application/json")
        .send()
        .await?
        .json()
        .await?;
    ensure(
        held.to_string().matches("\"PARTY_RELATED\"").count() == entries,
        || format!("the CDR does not hold {entries} entries about the mother: {held}"),
    )?;
    Ok(())
}

/// Writes the resource of `group` for a patient of its own and commits the
/// mother's beside it, holds every way out to the patient's own, then makes
/// the patient's own entry the mother's and holds each to nothing, and last
/// writes the patient's over it. Returns how many entries about the mother the
/// record then holds: once in a composition of its own, and once in a version
/// that is no longer the latest.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn beside(facade: &Arc<Facade>, group: &Group) -> Result<usize, Box<dyn Error>> {
    let number = format!("SYN-M-{}", group.name);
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
    // `meta.source` is the composition's own address in the CDR.
    let source = created["meta"]["source"].as_str().ok_or("the source")?;
    let (container, version) = source
        .rsplit_once('/')
        .and_then(|(at, version)| Some((format!("{at}/{}", version.split("::").next()?), version)))
        .ok_or("the composition's version")?;
    let compositions = source
        .rsplit_once('/')
        .map(|(at, _)| at.to_owned())
        .ok_or("the EHR's compositions")?;
    let http = reqwest::Client::new();
    let read = http
        .get(source)
        .header("Accept", "application/json")
        .send()
        .await?;
    let status = read.status();
    let mut patients: serde_json::Value = read.json().await?;
    ensure(status.is_success(), || {
        format!("{source} answered {status}: {patients}")
    })?;
    unidentified(&mut patients);
    let mut mothers = patients.clone();
    let entries = all_about_mother(&mut mothers["content"]);
    ensure(entries > 0, || String::from("the composition has no entry"))?;
    stored_as_mothers(&http, &compositions, &mothers, entries).await?;

    let patient = format!(
        "Patient/{}",
        crate::support::pseudonym_of(PATIENT_SYSTEM, &number)
    );
    let kind = group.resource_type;
    let mut own = None;
    for search in group.searches {
        let query = format!("{kind}?{}", search.replace("Patient/p-1", &patient));
        own = searched(facade, &query, 1).await?;
    }
    let own = own.ok_or("a match has an id")?;
    let counting = format!("{kind}?patient={patient}&_count=0");
    let (status, body) = get(facade, &counting).await?;
    ensure(status == StatusCode::OK && body["total"] == 1, || {
        format!("{counting} answered {status}: {body}")
    })?;

    let second = next_version(&http, &container, version, &mothers).await?;
    let (status, first) = get(facade, &format!("{kind}/{own}/_history/1")).await?;
    ensure(status == StatusCode::OK, || {
        format!("version one was the patient's: {status} {first}")
    })?;
    for path in [format!("{kind}/{own}"), format!("{kind}/{own}/_history/2")] {
        let (status, body) = get(facade, &path).await?;
        ensure(
            status == StatusCode::NOT_FOUND && body["issue"][0]["code"] == "suppressed",
            || format!("{path} answered {status}: {body}"),
        )?;
    }
    searched(facade, &format!("{kind}?patient={patient}"), 0).await?;
    next_version(&http, &container, &second, &patients).await?;
    Ok(entries)
}

/// Answers the first search of `group` over the one composition `held` of the
/// stub CDR, and returns the matches and whether it says it left one out.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn found_in(
    group: &Group,
    held: &serde_json::Value,
) -> Result<(usize, bool), Box<dyn Error>> {
    let harness = super::annex_x().await?;
    super::mount_rows(&harness.cdr, &[super::entry_row(held, group.archetype)?]).await;
    let search = group.searches.first().ok_or("the group has a search")?;
    let query = format!("{}?{search}", group.resource_type);
    let (status, body) = super::get(&harness, &query).await?;
    ensure(status == StatusCode::OK, || {
        format!("{query} answered {status}: {body}")
    })?;
    Ok((
        matches(&body).len(),
        body.to_string().contains("\"suppressed\""),
    ))
}

// An ADL 2 template names an archetype `<id>.v1` where its data says `<id>.v1.0.0`, so an entry is
// found by where it is and not by the name the template has for it.
#[tokio::test]
async fn the_mothers_entry_is_left_out_under_every_template() -> Result<(), Box<dyn Error>> {
    let mut failed = Vec::new();
    // TODO(#3163): a body structure is not stored on its own yet; it comes in here when it is. An
    // encounter is the context of its composition, which holds no entry about anybody.
    for group in groups()
        .into_iter()
        .chain([diagnostic_report()])
        .filter(|group| !["EHDSBodyStructure", "EHDSEncounter"].contains(&group.name))
    {
        let mut composition = super::composition_of(&super::annex_x().await?, &group);
        let own = found_in(&group, &composition).await?;
        all_about_mother(&mut composition["content"]);
        let mothers = found_in(&group, &composition).await?;
        if own != (1, false) || mothers != (0, true) {
            failed.push(format!("{}: {own:?}, then {mothers:?}", group.name));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_mothers_entry_beside_the_patients_is_told_apart_in_either_order()
-> Result<(), Box<dyn Error>> {
    let group = super::group_named("EHDSCondition")?;
    let composition = super::composition_of(&super::annex_x().await?, &group);
    for mothers_place in [0, 1] {
        let mut both = composition.clone();
        let items = both["content"][0]["items"]
            .as_array_mut()
            .ok_or("the problem list holds its entries")?;
        let own = items.first().cloned().ok_or("the patient's problem")?;
        let mut mothers = own.clone();
        about_mother(&mut mothers);
        items.insert(mothers_place, mothers);
        let harness = super::annex_x().await?;
        super::mount_rows(&harness.cdr, &[super::entry_row(&both, group.archetype)?]).await;
        let (status, body) = super::get(&harness, "Condition?patient=Patient/p-1").await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        assert_eq!(1, matches(&body).len(), "mother at {mothers_place}: {body}");
        let id = matches(&body)[0]["resource"]["id"]
            .as_str()
            .ok_or("the match has an id")?
            .to_owned();
        super::mount_read(&harness.cdr, super::VERSION_ONE, &both).await;
        let (status, read) = super::get(&harness, &format!("Condition/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "mother at {mothers_place}: {read}");
    }
    Ok(())
}

#[tokio::test]
async fn no_way_out_gives_the_mothers_entry_as_the_patients() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let base = cdr.base_url().trim_end_matches('/');
    let mut failed = Vec::new();
    let mut entries = 0;
    // TODO(#3163): a body structure on its own is not stored yet, so none is beside the mother's.
    // An encounter is the context of its composition, which holds no entry about anybody.
    for group in groups()
        .into_iter()
        .chain([diagnostic_report()])
        .filter(|group| !["EHDSBodyStructure", "EHDSEncounter"].contains(&group.name))
    {
        match beside(&facade, &group).await {
            Ok(held) => entries += held,
            Err(error) => failed.push(format!("{}: {error}", group.name)),
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");

    assert_eq!(entries, rows_of(base, FINDER).await?.len());
    assert_eq!(
        entries * 2,
        rows_of(base, EVERY_VERSION).await?.len(),
        "the entry an update wrote over stands in the version before it"
    );
    Ok(())
}
