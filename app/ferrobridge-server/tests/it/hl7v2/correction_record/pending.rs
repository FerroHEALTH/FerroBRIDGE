// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the failures queue lists of a text beside a pending result (#3434), and what
//! a result that comes in parts takes in.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::ehr::Policy;

use super::{CHLORIDE, Laboratory, Oru, PANEL, POTASSIUM, SODIUM};

/// Returns the message, the state and the reason of each entry of `queue` about a
/// pending text, in the order of the messages.
async fn listed(queue: &Queue) -> Result<Vec<(String, State, String)>, Box<dyn Error>> {
    let filter = Filter {
        reason_code: Some(String::from("pending-text-not-stored")),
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
