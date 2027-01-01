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
use ferrobridge_testkit::containers::Postgres;
use serde_json::{Value, json};

use super::observers::OBSERVED;
use super::overruled_beside::{ALONE, NOTE, annotate};
use super::withdrawn::{TAKEN, WHOLE};
use super::{CHLORIDE, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM};
use crate::support::{SOURCE_DOMAIN, pseudonym_of};

/// What the sender is told of a withdrawn result that somebody else wrote of.
const MARKED: &str = "it stands there as entered in error";

/// The status of a result that does not hold, as the composition has it.
const IN_ERROR: &str = "\"code_string\":\"at0022\"";

/// What the laboratory sends after it took the potassium back, with the values the record has
/// then: a correction of the other result, a cumulative report, and the same test as a final
/// result, alone and with the others.
const NEXT: [(&str, Results, &[&str]); 4] = [
    ("C", &[(SODIUM, "141", "C")], &["141"]),
    (
        "F",
        &[(SODIUM, "140", "F"), (CHLORIDE, "101", "F")],
        &["140", "101"],
    ),
    ("F", &[(POTASSIUM, "5.6", "F")], &["140", "5.6"]),
    (
        "F",
        &[(POTASSIUM, "5.6", "F"), (SODIUM, "140", "F")],
        &["5.6", "140"],
    ),
];

/// The test, the value and the OBX-11 of each result of a message.
type Results = &'static [(&'static str, &'static str, &'static str)];

/// The message `control` of the minute `minute`, with `results` under the OBR-25 `status`.
const fn later(
    control: &'static str,
    minute: u8,
    status: &'static str,
    results: Results,
) -> Oru<'static> {
    Oru {
        control,
        minute,
        status,
        results,
        ..OBSERVED
    }
}

/// Opens a laboratory whose refused messages are listed in the queue it returns.
async fn listing() -> Result<Option<(Postgres, Laboratory, Arc<Queue>)>, Box<dyn Error>> {
    let Some((postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(None);
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let listing = Some(Arc::clone(&queue));
    let opened = Laboratory::open_listing(Policy::CreateOnFirstWrite, listing).await?;
    Ok(opened.map(|laboratory| (postgres, laboratory, queue)))
}

/// Has `laboratory` send a message that is refused after the one that `queue` holds, and asserts
/// that the first stays first, as `code`, and waits for a decision.
async fn assert_first(
    laboratory: &Laboratory,
    queue: &Queue,
    code: &str,
) -> Result<(), Box<dyn Error>> {
    let unnumbered = Oru {
        control: "ORU-9",
        minute: 30,
        filler: "",
        results: &[(POTASSIUM, "4.9", "C")],
        ..TAKEN
    };
    let (answer, ack) = laboratory.send(unnumbered).await?;
    assert_eq!("AE", answer, "{ack}");
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let listed = queue.page(&filter).await?.failures;
    let [first, later] = listed.as_slice() else {
        return Err(format!("two entries: {listed:?}").into());
    };
    assert_eq!(code, first.reason_code, "{listed:?}");
    assert_eq!(State::NeedsDecision, first.state, "{listed:?}");
    assert!(first.last_seen < later.last_seen, "{listed:?}");
    Ok(())
}

/// Asserts that the potassium of `laboratory` stands once as entered in error, with the words of
/// the client, and that the record has each of `values`.
async fn assert_kept(laboratory: &Laboratory, values: &[&str]) -> Result<(), Box<dyn Error>> {
    let rows = laboratory
        .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    let stands: String = rows.iter().map(|row| row[0].to_string()).collect();
    assert_eq!(1, stands.matches(IN_ERROR).count(), "{values:?}: {stands}");
    assert_eq!(1, stands.matches(NOTE).count(), "{values:?}: {stands}");
    for value in values {
        let value = format!("\"magnitude\":{value}");
        assert!(stands.contains(&value), "{value}: {stands}");
    }
    Ok(())
}

/// Makes the potassium another one and writes a note beside it, as a client does.
fn rewrite(result: &mut Value) {
    result["valueQuantity"]["value"] = json!(4.5);
    annotate(result);
}

/// Takes each result that says it was entered in error out of `report`.
fn take_out(report: &mut Value) {
    let is_in_error = |result: &Value| {
        let mut items = result["items"].as_array().into_iter().flatten();
        items.any(|item| item["value"]["defining_code"]["code_string"] == "at0022")
    };
    match report {
        Value::Array(items) => {
            items.retain(|item| !is_in_error(item));
            items.iter_mut().for_each(take_out);
        }
        Value::Object(members) => members.values_mut().for_each(take_out),
        _ => {}
    }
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
    let Some((_postgres, laboratory, queue)) = listing().await? else {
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
    assert_first(&laboratory, &queue, "withdrawal-changed-since").await
}

#[tokio::test]
async fn a_withdrawal_that_a_draft_keeps_out_comes_first_in_the_queue() -> Result<(), Box<dyn Error>>
{
    let Some((_postgres, laboratory, queue)) = listing().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.written_by_hand("553").await?;
    laboratory
        .refused(TAKEN, "a draft of this composition is open")
        .await?;
    assert_first(&laboratory, &queue, "draft-open").await
}

/// The laboratory's message is no decision that the report holds again (#3905).
#[tokio::test]
async fn a_report_marked_inactive_is_not_made_current_by_the_laboratory()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, laboratory, queue)) = listing().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.written_by_hand("800").await?;
    let before = laboratory.as_stored().await?;
    let corrected = Oru {
        control: "ORU-4",
        ..CORRECTED
    };
    for message in [corrected, TAKEN, WHOLE] {
        laboratory
            .refused(message, "marked as no longer valid for use")
            .await?;
        assert_eq!(before, laboratory.as_stored().await?, "nothing is changed");
    }
    let listed = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let codes: Vec<&str> = (listed.failures.iter())
        .map(|one| one.reason_code.as_str())
        .collect();
    assert!(
        !codes.is_empty() && codes.iter().all(|code| *code == "marked-inactive"),
        "{codes:?}"
    );

    laboratory.written_by_hand("532").await?;
    let (code, ack) = laboratory.send(corrected).await?;
    assert_eq!("AA", code, "{ack}");
    Ok(())
}

