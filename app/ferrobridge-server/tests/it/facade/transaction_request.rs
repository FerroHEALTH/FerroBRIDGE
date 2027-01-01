// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A transaction entry is the interaction its `request` names: "Each entry
//! SHALL carry request details (Bundle.entry.request)", processed "as if they
//! were an individual interaction" (<https://hl7.org/fhir/R4/http.html#transaction>,
//! §3.1.0.11), in the order and with the all-or-nothing rule of §3.1.0.11.2.

use std::error::Error;
use std::time::Duration;

use http::StatusCode;

use super::BASE_URL;
use super::EHR_ID;
use super::Harness;
use super::VERSION_ONE;
use super::condition;
use super::first_issue;
use super::harness;
use super::named;
use super::post_transaction;
use super::revised_condition;
use super::stub::ECHOED;
use super::stub::Echo;
use super::stub::mount_echo_tracked;
use super::stub::mount_ehr;
use super::transaction_of;

/// Returns a transaction Bundle of `entries`, each a `(request, resource)`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn bundle_of(entries: &[(serde_json::Value, Option<serde_json::Value>)]) -> serde_json::Value {
    let entries: Vec<serde_json::Value> = entries
        .iter()
        .enumerate()
        .map(|(position, (request, resource))| {
            let mut entry = serde_json::json!({
                "fullUrl": format!("urn:uuid:0000-entry-{position}"),
                "request": request,
            });
            if let Some(resource) = resource {
                entry["resource"] = resource.clone();
            }
            entry
        })
        .collect();
    serde_json::json!({ "resourceType": "Bundle", "type": "transaction", "entry": entries })
}

/// Returns how many contributions the stub CDR received.
async fn contributions(harness: &Harness) -> usize {
    harness
        .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
}

/// Commits the synthetic Condition through a transaction on an echo CDR and
/// returns the harness and the logical id the facade gave it.
async fn created() -> Result<(Harness, String), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo_tracked(&harness.cdr, ECHOED, Echo::Sent, Duration::ZERO).await;
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-first", condition())]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let location = body["entry"][0]["response"]["location"]
        .as_str()
        .ok_or("the create answers a location")?;
    let id = location
        .strip_prefix(&format!("{BASE_URL}/Condition/"))
        .and_then(|rest| rest.split('/').next())
        .ok_or(format!("{location} is no Condition location"))?
        .to_owned();
    Ok((harness, id))
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_entry_without_a_request_refuses_the_bundle() -> Result<(), Box<dyn Error>> {
    // R4 Bundle invariant bdl-3: "entry.request mandatory for
    // batch/transaction/history"; failed basic validation is a 400
    // (http.html#create, §3.1.0.8).
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{ "fullUrl": "urn:uuid:0000-bare", "resource": condition() }]
    });
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    assert_eq!(
        Some("Bundle.entry[0].request"),
        first_issue(&body)["expression"][0].as_str(),
        "{body}"
    );
    assert_eq!(0, contributions(&harness).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_delete_entry_refuses_the_bundle_with_four_hundred_and_five() -> Result<(), Box<dyn Error>>
{
    // "If the server refuses to delete resources of that type as a blanket
    // policy, then it should return the 405 Method not allowed status code"
    // (http.html#delete, §3.1.0.7), and a transaction rejects all (§3.1.0.11.2).
    let (harness, id) = created().await?;
    let bundle = bundle_of(&[
        (
            serde_json::json!({ "method": "POST", "url": "Condition" }),
            Some(condition()),
        ),
        (
            serde_json::json!({ "method": "DELETE", "url": format!("Condition/{id}") }),
            None,
        ),
    ]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::METHOD_NOT_ALLOWED, status, "{body}");
    assert_eq!(
        Some("Bundle.entry[1].request.method"),
        first_issue(&body)["expression"][0].as_str(),
        "{body}"
    );
    assert_eq!(
        1,
        contributions(&harness).await,
        "nothing more is committed"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_patch_entry_refuses_the_bundle_with_four_hundred_and_five() -> Result<(), Box<dyn Error>>
{
    // This server implements no patch, and its CapabilityStatement names none.
    let (harness, id) = created().await?;
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "PATCH", "url": format!("Condition/{id}") }),
        None,
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::METHOD_NOT_ALLOWED, status, "{body}");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_put_entry_updates_the_resource_its_url_names_in_one_contribution()
-> Result<(), Box<dyn Error>> {
    // A PUT entry is the update of the id its request.url names (http.html#update,
    // §3.1.0.4): a modification (openEHR terminology code 251) following the
    // version the CDR holds (`ehr-codegen.openapi.yaml`, `UpdateVersion`).
    let (harness, id) = created().await?;
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "PUT", "url": format!("Condition/{id}") }),
        Some(named(revised_condition(), &id)),
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let response = &body["entry"][0]["response"];
    assert_eq!(Some("200 OK"), response["status"].as_str(), "{body}");
    assert_eq!(
        Some(format!("{BASE_URL}/Condition/{id}/_history/2").as_str()),
        response["location"].as_str(),
        "the same resource, one version on: {body}"
    );
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .ok_or("the update's contribution was sent")?;
    let version = sent["versions"]
        .as_array()
        .and_then(|versions| versions.first())
        .ok_or("the contribution carries a version")?;
    assert_eq!(
        Some(VERSION_ONE),
        version["preceding_version_uid"]["value"].as_str(),
        "{sent}"
    );
    assert_eq!(
        Some("251"),
        version["commit_audit"]["change_type"]["defining_code"]["code_string"].as_str(),
        "{sent}"
    );
    Ok(())
}

