// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `Device` or a `Medication` that is an entry of a transaction itself, beside the
//! statement that refers to it, as a patient summary sends them (#3561).

use std::error::Error;

use http::StatusCode;
use serde_json::json;

use super::EHR_ID;
use super::VERSION_ONE;
use super::annex_x;
use super::groups::group_device_use;
use super::groups::group_medication_use;
use crate::facade::post_transaction;
use crate::facade::stub::Echo;
use crate::facade::stub::mount_echo;
use crate::facade::stub::mount_ehr;

/// The container of the composition the stub commits.
const COMMITTED: &[&str] = &["8849182c-82ad-4088-a07f-48ead4180515"];

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn what_a_statement_refers_to_is_stored_with_it_from_an_entry_of_its_own()
-> Result<(), Box<dyn Error>> {
    const REFERRED: &str = "urn:uuid:5d0c0e1c-6f0b-4b53-8f0e-0d5b3f1a3561";
    assert!(
        VERSION_ONE.starts_with(COMMITTED[0]),
        "the suite's container"
    );
    for (group, element, term, (unkept, value)) in [
        (
            group_device_use(),
            "device",
            "14106009",
            ("manufacturer", json!("Invented Works")),
        ),
        (
            group_medication_use(),
            "medicationReference",
            "387517004",
            ("batch", json!({ "lotNumber": "SYN-1" })),
        ),
    ] {
        let harness = annex_x().await?;
        mount_ehr(&harness.cdr).await;
        mount_echo(&harness.cdr, COMMITTED, Echo::Sent).await;
        let mut statement = group.resource;
        statement["meta"] = json!({ "profile": [group.profile] });
        statement[element] = json!({ "reference": REFERRED });
        let contained = statement
            .as_object_mut()
            .and_then(|statement| statement.remove("contained"))
            .ok_or("the statement contains it")?;
        let mut referred = contained[0].clone();
        referred.as_object_mut().ok_or("a resource")?.remove("id");
        referred[unkept] = value;
        let kind = referred["resourceType"].clone();
        let bundle = json!({
            "resourceType": "Bundle",
            "type": "transaction",
            "entry": [
                {
                    "fullUrl": "urn:uuid:5d0c0e1c-6f0b-4b53-8f0e-0d5b3f1a3562",
                    "resource": statement,
                    "request": { "method": "POST", "url": group.resource_type }
                },
                {
                    "fullUrl": REFERRED,
                    "resource": referred,
                    "request": { "method": "POST", "url": kind }
                }
            ]
        });
        let (status, body) = post_transaction(&harness, &bundle).await?;
        assert_eq!(StatusCode::OK, status, "{kind}: {body}");
        let answered = body["entry"].as_array().ok_or("the entries")?;
        assert_eq!(2, answered.len(), "one answer for each entry: {body}");
        let told = answered[0]["response"]["outcome"].to_string();
        let left_out = format!("{}.{unkept}", kind.as_str().ok_or("a type")?);
        assert!(told.contains(&left_out), "{left_out} is named: {body}");
        let requests = harness.cdr.received_requests().await.ok_or("recorded")?;
        let path = format!("/ehr/{EHR_ID}/contribution");
        let stored = requests
            .iter()
            .find(|request| request.url.path().ends_with(&path))
            .ok_or("a contribution")?;
        let stored = String::from_utf8_lossy(&stored.body);
        assert!(stored.contains(term), "{kind} is stored: {stored}");
    }
    Ok(())
}
