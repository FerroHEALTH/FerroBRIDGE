// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry about a result that somebody else changed, once the laboratory settles it (#3769).
//!
//! No specification governs the failures queue: our own design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::ehr::Policy;

use super::observers::OBSERVED;
use super::untraced::change;
use super::{Laboratory, Oru, POTASSIUM, SODIUM};

/// What the queue lists a result under that the laboratory repeats after a change.
const STANDS: &str = "changed-result-stands/";

/// A final report of the laboratory with `results`, as the message `control`.
const fn next<'a>(
    (control, minute): (&'a str, u8),
    results: &'a [(&'a str, &'a str, &'a str)],
    status: &'a str,
) -> Oru<'a> {
    Oru {
        control,
        minute,
        status,
        results,
        ..OBSERVED
    }
}

/// Has another application change the potassium, and the sodium too when `both`, has the
/// laboratory repeat the panel, then sends `last`. Returns how many entries about a changed
/// result that stands were open before `last`, and how many are after it.
async fn open_around(both: bool, last: Oru<'_>) -> Result<Option<(usize, usize)>, Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(None);
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let policy = Policy::CreateOnFirstWrite;
    let opened = Laboratory::open_listing(policy, Some(Arc::clone(&queue))).await?;
    let Some(laboratory) = opened else {
        return Ok(None);
    };
    let listed = async || -> Result<usize, Box<dyn Error>> {
        let open = super::disputed::open(&queue).await?;
        Ok((open.iter()).filter(|key| key.contains(STANDS)).count())
    };
    laboratory.accepted(OBSERVED).await?;
    laboratory
        .stored_as(|report| {
            change(&mut report["content"]);
            if both {
                let changed = report["content"].to_string();
                let changed = changed.replace("\"magnitude\":140", "\"magnitude\":141");
                report["content"] = serde_json::from_str(&changed)?;
            }
            Ok::<_, serde_json::Error>(())
        })
        .await??;
    let again = next(("ORU-2", 20), OBSERVED.results, "F");
    laboratory.accepted(again).await?;
    let before = listed().await?;
    laboratory.accepted(last).await?;
    Ok(Some((before, listed().await?)))
}

#[tokio::test]
async fn a_correction_closes_the_entry_of_the_result_it_corrects() -> Result<(), Box<dyn Error>> {
    let last = next(("ORU-3", 30), &[(POTASSIUM, "5.4", "C")], "C");
    let Some(open) = Box::pin(open_around(false, last)).await? else {
        return Ok(());
    };
    assert_eq!((1, 0), open);
    Ok(())
}

#[tokio::test]
async fn a_confirmation_closes_the_entry_of_the_result_it_confirms() -> Result<(), Box<dyn Error>> {
    let last = next(("ORU-3", 30), &[(POTASSIUM, "4.5", "F")], "F");
    let Some(open) = Box::pin(open_around(false, last)).await? else {
        return Ok(());
    };
    assert_eq!((1, 0), open);
    Ok(())
}

#[tokio::test]
async fn an_entry_about_another_result_of_the_report_stays_open() -> Result<(), Box<dyn Error>> {
    let last = next(("ORU-3", 30), &[(SODIUM, "140", "C")], "C");
    let Some(open) = Box::pin(open_around(true, last)).await? else {
        return Ok(());
    };
    assert_eq!((2, 1), open, "the potassium still has to be looked at");
    Ok(())
}

/// The correction was stored, somebody changed the result once more, and then the same message
/// comes again: it replaces nothing now.
#[tokio::test]
async fn a_stored_correction_that_is_delivered_again_settles_nothing() -> Result<(), Box<dyn Error>>
{
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let policy = Policy::CreateOnFirstWrite;
    let opened = Laboratory::open_listing(policy, Some(Arc::clone(&queue))).await?;
    let Some(laboratory) = opened else {
        return Ok(());
    };
    let changed = async || {
        laboratory
            .stored_as(|report| change(&mut report["content"]))
            .await
    };
    let correction = next(("ORU-2", 20), &[(POTASSIUM, "5.4", "C")], "C");
    laboratory.accepted(OBSERVED).await?;
    changed().await?;
    laboratory.accepted(correction).await?;
    changed().await?;
    laboratory
        .accepted(next(("ORU-3", 30), &[(POTASSIUM, "5.4", "F")], "F"))
        .await?;
    let before = super::disputed::open(&queue).await?;
    assert!(
        before.iter().any(|key| key.contains(STANDS)),
        "the change stands: {before:?}"
    );

    let (code, ack) = laboratory.send(correction).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(
        !ack.contains("takes the place"),
        "it replaces nothing: {ack}"
    );
    assert_eq!(before, super::disputed::open(&queue).await?, "{ack}");
    let (_, results) = laboratory.report().await?;
    assert!(
        (results.iter()).any(|(code, value, _)| code == POTASSIUM && (value - 4.5).abs() < 0.01),
        "the change stands: {results:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_result_that_only_comes_again_leaves_its_entry_open() -> Result<(), Box<dyn Error>> {
    let last = next(("ORU-3", 30), &[(POTASSIUM, "5.4", "F")], "F");
    let Some(open) = Box::pin(open_around(false, last)).await? else {
        return Ok(());
    };
    assert_eq!((1, 1), open);
    Ok(())
}
