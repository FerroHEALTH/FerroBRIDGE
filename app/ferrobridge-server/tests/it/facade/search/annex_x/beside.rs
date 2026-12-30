// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A diagnosis, two medicines and an allergy another application stored in one
//! composition of the reference CDR, behind the `FERROBRIDGE_E2E` gate: an
//! update of the diagnosis over FHIR changes the diagnosis alone.

use std::collections::BTreeMap;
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
use super::groups::group_alert;
use super::groups::group_allergy_intolerance;
use super::groups::group_condition;
use super::groups::group_encounter;
use super::groups::group_medication_use;
use super::matches;
use super::written::about;
use super::written::shipped_facade;
use crate::facade::app_over;
use crate::facade::call;
use crate::support::PATIENT_SYSTEM;

/// The number of the invented patient.
const NUMBER: &str = "SYN-BESIDE";

/// The query the release note gives a site: one row for each entry of each
/// version, so a version with fewer rows than the one before it lost some.
const ENTRIES_BY_VERSION: &str = "SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, \
     v/commit_audit/change_type/value AS change, v/commit_audit/system_id AS system, \
     x/archetype_node_id AS archetype \
     FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c CONTAINS ENTRY x";

/// Returns how many entries each version of the composition at `address` holds,
/// oldest first, as [`ENTRIES_BY_VERSION`] answers it.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn entries_by_version(base: &str, address: &str) -> Result<Vec<usize>, Box<dyn Error>> {
    let (_, container) = address.rsplit_once('/').ok_or("a container")?;
    let body: serde_json::Value = reqwest::Client::new()
        .post(format!("{base}/query/aql"))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .body(serde_json::json!({ "q": ENTRIES_BY_VERSION }).to_string())
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut counted = BTreeMap::new();
    for row in body["rows"].as_array().ok_or("the query answers rows")? {
        let version = row[1].as_str().ok_or("a version")?;
        if version.starts_with(container) {
            *counted.entry(version.to_owned()).or_insert(0) += 1;
        }
    }
    Ok(counted.into_values().collect())
}

/// Sends `body` to `/fhir{path}` with `method`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn send(
    facade: &Arc<Facade>,
    method: &str,
    path: &str,
    body: &serde_json::Value,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    call(
        app_over(facade),
        Request::builder()
            .method(method)
            .uri(format!("/fhir{path}"))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(body.to_string()))?,
    )
    .await
}

/// Returns the resource of `group` about the invented patient, claiming the
/// profile of the group.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn resource(group: &Group) -> serde_json::Value {
    let mut resource = about(group.resource.clone(), NUMBER);
    resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    resource
}

/// Reads the composition at `address` in the CDR.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn composition(address: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    Ok(reqwest::Client::new()
        .get(address)
        .header("Accept", "application/json")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?)
}

/// Writes the resource of `group` through the facade, and returns the address
/// of its EHR's compositions and the composition it became.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn written(
    facade: &Arc<Facade>,
    group: &Group,
) -> Result<(String, serde_json::Value), Box<dyn Error>> {
    let path = format!("/{}", group.resource_type);
    let (status, created) = send(facade, "POST", &path, &resource(group)).await?;
    ensure(status == StatusCode::CREATED, || {
        format!("the create answered {status}: {created}")
    })?;
    // `meta.source` is the composition's own address in the CDR.
    let source = created["meta"]["source"].as_str().ok_or("the source")?;
    let (compositions, _) = source.rsplit_once('/').ok_or("a composition's address")?;
    Ok((compositions.to_owned(), composition(source).await?))
}