/// R4 http.html, §3.1.0.5: an update that names another version than the latest is a `412`, and
/// `Bundle.entry.request.ifMatch` is that condition for an entry.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_put_entry_that_follows_another_version_refuses_the_bundle() -> Result<(), Box<dyn Error>>
{
    let (harness, id) = created().await?;
    let following = |version: &str| {
        let url = format!("Condition/{id}");
        let request = serde_json::json!({ "method": "PUT", "url": url, "ifMatch": version });
        bundle_of(&[(request, Some(named(revised_condition(), &id)))])
    };
    let before = contributions(&harness).await;
    let whole = super::VERSION_TWO;
    for version in ["W/\"2\"", whole] {
        let (status, body) = post_transaction(&harness, &following(version)).await?;
        assert_eq!(StatusCode::PRECONDITION_FAILED, status, "{version}: {body}");
        assert_eq!(before, contributions(&harness).await, "{version}");
    }
    let (status, body) = post_transaction(&harness, &following("W/\"1\"")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok(())
}

#[tokio::test]
async fn a_put_entry_over_a_draft_refuses_the_bundle_and_writes_nothing()
-> Result<(), Box<dyn Error>> {
    assert_bundle_refused(
        super::stub::INCOMPLETE,
        "a draft of this composition is open",
    )
    .await
}

/// The update in it would make the composition current again (#3905).
#[tokio::test]
async fn a_put_entry_over_an_inactive_version_refuses_the_bundle_and_writes_nothing()
-> Result<(), Box<dyn Error>> {
    assert_bundle_refused(super::drafts::INACTIVE, "marked as no longer valid for use").await
}

/// Asserts that a Bundle with an update over a latest version in `state` is refused with `why`, and
/// that nothing of it is written.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn assert_bundle_refused(state: &str, why: &str) -> Result<(), Box<dyn Error>> {
    // openEHR RM 1.1.0 Common, §Version Lifecycle: an update commits a complete
    // version, which would finish the draft in its author's place (#3248).
    let (harness, id) = created().await?;
    super::stub::version_mock(
        "version",
        (super::VERSION_TWO, state, super::stub::COMMITTED),
        Some(&harness.composition()),
    )
    .with_priority(1)
    .mount(&harness.cdr)
    .await;
    let contributions = format!("/ehr/{EHR_ID}/contribution");
    let before = harness.received("POST", &contributions).await;
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "PUT", "url": format!("Condition/{id}") }),
        Some(named(revised_condition(), &id)),
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    assert!(body.to_string().contains(why), "{body}");
    let after = harness.received("POST", &contributions).await;
    assert_eq!(before, after, "nothing is written");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_put_entry_of_an_id_no_mapping_knows_refuses_the_bundle() -> Result<(), Box<dyn Error>> {
    // `updateCreate` is false, so the update of an unknown id is a 404, as the
    // single update answers it (http.html#update, §3.1.0.4).
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "PUT", "url": "Condition/neverissued" }),
        Some(named(condition(), "neverissued")),
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    assert_eq!(0, contributions(&harness).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_put_entry_whose_resource_names_another_id_refuses_the_bundle()
-> Result<(), Box<dyn Error>> {
    // "If no id element is provided, or the id disagrees with the id in the
    // URL, the server SHALL respond with an HTTP 400" (http.html#update).
    let (harness, id) = created().await?;
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "PUT", "url": format!("Condition/{id}") }),
        Some(named(condition(), "another")),
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    assert_eq!(
        Some("Bundle.entry[0].resource.id"),
        first_issue(&body)["expression"][0].as_str(),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn two_put_entries_of_one_resource_refuse_the_bundle() -> Result<(), Box<dyn Error>> {
    // "If any resource identities ... overlap in steps 1-3, then the
    // transaction SHALL fail" (http.html#transaction, §3.1.0.11.2).
    let (harness, id) = created().await?;
    let put = (
        serde_json::json!({ "method": "PUT", "url": format!("Condition/{id}") }),
        Some(named(revised_condition(), &id)),
    );
    let (status, body) = post_transaction(&harness, &bundle_of(&[put.clone(), put])).await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    assert_eq!(
        1,
        contributions(&harness).await,
        "nothing more is committed"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_conditional_put_entry_that_finds_one_resource_updates_it() -> Result<(), Box<dyn Error>>
{
    // "One Match, no resource id provided ... The server performs the update
    // against the matching resource" (http.html#cond-update, §3.1.0.4.3).
    let (harness, id) = created().await?;
    let mut resource = revised_condition();
    if let Some(members) = resource.as_object_mut() {
        members.remove("id");
    }
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "PUT", "url": format!("Condition?_id={id}") }),
        Some(resource),
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        Some(format!("{BASE_URL}/Condition/{id}/_history/2").as_str()),
        body["entry"][0]["response"]["location"].as_str(),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_conditional_put_entry_that_finds_nothing_and_names_no_id_creates()
-> Result<(), Box<dyn Error>> {
    // "No matches, no id provided: The server creates the resource" (§3.1.0.4.3).
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo_tracked(&harness.cdr, ECHOED, Echo::Sent, Duration::ZERO).await;
    let mut resource = condition();
    if let Some(members) = resource.as_object_mut() {
        members.remove("id");
    }
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "PUT", "url": "Condition?_id=notrecordedyet" }),
        Some(resource),
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        Some("201 Created"),
        body["entry"][0]["response"]["status"].as_str(),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_conditional_put_entry_that_finds_nothing_and_names_an_id_refuses_the_bundle()
-> Result<(), Box<dyn Error>> {
    // "No matches, id provided: ... (or rejects it, if it does not support
    // Update as Create)" (§3.1.0.4.3); this server declares `updateCreate` false.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "PUT", "url": "Condition?_id=notrecordedyet" }),
        Some(named(condition(), "notrecordedyet")),
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    assert_eq!(0, contributions(&harness).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_get_entry_is_answered_after_the_writes_in_its_place() -> Result<(), Box<dyn Error>> {
    // GET interactions are processed after the POST and PUT ones
    // (http.html#transaction, §3.1.0.11.2), and the response keeps the
    // request's order (§3.1.0.11.3).
    let (harness, id) = created().await?;
    let bundle = bundle_of(&[
        (
            serde_json::json!({ "method": "GET", "url": format!("Condition/{id}") }),
            None,
        ),
        (
            serde_json::json!({ "method": "POST", "url": "Condition" }),
            Some(condition()),
        ),
    ]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        Some("200 OK"),
        body["entry"][0]["response"]["status"].as_str(),
        "{body}"
    );
    assert_eq!(
        Some(id.as_str()),
        body["entry"][0]["resource"]["id"].as_str(),
        "{body}"
    );
    assert_eq!(
        Some("201 Created"),
        body["entry"][1]["response"]["status"].as_str(),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_empty_transaction_answers_an_empty_response() -> Result<(), Box<dyn Error>> {
    // "It is not an error if the submitted bundle has no resources in it"
    // (http.html#transaction, §3.1.0.11.2).
    let harness = harness().await;
    let bundle = serde_json::json!({ "resourceType": "Bundle", "type": "transaction" });
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some("transaction-response"), body["type"].as_str());
    assert_eq!(0, contributions(&harness).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_document_is_refused_with_the_way_it_goes() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    for (kind, is_shown_the_way) in [("document", true), ("collection", false)] {
        let bundle = serde_json::json!({ "resourceType": "Bundle", "type": kind });
        let (status, body) = post_transaction(&harness, &bundle).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
        let said = body.to_string();
        assert_eq!(is_shown_the_way, said.contains("$toopenehr"), "{said}");
    }
    assert_eq!(0, contributions(&harness).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_head_entry_refuses_the_bundle_with_four_hundred_and_five() -> Result<(), Box<dyn Error>>
{
    // A server that does not support HEAD answers "405 ("method not allowed")"
    // (http.html §3.1.0.15).
    let (harness, id) = created().await?;
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "HEAD", "url": format!("Condition/{id}") }),
        None,
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::METHOD_NOT_ALLOWED, status, "{body}");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_entry_with_a_method_outside_the_http_verbs_refuses_the_bundle()
-> Result<(), Box<dyn Error>> {
    // `Bundle.entry.request.method` is bound to the R4 `http-verb` value set
    // (GET, HEAD, POST, PUT, DELETE, PATCH); another code fails basic
    // validation, which is a 400 (http.html#create, §3.1.0.8).
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let bundle = bundle_of(&[(
        serde_json::json!({ "method": "TRACE", "url": "Condition" }),
        Some(condition()),
    )]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    assert_eq!(0, contributions(&harness).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_label_of_the_bundle_refuses_all_of_it() -> Result<(), Box<dyn Error>> {
    // A label of the Bundle is about each resource in it, and no composition holds one.
    let labelled = |kind: &str, code: &str| {
        let mut bundle = transaction_of(&[("urn:uuid:0000-first", condition())]);
        bundle["type"] = serde_json::json!(kind);
        bundle["meta"] = serde_json::json!({ "security": [{
            "system": "http://terminology.hl7.org/CodeSystem/v3-Confidentiality",
            "code": code
        }] });
        bundle
    };
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo_tracked(&harness.cdr, ECHOED, Echo::Sent, Duration::ZERO).await;
    for kind in ["transaction", "batch"] {
        let (status, body) = post_transaction(&harness, &labelled(kind, "R")).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{kind}: {body}");
        assert_eq!(
            Some("Bundle.meta.security[0]"),
            first_issue(&body)["expression"][0].as_str(),
            "{kind}: {body}"
        );
    }
    assert_eq!(0, contributions(&harness).await);
    let (status, body) = post_transaction(&harness, &labelled("transaction", "L")).await?;
    assert_eq!(StatusCode::OK, status, "a level up to normal: {body}");
    assert_eq!(1, contributions(&harness).await);
    Ok(())
}
