// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result that its laboratory takes back in a report that somebody else changed (#3770).
//!
//! openEHR `CLUSTER.laboratory_test_analyte.v1`, at0022 "Entered in error": "The Test Result has been
//! withdrawn following previous Final release". The cases run only when `FERROBRIDGE_E2E=1`
//! admits the harness.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::ehr::Policy;
use serde_json::{Value, json};

use super::observers::OBSERVED;
use super::overruled_beside::{ALONE, NOTE, annotate};
use super::withdrawn::{TAKEN, WHOLE};
use super::{Laboratory, Oru, PANEL, POTASSIUM, SODIUM};

/// What the sender is told of a withdrawn result that somebody else wrote of.
const MARKED: &str = "it stands there as entered in error";

/// The status of a result that does not hold, as the composition has it.
const IN_ERROR: &str = "\"code_string\":\"at0022\"";

/// Makes the potassium another one and writes a note beside it, as a client does.
fn rewrite(result: &mut Value) {
    result["valueQuantity"]["value"] = json!(4.5);
    annotate(result);
}

#[tokio::test]
async fn a_result_nobody_changed_is_taken_back_beside_a_changed_one() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    let sodium = Oru {
        results: &[(SODIUM, "140", "W")],
        ..TAKEN
    };
    laboratory.taken_back(sodium).await?;
    let stands = laboratory.as_stored().await?;
    assert!(!stands.contains("\"magnitude\":140"), "{stands}");
    assert!(
        stands.contains(NOTE) && stands.contains("\"magnitude\":5.4"),
        "{stands}"
    );
    assert!(!stands.contains(IN_ERROR), "{stands}");
    Ok(())
}

/// The version before still has the value, the words of the client stay, and nobody reads the
/// result as one that holds.
#[tokio::test]
async fn a_changed_result_that_is_taken_back_stands_as_entered_in_error()
-> Result<(), Box<dyn Error>> {
    let edits: [fn(&mut Value); 2] = [annotate, rewrite];
    for (first, others) in [(OBSERVED, true), (ALONE, false)] {
        for edit in edits {
            let Some(laboratory) = Laboratory::open_edited(first, edit).await? else {
                return Ok(());
            };
            let (code, ack) = laboratory.send(TAKEN).await?;
            assert_eq!("AA", code, "{ack}");
            assert!(ack.contains(MARKED), "the sender is told: {ack}");
            let stands = laboratory.as_stored().await?;
            assert!(
                stands.contains(IN_ERROR) && stands.contains(NOTE),
                "{stands}"
            );
            for value in ["\"magnitude\":5.4", "\"magnitude\":4.5"] {
                assert!(!stands.contains(value), "{value}: {stands}");
            }
            assert_eq!(others, stands.contains("\"magnitude\":140"), "{stands}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_report_somebody_wrote_again_is_never_deleted() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.written_by_hand("532").await?;
    let (code, ack) = laboratory.send(WHOLE).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains(MARKED), "the sender is told: {ack}");
    let stands = laboratory.as_stored().await?;
    assert_eq!(2, stands.matches(IN_ERROR).count(), "{stands}");
    assert!(!stands.contains("\"magnitude\""), "{stands}");
    Ok(())
}

/// Nobody can tell who wrote what stands, so the result stays as it is, though it does not hold.
/// A person sees that before whatever else is open.
#[tokio::test]
async fn a_withdrawn_result_that_still_stands_comes_first_in_the_queue()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let listing = Some(Arc::clone(&queue));
    let opened = Laboratory::open_listing(Policy::CreateOnFirstWrite, listing).await?;
    let Some(laboratory) = opened else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let (_, mut row) = laboratory.row().await?;
    for report in &mut row.record.reports {
        report.version = None;
        for stored in &mut report.results {
            stored.set_in = None;
        }
    }
    laboratory.put_row(&row.record).await?;
    laboratory.written_by_hand("532").await?;
    let before = laboratory.as_stored().await?;
    laboratory.refused(TAKEN, "still stands").await?;
    assert_eq!(before, laboratory.as_stored().await?, "nothing is changed");

    let unnumbered = Oru {
        control: "ORU-9",
        minute: 30,
        filler: "",
        results: &[(POTASSIUM, "4.9", "C")],
        ..TAKEN
    };
    let (code, ack) = laboratory.send(unnumbered).await?;
    assert_eq!("AE", code, "{ack}");
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let listed = queue.page(&filter).await?.failures;
    let [first, later] = listed.as_slice() else {
        return Err(format!("two entries: {listed:?}").into());
    };
    assert_eq!("withdrawal-changed-since", first.reason_code);
    assert_eq!(State::NeedsDecision, first.state);
    assert!(first.last_seen < later.last_seen, "{listed:?}");
    Ok(())
}
