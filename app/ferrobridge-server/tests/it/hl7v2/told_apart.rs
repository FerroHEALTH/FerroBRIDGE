// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Results under a number while it is asked whose it is, and after an operator dismissed that
//! question: what does not state the same first given name can be of the other person, and is held
//! until an operator says that the number has one patient. No specification governs this: our own
//! design. Every person and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::{EntryKind, Failure};
use ferrobridge_server::failures::queue::Queue;
use http::StatusCode;
use serde_json::json;

use super::another_person::code;
use super::cleared::runs_out;
use super::correction_record::disputed;
use super::passing::{Asks, Ward, adt};

/// When both children were born, and their sex.
const DAY: &str = "19920304|F";

/// The first child, who has the number.
const FIRST: (&str, &str) = ("Anna Maria", DAY);

/// The second child, who is registered under the number of the first.
const SECOND: (&str, &str) = ("Bo", DAY);

/// The given names of results that can be of either child: none, a later one of the first child, and
/// an initial.
const TOO_LITTLE: [&str; 3] = ["", "Maria", "A."];

/// Sends the result `count` of each of `given`, and checks that it `is_stored` or held.
async fn each(
    ward: &Ward,
    (first, given): (u8, &[&str]),
    is_stored: bool,
    of: &str,
) -> Result<(), Box<dyn Error>> {
    for (count, given) in (first..).zip(given) {
        let before = ward.desk.running.contributions().await;
        let ack = ward.result(count, given).await?;
        let expected = if is_stored { "AA" } else { "AE" };
        assert_eq!(Some(expected), code(&ack), "{of}: {given:?}: {ack}");
        let stored = ward.desk.running.contributions().await - before;
        assert_eq!(usize::from(is_stored), stored, "{of}: {given:?}");
    }
    Ok(())
}

/// The one entry of the intake, whole.
async fn entry(ward: &Ward, queue: &Queue) -> Result<Failure, Box<dyn Error>> {
    let id: i64 = sqlx::query_scalar("SELECT id FROM failure WHERE lane = 'inbound'")
        .fetch_one(ward.desk.inbox.pool())
        .await?;
    Ok(queue.one(id.cast_unsigned()).await?.ok_or("the entry")?)
}

/// A result of a device that sends no name, of somebody with a later name of the first child, or with
/// their initial, is stored before anybody asks, and held once the second child is refused.
#[tokio::test]
async fn while_a_question_is_open_a_result_states_the_first_given_name()
-> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open(Asks::AtOne, FIRST).await? else {
        return Ok(());
    };
    each(&ward, (1, &TOO_LITTLE), true, "nothing is asked").await?;
    ward.takes("A31", 10, SECOND, "").await?;
    assert_eq!(vec!["waits-for-the-patient-index"], ward.parked().await?);
    each(&ward, (11, &TOO_LITTLE), false, "it is asked").await?;
    each(&ward, (21, &["Bo"]), false, "the second child").await?;
    each(
        &ward,
        (31, &["Anna Maria", "Anna"]),
        true,
        "the first child",
    )
    .await?;
    ward.desk.running.stop().await
}

