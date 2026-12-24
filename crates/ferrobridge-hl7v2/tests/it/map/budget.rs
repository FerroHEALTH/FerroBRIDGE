// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The allocations of mapping one PID segment, held to a ceiling.
//!
//! The count is of the thread that polls the mapping, with no terminology
//! server, so it holds the crate's own work and no client's. No specification
//! governs the cost of a mapping: our own design.

use ferrobridge_hl7v2::map::single::segment;

use super::single::{PID, feed};
use crate::support;

// NOTE: no specification governs this: our own design (#3033); the CI figure, 5,971, plus 3%.
/// The most allocations one PID may take.
const CEILING: u64 = 6_150;

#[test]
fn a_pid_maps_within_its_allocations() {
    let parsed = support::parsed(&feed());
    let corpus = support::shipped();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime");
    let run = || {
        let mapped = runtime
            .block_on(segment(&parsed, PID, "Patient", corpus, None))
            .expect("the PID maps");
        assert!(mapped.resource().is_some(), "{:?}", mapped.outcomes());
    };
    // The first run fills what the process builds once.
    run();
    let counted = allocation_counter::measure(run);
    assert!(
        counted.count_total <= CEILING,
        "{} allocations of {} bytes against {CEILING}",
        counted.count_total,
        counted.bytes_total
    );
}