/// Asserts that the result in error stays when the message `NEXT[place]` follows its withdrawal. That
/// one names every result that is left, and the one in error is in none.
async fn assert_stays(place: usize) -> Result<(), Box<dyn Error>> {
    let (status, results, values) = NEXT[place];
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory.send(TAKEN).await?;
    assert_eq!("AA", code, "{ack}");
    assert_kept(&laboratory, &["140"]).await?;
    laboratory
        .accepted(later("ORU-3", 30, status, results))
        .await?;
    assert_kept(&laboratory, values).await?;
    // It is one report still.
    laboratory.as_stored().await?;
    Ok(())
}

#[tokio::test]
async fn a_result_in_error_stays_when_the_rest_is_corrected() -> Result<(), Box<dyn Error>> {
    assert_stays(0).await
}

#[tokio::test]
async fn a_result_in_error_stays_in_a_cumulative_report() -> Result<(), Box<dyn Error>> {
    assert_stays(1).await
}

#[tokio::test]
async fn a_result_in_error_stays_when_its_test_comes_again_alone() -> Result<(), Box<dyn Error>> {
    assert_stays(2).await
}

#[tokio::test]
async fn a_result_in_error_stays_when_its_test_comes_again_with_the_rest()
-> Result<(), Box<dyn Error>> {
    assert_stays(3).await
}

/// It is found again in the version each message makes.
#[tokio::test]
async fn a_result_in_error_stays_through_one_message_after_another() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory.send(TAKEN).await?;
    assert_eq!("AA", code, "{ack}");
    let messages: [(&str, u8, &str, Results, &[&str]); 3] = [
        ("ORU-3", 30, "C", NEXT[0].1, NEXT[0].2),
        (
            "ORU-4",
            35,
            "F",
            &[(SODIUM, "141", "F"), (CHLORIDE, "101", "F")],
            &["141", "101"],
        ),
        ("ORU-5", 40, "F", NEXT[2].1, &["141", "101", "5.6"]),
    ];
    for (control, minute, status, results, values) in messages {
        laboratory
            .accepted(later(control, minute, status, results))
            .await?;
        assert_kept(&laboratory, values).await?;
    }
    Ok(())
}

