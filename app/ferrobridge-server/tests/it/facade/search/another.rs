// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An entry about somebody else than the patient, such as a diagnosis of the
//! mother, is no resource of the patient on any way out of the facade (#3209).
//!
//! `ENTRY.subject` says whom an entry is about (openEHR RM 1.1.0 EHR IM). How
//! the facade says that it held one back is our own design: a read answers a
//! `404` with the reason, a search leaves it out and counts it.

use axum::body::Body;
use http::Request;
use http::StatusCode;
use std::error::Error;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::super::Harness;
use super::super::VERSION_ONE;
use super::super::call;
use super::super::stub::mount_read;
use super::super::stub::mount_version_read;
use super::counts;
use super::entries::code_of;
use super::entries::id_of;
use super::entries::two_diagnoses;
use super::entry_update::put;
use super::get;
use super::matches;
use super::mount_count;
use super::mount_rows;
use super::node_row;
use super::queries;
use super::row;
use super::searching;
use crate::support::about_mother;

/// Returns the composition of two diagnoses, the second about the mother.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn beside_the_mothers(harness: &Harness) -> serde_json::Value {
    let (mut composition, _, _) = two_diagnoses(harness);
    about_mother(&mut composition["content"][1]);
    composition
}

/// Returns the issue the searchset `body` carries of what it left out.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn left_out(body: &serde_json::Value) -> Option<&serde_json::Value> {
    body["entry"]
        .as_array()?
        .iter()
        .filter(|entry| entry["search"]["mode"] == "outcome")
        .flat_map(|entry| entry["resource"]["issue"].as_array().into_iter().flatten())
        .find(|issue| issue["code"] == "suppressed")
}

#[tokio::test]
async fn a_search_leaves_the_mothers_diagnosis_out_and_counts_it() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let composition = beside_the_mothers(&harness);
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(&harness, "Condition?patient=p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    assert_eq!(1, found.len(), "{body}");
    assert_eq!(Some("SYN-001"), code_of(found[0]), "{body}");
    assert_eq!(Some(1), body["total"].as_u64(), "{body}");
    assert!(!body.to_string().contains("SYN-002"), "{body}");
    let issue = left_out(&body).ok_or("the search says what it left out")?;
    assert_eq!("information", issue["severity"], "{issue}");
    assert!(
        issue["diagnostics"]
            .as_str()
            .is_some_and(|text| text.starts_with("1 matching entries")),
        "{issue}"
    );
    Ok(())
}

#[tokio::test]
async fn a_search_on_the_mothers_own_code_finds_nothing_and_says_why() -> Result<(), Box<dyn Error>>
{
    let harness = searching().await;
    let composition = beside_the_mothers(&harness);
    let mothers = composition["content"][1].clone();
    mount_rows(
        &harness.cdr,
        &[node_row(VERSION_ONE, &composition, &mothers)],
    )
    .await;
    let (status, body) = get(&harness, "Condition?code=SYN-002").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(matches(&body).is_empty(), "{body}");
    assert_eq!(Some(0), body["total"].as_u64(), "{body}");
    assert!(left_out(&body).is_some(), "{body}");
    Ok(())
}

#[tokio::test]
async fn a_count_asks_the_cdr_for_the_patients_entries_alone() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let composition = beside_the_mothers(&harness);
    mount_count(&harness.cdr, std::slice::from_ref(&composition)).await;
    let (status, body) = get(&harness, "Condition?patient=p-1&_count=0").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some(1), body["total"].as_u64(), "{body}");
    let sent = queries(&harness).await;
    assert_eq!(1, sent.len(), "one count query and no row read: {sent:?}");
    let text = counts(&sent)
        .first()
        .copied()
        .ok_or("the count query ran")?;
    assert!(
        text.contains("NOT EXISTS x/subject/relationship/value"),
        "the condition stands in the AQL: {text}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_subject_named_by_a_reference_alone_is_counted_by_its_rows() -> Result<(), Box<dyn Error>>
{
    // openEHR RM Common, PARTY_IDENTIFIED: a party may have an `external_ref`
    // and nothing else, as a PARTY_SELF may, and AQL reads no class of a value.
    let harness = searching().await;
    let (mut composition, _, _) = two_diagnoses(&harness);
    let reference = serde_json::json!({
        "_type": "PARTY_REF", "namespace": "synthetic", "type": "PERSON",
        "id": {"_type": "GENERIC_ID", "value": "synthetic-donor", "scheme": "synthetic"}
    });
    composition["content"][1]["subject"] =
        serde_json::json!({ "_type": "PARTY_IDENTIFIED", "external_ref": reference });
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    mount_count(&harness.cdr, std::slice::from_ref(&composition)).await;
    let (status, body) = get(&harness, "Condition?patient=p-1&_count=0").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some(1), body["total"].as_u64(), "{body}");

    // The patient named by a reference is the patient.
    let harness = searching().await;
    composition["content"][1]["subject"] =
        serde_json::json!({ "_type": "PARTY_SELF", "external_ref": reference });
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    mount_count(&harness.cdr, std::slice::from_ref(&composition)).await;
    let (status, body) = get(&harness, "Condition?patient=p-1&_count=0").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some(2), body["total"].as_u64(), "{body}");
    Ok(())
}

#[tokio::test]
async fn a_read_a_version_read_and_an_update_say_why_they_give_nothing()
-> Result<(), Box<dyn Error>> {
    // An id given out before the entry was known to be the mother's still
    // names that entry, and answers no resource of the patient.
    let harness = searching().await;
    let (composition, _, _) = two_diagnoses(&harness);
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(&harness, "Condition?patient=p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let ids: Vec<String> = matches(&body)
        .into_iter()
        .filter_map(|entry| id_of(entry).map(str::to_owned))
        .collect();
    let [patients, mothers] = ids.as_slice() else {
        return Err(format!("two diagnoses, two ids: {ids:?}").into());
    };

    let composition = beside_the_mothers(&harness);
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    mount_version_read(&harness.cdr, VERSION_ONE, &composition).await;
    Mock::given(matchers::method("PUT"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&harness.cdr)
        .await;
    let read = |path: String| Request::get(path).body(Body::empty());
    let mut revised = super::super::condition();
    revised["code"]["coding"][0]["code"] = "SYN-003".into();
    for request in [
        read(format!("/fhir/Condition/{mothers}"))?,
        read(format!("/fhir/Condition/{mothers}/_history/1"))?,
        put(mothers, &revised, None)?,
    ] {
        let asked = format!("{} {}", request.method(), request.uri());
        let (status, body) = call(harness.app(), request).await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{asked}: {body}");
        assert_eq!("suppressed", body["issue"][0]["code"], "{asked}: {body}");
        assert!(
            body["issue"][0]["diagnostics"]
                .as_str()
                .is_some_and(|text| text.contains("about somebody else than the patient")),
            "{asked}: {body}"
        );
        assert!(!body.to_string().contains("SYN-002"), "{asked}: {body}");
    }
    let (status, body) = call(harness.app(), read(format!("/fhir/Condition/{patients}"))?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        Some("SYN-001"),
        body["code"]["coding"][0]["code"].as_str(),
        "{body}"
    );
    Ok(())
}