/// Stores the four entries, the medicines as `medicine` states them, as one composition of
/// another application, and returns its address in the CDR.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn stored(
    facade: &Arc<Facade>,
    medicine: &Group,
) -> Result<String, Box<dyn Error>> {
    let (compositions, mut whole) = written(facade, &group_condition()).await?;
    let (_, mut medicines) = written(facade, medicine).await?;
    let (_, allergies) = written(facade, &group_allergy_intolerance()).await?;
    let section = medicines["content"][0]["items"]
        .as_array_mut()
        .ok_or("the medicines stand in a section")?;
    let first = section.first().ok_or("a medicine")?.to_string();
    let second = first
        .replace("387517004", "387207008")
        .replace("Paracetamol", "Ibuprofen");
    ensure(first != second, || String::from("two medicines differ"))?;
    section.push(serde_json::from_str(&second)?);
    let content = whole["content"].as_array_mut().ok_or("content")?;
    for other in [&medicines, &allergies] {
        content.extend(other["content"].as_array().into_iter().flatten().cloned());
    }
    whole["composer"] =
        serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": "Invented Author" });
    whole["context"]["participations"] = serde_json::json!([{
        "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": "witness" },
        "performer": { "_type": "PARTY_IDENTIFIED", "name": "Invented Witness" }
    }]);
    if let Some(members) = whole.as_object_mut() {
        members.remove("feeder_audit");
    }
    unidentified(&mut whole);
    let stored = reqwest::Client::new()
        .post(&compositions)
        .header("Content-Type", "application/json")
        .body(whole.to_string())
        .send()
        .await?;
    let status = stored.status();
    let version = stored
        .headers()
        .get("ETag")
        .and_then(|tag| tag.to_str().ok())
        .map(|tag| tag.trim_start_matches("W/").trim_matches('"').to_owned());
    let answer = stored.text().await?;
    ensure(status.is_success(), || {
        format!("the CDR refused the composition: {status} {answer}")
    })?;
    let version = version.ok_or("the new composition has an ETag")?;
    let container = version.split("::").next().ok_or("a version id")?;
    Ok(format!("{compositions}/{container}"))
}

/// Removes every `uid`, which a new composition takes from the CDR.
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

/// Returns the resources of `kind` that the composition at `address` holds.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn read(
    facade: &Arc<Facade>,
    kind: &str,
    address: &str,
) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let patient = crate::support::pseudonym_of(PATIENT_SYSTEM, NUMBER);
    let query = format!("/{kind}?patient=Patient/{patient}");
    let (status, body) = send(facade, "GET", &query, &serde_json::Value::Null).await?;
    ensure(status == StatusCode::OK, || {
        format!("{query} answered {status}: {body}")
    })?;
    Ok(matches(&body)
        .into_iter()
        .map(|entry| entry["resource"].clone())
        .filter(|resource| {
            resource["meta"]["source"]
                .as_str()
                .is_some_and(|source| source.starts_with(address))
        })
        .map(|mut resource| {
            // The version is the composition's, which every entry shares.
            resource["meta"] = serde_json::Value::Null;
            resource
        })
        .collect())
}

/// Holds the composition at `address` to `stood` in all but the diagnosis.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn kept(stood: &serde_json::Value, stands: &serde_json::Value) {
    for member in ["composer", "context", "category", "language", "territory"] {
        assert_eq!(stood[member], stands[member], "{member} stands as it stood");
    }
    for place in [1, 2] {
        assert_eq!(
            stood["content"][place], stands["content"][place],
            "section {place} stands as it stood"
        );
    }
    assert_ne!(
        stood["content"][0], stands["content"][0],
        "the diagnosis is changed"
    );
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_update_of_the_diagnosis_keeps_the_medicines_the_allergy_and_the_author()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let address = stored(&facade, &group_medication_use()).await?;
    let stood = composition(&address).await?;
    let medicines = read(&facade, "MedicationStatement", &address).await?;
    let allergies = read(&facade, "AllergyIntolerance", &address).await?;
    let diagnoses = read(&facade, "Condition", &address).await?;
    assert_eq!(
        (2, 1, 1),
        (medicines.len(), allergies.len(), diagnoses.len()),
        "the four entries are four resources"
    );
    let id = diagnoses
        .first()
        .and_then(|found| found["id"].as_str())
        .ok_or("the diagnosis has an id")?;

    let mut corrected = resource(&group_condition());
    corrected["id"] = serde_json::json!(id);
    corrected["onsetDateTime"] = serde_json::json!("2026-01-12");
    let (status, body) = send(&facade, "PUT", &format!("/Condition/{id}"), &corrected).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some("2026-01-12"), body["onsetDateTime"].as_str(), "{body}");
    let second = composition(&address).await?;
    kept(&stood, &second);

    corrected["onsetDateTime"] = serde_json::json!("2026-01-14");
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{
            "fullUrl": "urn:uuid:0000-update",
            "request": { "method": "PUT", "url": format!("Condition/{id}") },
            "resource": corrected
        }]
    });
    let (status, body) = send(&facade, "POST", "", &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    kept(&second, &composition(&address).await?);
    let base = cdr.base_url().trim_end_matches('/');
    assert_eq!(
        vec![4, 4, 4],
        entries_by_version(base, &address).await?,
        "each version holds the four entries"
    );

    assert_eq!(
        medicines,
        read(&facade, "MedicationStatement", &address).await?
    );
    assert_eq!(
        allergies,
        read(&facade, "AllergyIntolerance", &address).await?
    );
    assert_eq!(
        Some("2026-01-14"),
        read(&facade, "Condition", &address)
            .await?
            .first()
            .and_then(|found| found["onsetDateTime"].as_str())
    );
    Ok(())
}

