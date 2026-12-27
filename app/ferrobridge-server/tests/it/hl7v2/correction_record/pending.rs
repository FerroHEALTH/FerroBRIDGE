// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the failures queue lists of a text beside a pending result (#3434), and what
//! a result that comes in parts takes in.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::ehr::Policy;

use super::{CHLORIDE, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, segments};

/// Returns the message, the state and the reason of each entry of `queue` about a
/// pending text, in the order of the messages.
async fn listed(queue: &Queue) -> Result<Vec<(String, State, String)>, Box<dyn Error>> {
    listed_as(queue, "pending-text-not-stored").await
}

/// Returns what [`listed`] returns, of the entries with the reason `code`.
pub(super) async fn listed_as(
    queue: &Queue,
    code: &str,
) -> Result<Vec<(String, State, String)>, Box<dyn Error>> {
    let filter = Filter {
        reason_code: Some(code.to_owned()),
        limit: 50,
        ..Filter::default()
    };
    let page = queue.page(&filter).await?;
    let mut found: Vec<_> = page
        .failures
        .into_iter()
        .map(|one| (one.record, one.state, one.reason))
        .collect();
    found.sort_by(|one, other| (&one.0, &one.2).cmp(&(&other.0, &other.2)));
    Ok(found)
}

#[tokio::test]
async fn a_pending_text_is_listed_until_its_own_result_comes() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let policy = Policy::CreateOnFirstWrite;
    let opened = Laboratory::open_listing(policy, Some(Arc::clone(&queue))).await?;
    let Some(laboratory) = opened else {
        return Ok(());
    };
    let message = Oru {
        results: &[
            (POTASSIUM, "5.4", "F"),
            (CHLORIDE, "pending", "I"),
            (SODIUM, "in work", "I"),
        ],
        ..PANEL
    }
    .message()
    .replace("OBX|2|NM|", "OBX|2|ST|")
    .replace("OBX|3|NM|", "OBX|3|ST|");
    // The laboratory sends the same report under another number too.
    let repeated = message.replace("|ORU-1|", "|ORU-1B|");
    for sent in [&message, &message, &repeated] {
        let ack = laboratory.serving.send(sent.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
    }
    let open = listed(&queue).await?;
    let [chloride, sodium] = open.as_slice() else {
        return Err(format!("one entry for each result: {open:?}").into());
    };
    assert!(chloride.2.starts_with("OBX[2]-5: "), "{chloride:?}");
    assert!(sodium.2.starts_with("OBX[3]-5: "), "{sodium:?}");
    assert_eq!(
        (State::NeedsDecision, State::NeedsDecision),
        (chloride.1, sodium.1)
    );

    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(CHLORIDE, "101", "F")],
            ..PANEL
        })
        .await?;
    let states: Vec<State> = listed(&queue).await?.into_iter().map(|one| one.1).collect();
    assert_eq!(
        vec![State::Resolved, State::NeedsDecision],
        states,
        "the other one is still to come"
    );
    Ok(())
}

#[tokio::test]
async fn a_verified_part_changes_with_a_correction_alone() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let parts = |control, minute, results| Oru {
        control,
        minute,
        results,
        ..PANEL
    };
    let first = [(POTASSIUM, "4.5", "F"), (POTASSIUM, "4.6", "R")];
    laboratory.accepted(parts("ORU-1", 10, &first)).await?;
    let changed = [(POTASSIUM, "5.5", "F"), (POTASSIUM, "4.6", "R")];
    laboratory
        .refused(parts("ORU-2", 20, &changed), "the old value still stands")
        .await?;
    let corrected = [(POTASSIUM, "5.5", "C"), (POTASSIUM, "4.6", "R")];
    laboratory.accepted(parts("ORU-3", 30, &corrected)).await
}

#[tokio::test]
async fn a_final_part_without_a_value_keeps_no_preliminary_value_out() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let empty = [
        (POTASSIUM, "", "F"),
        (POTASSIUM, "", "I"),
        (SODIUM, "140", "F"),
    ];
    laboratory
        .accepted(Oru {
            results: &empty,
            ..PANEL
        })
        .await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(POTASSIUM, "5.4", "P")],
            ..PANEL
        })
        .await?;
    let (_, stands) = laboratory.report().await?;
    let values: Vec<f64> = stands
        .iter()
        .filter(|(code, ..)| code == POTASSIUM)
        .map(|(_, value, _)| *value)
        .collect();
    assert_eq!(vec![5.4], values, "{stands:?}");
    Ok(())
}

/// A laboratory with its failures queue and what holds the store of that.
type Listing = (Laboratory, Arc<Queue>, Box<dyn std::any::Any + Send>);

