// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the laboratory sends after somebody marked its report as no longer valid for use (#3867,
//! #3905).
//!
//! openEHR RM development Common, 6.3.1.2: an inactive item can be reactivated to `complete`, and
//! it "may be deleted at any time, if it is determined to be of no potential future use". The cases
//! run only when `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;

use axum::body::Body;
use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::{Filter, Queue};
use http::{Request, StatusCode};
use serde_json::{Value, json};

use super::observers::OBSERVED;
use super::overruled_beside::annotate;
use super::withdrawn::{TAKEN, WHOLE};
use super::withdrawn_beside::listing;
use super::{CORRECTED, Laboratory, Oru, PANEL};
use crate::support::{SOURCE_DOMAIN, pseudonym_of};

/// What a refused change is told.
const INACTIVE: &str = "marked as no longer valid for use";

/// The correction of [`PANEL`] after another message of a case.
const LATER: Oru<'static> = Oru {
    control: "ORU-4",
    ..CORRECTED
};

/// Returns the reason code and the state of each message `queue` holds.
async fn kept(queue: &Queue) -> Result<Vec<(String, State)>, Box<dyn Error>> {
    let listed = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let codes = (listed.failures.iter()).map(|one| (one.reason_code.clone(), one.state));
    Ok(codes.collect())
}

/// The laboratory's message is no decision that the report holds again.
#[tokio::test]
async fn a_report_marked_inactive_is_not_made_current_by_the_laboratory()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, laboratory, queue)) = listing().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.written_by_hand("800").await?;
    let before = laboratory.as_stored().await?;
    for message in [LATER, TAKEN] {
        laboratory.refused(message, INACTIVE).await?;
        assert_eq!(before, laboratory.as_stored().await?, "nothing is changed");
    }
    let refused = (String::from("marked-inactive"), State::NeedsDecision);
    let kept = kept(&queue).await?;
    assert!(
        !kept.is_empty() && kept.iter().all(|one| *one == refused),
        "{kept:?}"
    );

    laboratory.written_by_hand("532").await?;
    laboratory.accepted(LATER).await
}

/// Its deletion makes nothing current, and the value cannot go out again when somebody makes the
/// report complete.
#[tokio::test]
async fn a_whole_withdrawal_deletes_a_report_marked_inactive() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, laboratory, queue)) = listing().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.written_by_hand("800").await?;
    laboratory.taken_back(WHOLE).await?;
    let standing = "SELECT c FROM EHR e CONTAINS COMPOSITION c";
    assert_eq!(Vec::<Value>::new(), laboratory.rows(standing).await?);
    let refused = kept(&queue).await?;
    assert!(
        refused.iter().all(|(code, _)| code != "marked-inactive"),
        "{refused:?}"
    );
    laboratory.taken_back(WHOLE).await?;
    assert_eq!(Vec::<Value>::new(), laboratory.rows(standing).await?);
    Ok(())
}

/// What a client wrote beside a result would go with the report, and a version that keeps it would
/// be current again, so a person decides.
#[tokio::test]
async fn a_whole_withdrawal_leaves_what_somebody_else_wrote_in_a_report_marked_inactive()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    laboratory.written_by_hand("800").await?;
    let before = laboratory.as_stored().await?;
    laboratory.refused(WHOLE, INACTIVE).await?;
    assert_eq!(before, laboratory.as_stored().await?, "nothing is changed");
    Ok(())
}

/// Only the version right before the mark is asked, so a version somebody else stored in between
/// leaves it to a person, also when it changed no value.
#[tokio::test]
async fn a_whole_withdrawal_leaves_a_report_somebody_else_stored_before_it_was_marked()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.written_by_hand("532").await?;
    laboratory.written_by_hand("800").await?;
    let before = laboratory.as_stored().await?;
    laboratory.refused(WHOLE, INACTIVE).await?;
    assert_eq!(before, laboratory.as_stored().await?, "nothing is changed");
    Ok(())
}

#[tokio::test]
async fn a_report_marked_inactive_goes_out_as_no_report_and_as_no_result()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let person = pseudonym_of(SOURCE_DOMAIN, PANEL.patient);
    let got = async |path: String| {
        let request = Request::get(format!("/fhir/{path}")).body(Body::empty())?;
        let app = crate::facade_e2e::app(&laboratory.facade);
        crate::facade_e2e::call(app, request).await
    };
    let search = |kind: &str| format!("{kind}?patient=Patient/{person}");
    let (_, body) = got(search("DiagnosticReport")).await?;
    let report = &body["entry"][0]["resource"];
    let id = report["id"]
        .as_str()
        .ok_or("the report goes out")?
        .to_owned();

    laboratory.written_by_hand("800").await?;
    let (status, body) = got(format!("DiagnosticReport/{id}")).await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    assert!(body.to_string().contains(INACTIVE), "{body}");
    for kind in ["DiagnosticReport", "Observation"] {
        let (status, body) = got(search(kind)).await?;
        assert_eq!(StatusCode::OK, status, "{kind}: {body}");
        let entries = body["entry"].as_array().ok_or("the outcome is an entry")?;
        let given = (entries.iter()).filter(|entry| entry["resource"]["resourceType"] == kind);
        assert_eq!(0, given.count(), "{kind}: {body}");
        assert!(
            body.to_string()
                .contains("1 compositions this search reads are marked as no longer valid for use"),
            "{kind}: {body}"
        );
    }

    laboratory.written_by_hand("532").await?;
    let (status, body) = got(format!("DiagnosticReport/{id}")).await?;
    assert_eq!(StatusCode::OK, status, "it goes out again: {body}");
    Ok(())
}

/// The queries of the upgrade page count and list the compositions that are marked, and one that is
/// stored as complete and then as inactive again is listed with its new version, which is what has
/// the outgoing feed act.
#[tokio::test]
async fn the_queries_of_the_upgrade_page_find_a_report_marked_inactive()
-> Result<(), Box<dyn Error>> {
    let page = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../website/book/src/operate/upgrades.md"
    ));
    let (_, notes) = page
        .split_once("### Documents marked inactive")
        .ok_or("the notes")?;
    let (notes, _) = notes.split_once("\n### ").ok_or("the next notes")?;
    let queries: Vec<&str> = notes
        .split("```")
        .filter_map(|block| block.strip_prefix("sql\n"))
        .filter(|query| query.contains("FROM EHR e"))
        .collect();
    let [count, list] = queries.as_slice() else {
        return Err(format!("two queries: {queries:?}").into());
    };
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    assert_eq!(vec![json!([0])], laboratory.rows(count).await?);
    assert_eq!(Vec::<Value>::new(), laboratory.rows(list).await?);
    for version in ["::2", "::4"] {
        laboratory.written_by_hand("800").await?;
        assert_eq!(vec![json!([1])], laboratory.rows(count).await?);
        let listed = laboratory.rows(list).await?;
        let [row] = listed.as_slice() else {
            return Err(format!("one row: {listed:?}").into());
        };
        let uid = row[1].as_str().ok_or("a version")?;
        assert!(uid.ends_with(version), "{uid}");
        laboratory.written_by_hand("532").await?;
        assert_eq!(vec![json!([0])], laboratory.rows(count).await?);
    }
    Ok(())
}