#[tokio::test]
async fn the_date_of_one_medicine_changes_and_the_time_all_entries_share_stands()
-> Result<(), Box<dyn Error>> {
    // `dateAsserted` is a date of the one medicine (#3338); `shared.rs` holds the refusal of a
    // date that is the start of the composition.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let address = stored(&facade, &group_medication_use()).await?;
    let stood = composition(&address).await?;
    let medicines = read(&facade, "MedicationStatement", &address).await?;
    let id = medicines
        .first()
        .and_then(|found| found["id"].as_str())
        .ok_or("the medicine has an id")?;

    let mut sent = resource(&group_medication_use());
    sent["id"] = serde_json::json!(id);
    let path = format!("/MedicationStatement/{id}");
    for asserted in [Some("2020-01-01T08:00:00Z"), None] {
        if let Some(asserted) = asserted {
            sent["dateAsserted"] = serde_json::json!(asserted);
        } else {
            sent.as_object_mut().map(|sent| sent.remove("dateAsserted"));
        }
        let (status, body) = send(&facade, "PUT", &path, &sent).await?;
        assert_eq!(StatusCode::OK, status, "{asserted:?}: {body}");
        assert_eq!(asserted, body["dateAsserted"].as_str(), "{body}");
        let stands = composition(&address).await?;
        for member in ["context", "composer"] {
            assert_eq!(stood[member], stands[member], "{member} stands as it stood");
        }
        assert_eq!(
            stood["content"][1]["items"][1], stands["content"][1]["items"][1],
            "the other medicine keeps its own date"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_update_of_a_visit_changes_its_end_and_keeps_the_alert_in_it()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let mut sent = resource(&group_encounter());
    let (status, created) = send(&facade, "POST", "/Encounter", &sent).await?;
    assert_eq!(StatusCode::CREATED, status, "{created}");
    let id = created["id"].as_str().ok_or("an id")?;
    let source = created["meta"]["source"].as_str().ok_or("the source")?;
    let (compositions, version) = source.rsplit_once('/').ok_or("an address")?;
    let container = version.split("::").next().ok_or("a container")?;
    let address = format!("{compositions}/{container}");

    let (_, alert) = written(&facade, &group_alert()).await?;
    let mut alert = alert["content"][0].clone();
    unidentified(&mut alert);
    let mut whole = composition(source).await?;
    assert!(
        whole["context"]["end_time"]["value"].is_string(),
        "the visit has ended: {whole}"
    );
    let mut content = whole["content"].as_array().cloned().unwrap_or_default();
    content.push(alert);
    whole["content"] = serde_json::Value::Array(content);
    let stored = reqwest::Client::new()
        .put(&address)
        .header("Content-Type", "application/json")
        .header("If-Match", format!("\"{version}\""))
        .body(whole.to_string())
        .send()
        .await?;
    let status = stored.status();
    let answer = stored.text().await?;
    assert!(status.is_success(), "{status}: {answer}");

    sent["id"] = serde_json::json!(id);
    sent["period"]["end"] = serde_json::json!("2026-09-04T09:30:00Z");
    let (status, body) = send(&facade, "PUT", &format!("/Encounter/{id}"), &sent).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let after = composition(&address).await?;
    assert!(
        after["context"]["end_time"]["value"]
            .as_str()
            .is_some_and(|end| end.starts_with("2026-09-04T09:30:00")),
        "{after}"
    );
    let entries = after["content"].as_array().ok_or("content")?;
    assert!(
        entries.iter().any(|entry| entry["archetype_node_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("openEHR-EHR-EVALUATION.precaution.v1"))
            && entry.to_string().contains("Latex precautions")),
        "the alert stands: {after}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn each_of_two_medicines_is_updated_where_it_stands() -> Result<(), Box<dyn Error>> {
    // The template is ADL 2: it names `medication_order.v3` where the data says
    // the release version, so an entry looked up by the template's name is not found.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let address = stored(&facade, &group_medication_use()).await?;
    let medicines = read(&facade, "MedicationStatement", &address).await?;
    assert_eq!(2, medicines.len(), "two medicines: {medicines:?}");
    let first = resource(&group_medication_use());
    let second: serde_json::Value = serde_json::from_str(
        &first
            .to_string()
            .replace("387517004", "387207008")
            .replace("Paracetamol", "Ibuprofen"),
    )?;
    for (place, (mut sent, medicine)) in [first, second].into_iter().zip(&medicines).enumerate() {
        let stood = composition(&address).await?;
        let id = medicine["id"].as_str().ok_or("an id")?;
        let dosage = format!("Changed at place {place}");
        sent["id"] = serde_json::json!(id);
        sent["dosage"][0]["text"] = serde_json::json!(dosage);
        let path = format!("/MedicationStatement/{id}");
        let (status, body) = send(&facade, "PUT", &path, &sent).await?;
        assert_eq!(StatusCode::OK, status, "{body}");

        let stands = composition(&address).await?;
        let (before, after) = (
            &stood["content"][1]["items"],
            &stands["content"][1]["items"],
        );
        assert_eq!(Some(2), after.as_array().map(Vec::len), "{after}");
        assert!(
            after[place].to_string().contains(&dosage),
            "the medicine at place {place} is the one changed: {after}"
        );
        assert_eq!(
            before[1 - place],
            after[1 - place],
            "the other medicine stands as it stood"
        );
        for beside in [0, 2] {
            assert_eq!(
                stood["content"][beside], stands["content"][beside],
                "section {beside} stands as it stood"
            );
        }
        let (status, body) = send(&facade, "GET", &path, &serde_json::Value::Null).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        assert_eq!(
            Some(dosage.as_str()),
            body["dosage"][0]["text"].as_str(),
            "{body}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_diagnosis_keeps_the_cause_no_mapping_shows_until_it_is_another_diagnosis()
-> Result<(), Box<dyn Error>> {
    // `at0078` of openEHR-EHR-EVALUATION.problem_diagnosis.v1 is "Cause".
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let mut sent = resource(&group_condition());
    let (status, created) = send(&facade, "POST", "/Condition", &sent).await?;
    assert_eq!(StatusCode::CREATED, status, "{created}");
    let id = created["id"].as_str().ok_or("an id")?.to_owned();
    let source = created["meta"]["source"].as_str().ok_or("the source")?;
    let (compositions, version) = source.rsplit_once('/').ok_or("an address")?;
    let container = version.split("::").next().ok_or("a container")?;
    let address = format!("{compositions}/{container}");
    let mut whole = composition(source).await?;
    whole["content"][0]["items"][0]["data"]["items"]
        .as_array_mut()
        .ok_or("the items of the diagnosis")?
        .push(serde_json::json!({
            "_type": "ELEMENT",
            "archetype_node_id": "at0078",
            "name": { "_type": "DV_TEXT", "value": "Cause" },
            "value": { "_type": "DV_TEXT", "value": "Invented cause" }
        }));
    let stored = reqwest::Client::new()
        .put(&address)
        .header("Content-Type", "application/json")
        .header("If-Match", format!("\"{version}\""))
        .body(whole.to_string())
        .send()
        .await?;
    let status = stored.status();
    let answer = stored.text().await?;
    assert!(status.is_success(), "{status}: {answer}");

    let path = format!("/Condition/{id}");
    sent["id"] = serde_json::json!(id);
    sent["onsetDateTime"] = serde_json::json!("2026-01-12");
    let (status, body) = send(&facade, "PUT", &path, &sent).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some("2026-01-12"), body["onsetDateTime"].as_str(), "{body}");
    let corrected = composition(&address).await?;
    assert!(
        corrected["content"][0]
            .to_string()
            .contains("Invented cause"),
        "the cause stands: {corrected}"
    );

    sent["code"]["coding"][0]["code"] = serde_json::json!("73211009");
    sent["code"]["coding"][0]["display"] = serde_json::json!("Diabetes mellitus");
    let (status, body) = send(&facade, "PUT", &path, &sent).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let another = composition(&address).await?["content"][0].to_string();
    assert!(another.contains("73211009"), "{another}");
    assert!(
        !another.contains("Invented cause"),
        "the cause of the one is not said of the other: {another}"
    );
    Ok(())
}