/// Starts a laboratory with a failures queue of its own, `None` without the harness.
pub(super) async fn listing() -> Result<Option<Listing>, Box<dyn Error>> {
    let Some((postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(None);
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let policy = Policy::CreateOnFirstWrite;
    let opened = Laboratory::open_listing(policy, Some(Arc::clone(&queue))).await?;
    Ok(opened.map(|laboratory| {
        let state: Box<dyn std::any::Any + Send> = Box::new((postgres, store));
        (laboratory, queue, state)
    }))
}

/// Returns the message `control` of `minute` with the chloride alone, a text with
/// OBX-11 `I`.
fn pending(control: &str, minute: u8, text: &str) -> String {
    let message = Oru {
        control,
        minute,
        results: &[(CHLORIDE, text, "I")],
        ..PANEL
    };
    message.message().replace("OBX|1|NM|", "OBX|1|ST|")
}

/// A text such as "positive" can be the result, so it is asked about until a value
/// comes, or an `X` that says that there is none.
#[tokio::test]
async fn a_pending_text_stays_listed_while_no_result_comes() -> Result<(), Box<dyn Error>> {
    for (value, status) in [("101", "F"), ("", "X")] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        let open = |record: &str| (record.to_owned(), State::NeedsDecision);
        // Each message, and what the queue lists after it.
        for (message, listed_after) in [
            (pending("ORU-1", 10, "positive"), vec![open("ORU-1")]),
            (pending("ORU-2", 20, ""), vec![open("ORU-1")]),
            (
                pending("ORU-3", 30, "in work"),
                vec![open("ORU-1"), open("ORU-3")],
            ),
            // The first text again is the first entry, which names the last message.
            (
                pending("ORU-4", 40, "positive"),
                vec![open("ORU-3"), open("ORU-4")],
            ),
        ] {
            let ack = laboratory.serving.send(message.as_bytes()).await?;
            assert!(ack.contains("MSA|AA|"), "{ack}");
            let found = listed(&queue).await?;
            let found: Vec<_> = found.into_iter().map(|one| (one.0, one.1)).collect();
            assert_eq!(listed_after, found, "{message}");
            let (_, lines) = laboratory.lines().await?;
            assert_eq!(
                vec![(CHLORIDE.to_owned(), false, String::from("Registered"))],
                lines
            );
        }
        laboratory
            .accepted(Oru {
                control: "ORU-5",
                minute: 50,
                results: &[(CHLORIDE, value, status)],
                ..PANEL
            })
            .await?;
        let states: Vec<State> = listed(&queue).await?.into_iter().map(|one| one.1).collect();
        assert_eq!(vec![State::Resolved, State::Resolved], states, "{status}");
    }
    Ok(())
}

/// One final value in one part is that of the whole, and it can lose a verified one
/// (HL7 table 0085, `F`).
#[tokio::test]
async fn a_final_value_that_leaves_a_verified_part_out_is_taken_and_told()
-> Result<(), Box<dyn Error>> {
    const REPLACED: &str = "verified-part-replaced";
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let first = [(POTASSIUM, "4.5", "F"), (POTASSIUM, "4.6", "R")];
    laboratory
        .accepted(Oru {
            results: &first,
            ..PANEL
        })
        .await?;
    let whole = Oru {
        control: "ORU-2",
        minute: 20,
        results: &[(POTASSIUM, "4.6", "F")],
        ..PANEL
    };
    let (code, ack) = laboratory.send(whole).await?;
    assert_eq!("AA", code, "{ack}");
    let warned = segments(&ack, "ERR").iter().any(|err| {
        err.contains("OBX^1^5") && err.contains("|W|") && err.contains("a verified part")
    });
    assert!(warned, "{ack}");
    assert_eq!(
        vec![analyte(POTASSIUM, 4.6, "Final")],
        laboratory.report().await?.1
    );
    let listed = listed_as(&queue, REPLACED).await?;
    let [(record, state, reason)] = listed.as_slice() else {
        return Err(format!("one entry: {listed:?}").into());
    };
    assert_eq!(("ORU-2", State::NeedsDecision), (record.as_str(), *state));
    assert!(
        reason.contains("OBX[1]-5 of the message ORU-1"),
        "it names the part that left: {reason}"
    );
    assert!(!reason.contains("4.5"), "and no value: {reason}");
    Ok(())
}

#[tokio::test]
async fn a_final_value_that_is_the_verified_part_is_told_to_nobody() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let first = [(POTASSIUM, "4.5", "F"), (POTASSIUM, "4.6", "R")];
    laboratory
        .accepted(Oru {
            results: &first,
            ..PANEL
        })
        .await?;
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(POTASSIUM, "4.5", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!ack.contains("a verified part"), "{ack}");
    assert_eq!(0, listed_as(&queue, "verified-part-replaced").await?.len());
    // Without a value nothing takes the verified one away.
    laboratory
        .refused(
            Oru {
                control: "ORU-3",
                minute: 30,
                results: &[(POTASSIUM, "", "F")],
                ..PANEL
            },
            "the old value still stands",
        )
        .await
}
