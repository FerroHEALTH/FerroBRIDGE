// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An ITI-83 answer that holds more than one pseudonym of a person: after a
//! merge an identity source states those of the merged persons too, with
//! `Identifier.use` `old` (`PIXm` 3.1.0 §2:3.83.4.2.2.1 asks "for each business
//! identifier"; how the current one is told is our own design). Every
//! pseudonym is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::identity_source::PseudonymError;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::error::Undecided;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use crate::support::{PIX_PATH, PSEUDONYM_DOMAIN, SOURCE_DOMAIN, subject_link_at};

/// Returns the pseudonyms the bridge takes from an answer that holds
/// `pseudonyms`, each with its `use`, the current one first.
async fn taken(
    pseudonyms: &[(&str, Option<&str>)],
) -> Result<Result<Vec<String>, PseudonymError>, Box<dyn Error>> {
    let source = MockServer::start().await;
    let held: Vec<Value> = pseudonyms
        .iter()
        .map(|(value, stated)| {
            let mut identifier = json!({"system": PSEUDONYM_DOMAIN, "value": value});
            if let Some(stated) = stated {
                identifier["use"] = json!(stated);
            }
            json!({"name": "targetIdentifier", "valueIdentifier": identifier})
        })
        .collect();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            json!({"resourceType": "Parameters", "parameter": held}).to_string(),
            "application/fhir+json",
        ))
        .mount(&source)
        .await;
    let link = subject_link_at(&format!("{}/pix", source.uri()), PSEUDONYM_DOMAIN);
    let identity = link.identity();
    let number = identity
        .source_domains()
        .source(Some(SOURCE_DOMAIN), "synthetic-number")?;
    let recorded = identity.recorded(&number, &OnBehalfOf::System).await;
    let written = identity.pseudonym(&number, &OnBehalfOf::System).await;
    assert_eq!(
        recorded.is_ok(),
        written.is_ok(),
        "a lookup and a write read one answer alike"
    );
    Ok(written.map(|person| {
        person
            .pseudonyms()
            .map(|pseudonym| pseudonym.id().to_owned())
            .collect()
    }))
}

#[tokio::test]
async fn the_pseudonyms_of_merged_persons_do_not_hide_the_current_one() -> Result<(), Box<dyn Error>>
{
    for answer in [
        [("current", None), ("merged", Some("old"))],
        [("merged", Some("old")), ("current", Some("official"))],
    ] {
        assert_eq!(vec!["current", "merged"], taken(&answer).await??);
    }
    Ok(())
}

#[tokio::test]
async fn nobody_picks_one_of_two_current_pseudonyms() -> Result<(), Box<dyn Error>> {
    let answered = taken(&[("one", None), ("other", None)]).await?;
    assert!(
        matches!(
            answered,
            Err(PseudonymError::Undecided {
                source: Undecided::Several { current: 2 },
                ..
            })
        ),
        "{answered:?}"
    );
    Ok(())
}

#[tokio::test]
async fn an_older_pseudonym_alone_is_never_taken_for_the_current_one() -> Result<(), Box<dyn Error>>
{
    let answered = taken(&[("merged", Some("old"))]).await?;
    assert!(
        matches!(
            answered,
            Err(PseudonymError::Undecided {
                source: Undecided::OnlyOld { old: 1 },
                ..
            })
        ),
        "{answered:?}"
    );
    Ok(())
}