/// An operator dismisses the question, also once its message is cleared. Results that can be of the
/// second child are held all the same, also after the next update of the first child, until an
/// operator says why the number has one patient.
#[tokio::test]
async fn a_dismissed_question_holds_results_until_the_number_has_one_patient()
-> Result<(), Box<dyn Error>> {
    for (because, is_cleared, words) in [
        ("other-has-own-number", false, "has a number of their own"),
        ("was-one-patient", true, "are one patient"),
    ] {
        let Some(ward) = Ward::open(Asks::AtOne, FIRST).await? else {
            return Ok(());
        };
        ward.takes("A31", 10, SECOND, "").await?;
        if is_cleared {
            assert_eq!(1, runs_out(&ward).await?, "{because}: the record goes");
        }
        let queue = Arc::new(Queue::new(ward.desk.inbox.pool().clone()));
        let asked = entry(&ward, &queue).await?;
        assert!(!asked.holds_results, "{because}: it is open");
        let desk = disputed::Desk::open(&queue).await;
        let path = "/operator/failures/one-patient-now";
        let id = asked.summary.id;
        let said = json!({"ids": [id], "because": because, "reason": "synthetic"});
        let facade = &ward.desk.running.facade;
        let (status, answer) = desk.post(facade, path, &said).await?;
        assert_eq!(StatusCode::OK, status, "{answer}");
        let open = json!([{"id": id, "outcome": "needs-decision"}]);
        assert_eq!(open, answer["outcomes"], "{because}: dismiss it first");

        ward.dismiss().await?;
        assert!(entry(&ward, &queue).await?.holds_results, "{because}");
        each(&ward, (11, &TOO_LITTLE), false, because).await?;
        each(&ward, (21, &["Bo"]), false, because).await?;
        each(&ward, (31, &["Anna"]), true, because).await?;
        ward.takes("A31", 20, FIRST, "").await?;
        assert_eq!(Vec::<String>::new(), ward.parked().await?, "{because}");
        each(&ward, (41, &TOO_LITTLE), false, "the first is updated").await?;

        for outcome in ["done", "closed"] {
            let (status, answer) = desk.post(facade, path, &said).await?;
            assert_eq!(StatusCode::OK, status, "{answer}");
            let expected = json!([{"id": id, "outcome": outcome}]);
            assert_eq!(expected, answer["outcomes"], "{because}");
        }
        let told = entry(&ward, &queue).await?;
        assert!(!told.holds_results, "{because}");
        let last = told.history.last().ok_or("a history")?;
        assert_eq!(EntryKind::HasOnePatient, last.kind, "{because}");
        let detail = last.detail.as_deref().unwrap_or_default();
        assert!(detail.contains(words), "{because}: {detail}");
        each(&ward, (51, &TOO_LITTLE), true, "as before").await?;
        ward.desk.running.stop().await?;
    }
    Ok(())
}

/// Sends an update of the second child that says `died`, and works. The intake keeps it, whatever the
/// sender reads: a death of somebody else is answered with a refusal.
async fn is_sent(ward: &Ward, minute: u8, died: &'static str) -> Result<(), Box<dyn Error>> {
    let update = adt("A31", minute, SECOND, died);
    let ack = ward.desk.running.send(update.as_bytes()).await?;
    assert!(ack.contains("MSA|A"), "{ack}");
    ward.work().await?;
    assert_eq!(1, ward.parked().await?.len(), "it is asked about");
    Ok(())
}

/// Dismissing a question drops the message that asked it. When that says that the patient died, the
/// history says that the death went, and it says nothing of a death when there was none.
#[tokio::test]
async fn a_dismissal_names_the_death_it_drops() -> Result<(), Box<dyn Error>> {
    for (died, is_cleared) in [("", false), ("|Y", false), ("|Y", true)] {
        let Some(ward) = Ward::open(Asks::AtOne, FIRST).await? else {
            return Ok(());
        };
        let asks = if is_cleared { "" } else { died };
        is_sent(&ward, 10, asks).await?;
        if is_cleared {
            assert_eq!(1, runs_out(&ward).await?, "the record goes");
            is_sent(&ward, 20, died).await?;
            assert_eq!(1, ward.kept().await?, "the death waits");
        }
        ward.dismiss().await?;
        let queue = Queue::new(ward.desk.inbox.pool().clone());
        let history = entry(&ward, &queue).await?.history;
        let told = history.iter().filter_map(|step| step.detail.as_deref());
        let told = told.filter(|text| text.contains("That death is in no record"));
        let of = format!("{died:?}, cleared: {is_cleared}");
        assert_eq!(usize::from(!died.is_empty()), told.count(), "{of}");
        ward.desk.running.stop().await?;
    }
    Ok(())
}
