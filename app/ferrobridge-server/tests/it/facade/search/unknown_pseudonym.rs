// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A search by a pseudonym the patient index knows nobody by (`PIXm` 3.1.0
//! §2:3.83.4.2.2.2, §2:3.83.4.2.2.5): the record that is in the CDR is
//! searched, and the answer says that another cannot be ruled out. Every
//! pseudonym is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use wiremock::{Mock, ResponseTemplate, matchers};

use super::super::VERSION_ONE;
use super::entries::two_diagnoses;
use super::{PSEUDONYM, get, matches, mount_rows, row, searching};
use crate::support::PIX_PATH;

/// The answers that say that nobody has the pseudonym.
fn nobody() -> [ResponseTemplate; 2] {
    [
        ResponseTemplate::new(404).set_body_raw(
            r#"{"resourceType":"OperationOutcome","issue":[{"severity":"error","code":"not-found"}]}"#,
            "application/fhir+json",
        ),
        ResponseTemplate::new(200).set_body_raw(
            r#"{"resourceType":"Bundle","type":"searchset"}"#,
            "application/fhir+json",
        ),
    ]
}

/// The issues of the entry of `body` whose `search.mode` is `outcome`.
fn told(body: &serde_json::Value) -> Vec<&serde_json::Value> {
    body["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["search"]["mode"] == "outcome")
        .filter_map(|entry| entry["resource"]["issue"].as_array())
        .flatten()
        .collect()
}

#[tokio::test]
async fn the_record_is_searched_and_the_answer_says_what_it_cannot_rule_out()
-> Result<(), Box<dyn Error>> {
    for answer in nobody() {
        let harness = searching().await;
        Mock::given(matchers::method("POST"))
            .and(matchers::path(PIX_PATH))
            .respond_with(answer)
            .with_priority(1)
            .mount(&harness.cdr)
            .await;
        let (composition, _, _) = two_diagnoses(&harness);
        mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
        let (status, body) = get(&harness, "Condition?patient=p-1").await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        assert_eq!(2, matches(&body).len(), "{body}");
        let told = told(&body);
        let [issue] = told.as_slice() else {
            return Err(format!("one warning: {body}").into());
        };
        assert_eq!("warning", issue["severity"], "{issue}");
        assert_eq!("incomplete", issue["code"], "{issue}");
        assert!(!issue.to_string().contains(PSEUDONYM), "{issue}");
    }
    Ok(())
}

#[tokio::test]
async fn a_person_of_whom_no_merge_is_known_gets_no_warning() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let (composition, _, _) = two_diagnoses(&harness);
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(&harness, "Condition?patient=p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(2, matches(&body).len(), "{body}");
    assert!(told(&body).is_empty(), "{body}");
    Ok(())
}
