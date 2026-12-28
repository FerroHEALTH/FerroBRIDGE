// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Work that runs to its end when the request it serves is dropped.
//!
//! A server drops the handler of a client that hung up, and a write that stops between
//! two of its steps leaves the second one undone. No specification governs this: our own
//! design.

use tokio::task::JoinError;
use tracing::Instrument as _;

use crate::cdr::reach::Reach;
use crate::connections::calls::LANE;

/// Runs `work` as a task of its own and returns what it answers.
///
/// It keeps the span, the lane and the reach of the request, so its calls are counted
/// and recorded as those of the request are.
///
/// # Errors
///
/// Returns [`JoinError`] when `work` panics or the server stops first.
pub(crate) async fn finished<F>(work: F) -> Result<F::Output, JoinError>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    // NOTE: no specification governs this: our own design; a request outside a lane, or
    // without an access record, has none, which is the answer and no failure.
    let lane = LANE.try_with(|lane| *lane).ok();
    let reach = Reach::current();
    let reached = async move {
        match reach {
            Some(reach) => reach.around(work).await,
            None => work.await,
        }
    };
    let counted = async move {
        match lane {
            Some(lane) => LANE.scope(lane, reached).await,
            None => reached.await,
        }
    };
    tokio::spawn(counted.in_current_span()).await
}

#[cfg(test)]
mod tests {
    use super::finished;
    use crate::connections::calls::LANE;

    #[tokio::test]
    async fn work_goes_on_when_nobody_waits_for_it() {
        let (go, wait) = tokio::sync::oneshot::channel::<()>();
        let (done, seen) = tokio::sync::oneshot::channel();
        let mut work = Box::pin(LANE.scope(
            "facade",
            finished(async move {
                wait.await.expect("the test lets it go on");
                done.send(LANE.try_with(|lane| *lane).ok())
                    .expect("the test looks");
            }),
        ));
        tokio::select! {
            biased;
            _ = &mut work => panic!("it waits"),
            () = tokio::task::yield_now() => {}
        }
        drop(work);
        go.send(()).expect("it runs still");
        assert_eq!(Some("facade"), seen.await.expect("it ends"));
    }
}