/// The composition then holds nothing but what does not hold, and it is not deleted.
#[tokio::test]
async fn a_result_in_error_stays_when_it_was_the_last_or_the_others_go()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_edited(ALONE, annotate).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory.send(TAKEN).await?;
    assert_eq!("AA", code, "{ack}");
    laboratory
        .accepted(later("ORU-3", 30, "F", NEXT[2].1))
        .await?;
    assert_kept(&laboratory, &["5.6"]).await?;

    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory.send(TAKEN).await?;
    assert_eq!("AA", code, "{ack}");
    let sodium = later("ORU-3", 30, "C", &[(SODIUM, "140", "W")]);
    let (code, ack) = laboratory.send(sodium).await?;
    assert_eq!("AA", code, "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(
        stands.contains(IN_ERROR) && stands.contains(NOTE),
        "{stands}"
    );
    assert!(!stands.contains("\"magnitude\""), "{stands}");
    Ok(())
}

/// FHIR R4 `Observation.status` `entered-in-error`: "The observation has been withdrawn following
/// previous final release". A reader gets that and no value.
#[tokio::test]
async fn a_result_in_error_is_read_without_its_value() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory.send(TAKEN).await?;
    assert_eq!("AA", code, "{ack}");
    let patient = format!(
        "patient=Patient/{}",
        pseudonym_of(SOURCE_DOMAIN, PANEL.patient)
    );
    for search in [
        format!("Observation?{patient}"),
        format!("DiagnosticReport?{patient}&_include=DiagnosticReport:result"),
    ] {
        let found = laboratory.read(&search).await?;
        let entries = found["entry"].as_array().ok_or("entries")?;
        let results: Vec<&Value> = (entries.iter().map(|entry| &entry["resource"]))
            .filter(|one| one["resourceType"] == "Observation")
            .collect();
        let of = |code: &str| {
            let mut results = results.iter();
            let found = results.find(|one| one["code"].to_string().contains(code));
            found.ok_or_else(|| format!("{search}: no {code}: {found:?}"))
        };
        let potassium = of(POTASSIUM)?;
        assert_eq!("entered-in-error", potassium["status"], "{potassium}");
        assert!(potassium.to_string().contains(NOTE), "{potassium}");
        let members = potassium.as_object().ok_or("a resource")?;
        let judged = |name: &&String| name.starts_with("value") || *name == "interpretation";
        assert_eq!(None, members.keys().find(judged), "{potassium}");
        assert_eq!(140.0, of(SODIUM)?["valueQuantity"]["value"], "{search}");
    }
    Ok(())
}

/// The report cannot be replaced as a whole while it keeps the result in error. A person who takes
/// that one out opens the way.
#[tokio::test]
async fn another_collection_time_is_taken_once_the_result_in_error_is_out()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_edited(OBSERVED, annotate).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory.send(TAKEN).await?;
    assert_eq!("AA", code, "{ack}");
    let moved = Oru {
        collected: "11",
        ..later("ORU-3", 30, "C", NEXT[0].1)
    };
    laboratory
        .refused(moved, "take the withdrawn result out of the report by hand")
        .await?;
    assert_kept(&laboratory, &["140"]).await?;

    laboratory.written_as("532", "By hand", take_out).await?;
    let stands = laboratory.as_stored().await?;
    assert!(!stands.contains(IN_ERROR), "it is taken out: {stands}");
    let (code, ack) = laboratory.send(moved).await?;
    assert_eq!("AA", code, "{ack}");
    let stands = laboratory.as_stored().await?;
    assert!(stands.contains("\"magnitude\":141"), "{stands}");
    assert!(!stands.contains(IN_ERROR), "{stands}");
    Ok(())
}
