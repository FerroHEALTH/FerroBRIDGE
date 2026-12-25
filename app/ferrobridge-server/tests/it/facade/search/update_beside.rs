// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update of the one diagnosis of a composition keeps what another
//! application stored beside it: the entry of another archetype and the
//! author (R4 http.html §3.1.0.4, an update replaces the resource it names).

use std::error::Error;
use std::time::Duration;

use http::StatusCode;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::super::EHR_ID;
use super::super::Harness;
use super::super::VERSION_ONE;
use super::super::call;
use super::super::named;
use super::super::post_transaction;
use super::super::stub::ECHOED;
use super::super::stub::Echo;
use super::super::stub::mount_echo_tracked;
use super::super::stub::mount_ehr;
use super::super::stub::mount_read;
use super::AQL;
use super::diagnosis;
use super::entry_update::EchoUpdate;
use super::entry_update::carries;
use super::entry_update::coded;
use super::entry_update::container_path;
use super::entry_update::diagnoses;
use super::entry_update::put;
use super::entry_update::revised;
use super::entry_update::updated;
use super::get;
use super::matches;
use super::node_row;
use super::result_set;
use super::searching;

/// The archetype of the entry the other application stored.
const ALLERGY: &str = "openEHR-EHR-EVALUATION.adverse_reaction_risk.v2";

/// Returns the composition of another application, a diagnosis `SYN-001` with
/// an allergy after it, once the CDR serves it, and the id a search gives the
/// diagnosis.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn stored(harness: &Harness) -> Result<(serde_json::Value, String), Box<dyn Error>> {
    let mut composition = coded(harness, "SYN-001");
    let entry = diagnosis(&composition);
    let mut allergy = entry.clone();
    allergy["archetype_node_id"] = serde_json::json!(ALLERGY);
    allergy["archetype_details"]["archetype_id"]["value"] = serde_json::json!(ALLERGY);
    composition["content"]
        .as_array_mut()
        .ok_or("the composition has content")?
        .push(allergy);
    composition["composer"] =
        serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": "Invented Author" });
    if let Some(members) = composition.as_object_mut() {
        members.remove("feeder_audit");
    }
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(result_set(&[node_row(
                VERSION_ONE,
                &composition,
                &entry,
            )])),
        )
        .mount(&harness.cdr)
        .await;
    let (status, body) = get(harness, "Condition?code=SYN-001").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let id = matches(&body)
        .first()
        .and_then(|entry| entry["resource"]["id"].as_str())
        .ok_or("the search answers one match with an id")?
        .to_owned();
    Ok((composition, id))
}

/// Holds `sent`, the version the CDR was given, to `stood` with the diagnosis
/// alone replaced by one coded `SYN-002`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn only_the_diagnosis_changed(stood: &serde_json::Value, sent: &serde_json::Value) {
    let entries = diagnoses(sent);
    assert_eq!(1, entries.len(), "one diagnosis stays one: {sent}");
    assert!(
        entries.iter().all(|entry| carries(entry, "SYN-002")),
        "the diagnosis is the one sent: {sent}"
    );
    assert_eq!(
        stood["content"][1], sent["content"][1],
        "the allergy stands as it stood"
    );
    for member in ["composer", "context", "category", "language", "territory"] {
        assert_eq!(stood[member], sent[member], "{member} stands as it stood");
    }
}

#[tokio::test]
async fn an_update_of_the_only_diagnosis_keeps_the_allergy_and_the_author()
-> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let (composition, id) = stored(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(container_path()))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;

    let (status, body) = call(harness.app(), put(&id, &revised(&id, "SYN-002"), None)?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    only_the_diagnosis_changed(&composition, &updated(&harness).await?);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_update_in_a_transaction_keeps_the_allergy_and_the_author() -> Result<(), Box<dyn Error>>
{
    let harness = searching().await;
    let (composition, id) = stored(&harness).await?;
    mount_ehr(&harness.cdr).await;
    mount_echo_tracked(&harness.cdr, ECHOED, Echo::Sent, Duration::ZERO)
        .await
        .lock()
        .map_err(|_poisoned| "the echo record is readable")?
        .seed(VERSION_ONE, composition.clone());

    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{
            "fullUrl": "urn:uuid:0000-update",
            "request": { "method": "PUT", "url": format!("Condition/{id}") },
            "resource": named(revised(&id, "SYN-002"), &id)
        }]
    });
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let requests = harness.cdr.received_requests().await.unwrap_or_default();
    let contribution = requests
        .iter()
        .find(|request| request.url.path() == format!("/ehr/{EHR_ID}/contribution"))
        .ok_or("the CDR took a contribution")?;
    let contribution: serde_json::Value = serde_json::from_slice(&contribution.body)?;
    only_the_diagnosis_changed(&composition, &contribution["versions"][0]["data"]);
    Ok(())
}
