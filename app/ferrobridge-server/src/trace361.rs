//! Measurement only: where the time of one create goes. Never merged.
use std::cell::RefCell;
use std::fmt::Write as _;
use std::time::Instant;

tokio::task_local! {
    pub(crate) static TRACE: (Instant, RefCell<String>);
}

/// Notes the time since the start under `name`.
pub(crate) fn mark(name: &str) {
    let _ignored = TRACE.try_with(|(start, marks)| {
        let _ignored = write!(marks.borrow_mut(), "{name}={};", start.elapsed().as_micros());
    });
}

/// Runs `work` and writes its marks in one line.
pub(crate) async fn traced<T>(work: impl Future<Output = T>) -> T {
    TRACE
        .scope((Instant::now(), RefCell::default()), async {
            let done = work.await;
            mark("end");
            TRACE.with(|(_, marks)| tracing::info!(marks = %marks.borrow(), "trace361"));
            done
        })
        .await
}
