// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every clinical type of the shipped `annex-x` set against the reference
//! CDR, behind the `FERROBRIDGE_E2E` gate: written, found by each of its
//! searches, read back and compared field by field with what was sent, with
//! only what the server ships.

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
pub(super) fn about(value: serde_json::Value, number: &str) -> serde_json::Value {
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

/// Whether `sent` and `back` state one value: numbers by their value, and
/// dates with a time by the instant they name.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn same(sent: &serde_json::Value, back: &serde_json::Value) -> bool {
    let instant = |value: &serde_json::Value| value.as_str()?.parse::<jiff::Timestamp>().ok();
    let decimal = |value: &serde_json::Value| value.as_f64().map(f64::to_bits);
    sent == back
        || decimal(sent).is_some_and(|number| decimal(back) == Some(number))
        || instant(sent).is_some_and(|at| instant(back) == Some(at))
}

/// One resource as it was sent, with the resources it contains, and the
/// facade it is read back from.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
struct Comparison<'a> {
    /// The facade.
    facade: &'a Arc<Facade>,
    /// The resource sent, which holds the contained ones.
    sent: &'a serde_json::Value,
}

#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
impl Comparison<'_> {
    /// Returns the path of every field of `sent` that `back` does not hold
    /// with the same value, each below `at`.
    ///
    /// The subject travels as a number and comes back as a reference, a
    /// contained resource comes back as a resource of its own, and an item of
    /// a list may come back at another place, so none of the three is a loss.
    async fn lost(
        &self,
        sent: &serde_json::Value,
        back: &serde_json::Value,
        at: &str,
    ) -> Result<Vec<String>, Box<dyn Error>> {
        if let Some(id) = sent["reference"]
            .as_str()
            .and_then(|target| target.strip_prefix('#'))
        {
            return self.contained(id, back, at).await;
        }
        match (sent, back) {
            (serde_json::Value::Object(members), _) => {
                let mut lost = Vec::new();
                for (name, member) in members {
                    let apart = matches!(name.as_str(), "contained" | "id" | "meta")
                        || member["identifier"]["system"] == PATIENT_SYSTEM;
                    if !apart {
                        let below = format!("{at}.{name}");
                        lost.extend(Box::pin(self.lost(member, &back[name], &below)).await?);
                    }
                }
                Ok(lost)
            }
            (serde_json::Value::Array(items), _) => {
                let held = back.as_array().map_or_default(Vec::as_slice);
                let mut lost = Vec::new();
                for (position, item) in items.iter().enumerate() {
                    let below = format!("{at}[{position}]");
                    let mut fewest: Option<Vec<String>> = None;
                    for candidate in held {
                        let missing = Box::pin(self.lost(item, candidate, &below)).await?;
                        if fewest
                            .as_ref()
                            .is_none_or(|least| missing.len() < least.len())
                        {
                            fewest = Some(missing);
                        }
                    }
                    lost.extend(fewest.unwrap_or_else(|| vec![below]));
                }
                Ok(lost)
            }
            _ if same(sent, back) => Ok(Vec::new()),
            _ => Ok(vec![format!("{at} (sent {sent}, read {back})")]),
        }
    }

    /// Compares the contained resource `id` with the resource `back`
    /// references.
    async fn contained(
        &self,
        id: &str,
        back: &serde_json::Value,
        at: &str,
    ) -> Result<Vec<String>, Box<dyn Error>> {
        let sent = self.sent["contained"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|resource| resource["id"] == id)
            .ok_or_else(|| format!("the fixture contains no {id}"))?;
        let Some(reference) = back["reference"].as_str() else {
            return Ok(vec![format!("{at} (no resource comes back for #{id})")]);
        };
        let (status, read) = call(
            app_over(self.facade),
            Request::get(format!("/fhir/{reference}")).body(Body::empty())?,
        )
        .await?;
        if status != StatusCode::OK {
            return Ok(vec![format!("{at} ({reference} answers {status})")]);
        }
        Box::pin(self.lost(sent, &read, &format!("{at}->{id}"))).await
    }
}

/// Writes the resource of `group` for a patient of its own, holds each of its
/// searches to that one resource, reads it back, and returns the fields that
/// did not come back.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn written(facade: &Arc<Facade>, group: &Group) -> Result<Vec<String>, Box<dyn Error>> {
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
    )?;
    let sent = if posted == group.resource_type {
        &resource
    } else {
        resource["contained"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|contained| contained["resourceType"] == group.resource_type)
            .ok_or("the fixture contains the type")?
    };
    Comparison {
        facade,
        sent: &resource,
    }
    .lost(sent, &read, group.resource_type)
    .await
}

/// Returns a facade over `cdr` that runs the shipped set with no party
/// context, its templates stored by the server itself, and the stub identity
/// source it asks.
pub(super) async fn shipped_facade(
    cdr: &containers::Cdr,
) -> Result<(wiremock::MockServer, Arc<Facade>), Box<dyn Error>> {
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
    let (pix, link) = crate::support::per_identifier(&[]).await;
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
    Ok((pix, facade))
}

#[tokio::test]
async fn every_clinical_type_is_written_found_and_read_in_a_real_cdr() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let mut failed = Vec::new();
    for group in groups().into_iter().chain([diagnostic_report()]) {
        match written(&facade, &group).await {
            Ok(lost) => failed.extend(
                lost.into_iter()
                    .map(|field| format!("{}: {field} does not come back", group.name)),
            ),
            Err(error) => failed.push(format!("{}: {error}", group.name)),
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}

/// Three resources whose status takes back what they say: a refuted
/// diagnosis, a stopped medicine and a weight entered in error, each as the
/// element that says so.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn taken_back() -> [(&'static str, &'static str, serde_json::Value); 3] {
    [
        (
            "EHDSCondition",
            "verificationStatus",
            serde_json::json!({ "coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
                "code": "refuted"
            }]}),
        ),
        ("EHDSMedicationUse", "status", serde_json::json!("stopped")),
        (
            "EHDSObservation",
            "status",
            serde_json::json!("entered-in-error"),
        ),
    ]
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_status_that_takes_the_content_back_is_kept_or_refused() -> Result<(), Box<dyn Error>> {
    // FHIR R4 conformance-rules.html §2.1.0.4: a modifier element cannot be safely ignored.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let mut failed = Vec::new();
    for (name, element, value) in taken_back() {
        let group = super::group_named(name)?;
        let mut resource = about(group.resource.clone(), &format!("SYN-BACK-{name}"));
        resource["meta"] = serde_json::json!({ "profile": [group.profile] });
        resource[element] = value.clone();
        let (status, created) = call(
            app_over(&facade),
            Request::post(format!("/fhir/{}", group.resource_type))
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(resource.to_string()))?,
        )
        .await?;
        if status == StatusCode::UNPROCESSABLE_ENTITY {
            continue;
        }
        let id = created["id"].as_str().unwrap_or_default();
        let (_, read) = call(
            app_over(&facade),
            Request::get(format!("/fhir/{}/{id}", group.resource_type)).body(Body::empty())?,
        )
        .await?;
        if read[element] != value {
            failed.push(format!(
                "{}.{element}: sent {value}, answered {status}, read back {}",
                group.resource_type, read[element]
            ));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    Ok(())
}
