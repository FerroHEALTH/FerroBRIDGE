// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Today's calls to the CDR and the terminology server, by operation.
//!
//! The CDR's engine and the terminology client report each call they send
//! once it is done: the connection, the operation, its latency, whether the
//! upstream refused it, and the lane whose task made it, read from
//! [`LANE`]. An ITS-REST call is counted under its method and route
//! template ([`its_rest`]), so no identifier reaches the count. The counts
//! cover the current day in the traffic record's time zone and start again
//! at midnight and on a restart. No specification governs this: our own
//! design (`docs/architecture.md`, "Connections").

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ferrobridge_operator_api::connections::OperationCalls;
use jiff::civil::Date;
use jiff::tz::TimeZone;

/// How many latencies of each operation are kept for its p95: the last
/// ones, as a ring.
pub const SAMPLES: usize = 4096;

tokio::task_local! {
    /// The lane whose task makes a call, by the name `GET /health/info` or
    /// the change feed gives it; a call outside every lane's scope counts
    /// with no lane.
    pub static LANE: &'static str;
}

/// The ITS-REST path segments that name a resource or an operation; every
/// other segment is an identifier.
const ITS_REST_SEGMENTS: [&str; 27] = [
    "ehr",
    "ehr_status",
    "versioned_ehr_status",
    "composition",
    "versioned_composition",
    "contribution",
    "directory",
    "version",
    "revision_history",
    "query",
    "aql",
    "definition",
    "template",
    "adl1.4",
    "adl2",
    "example",
    "demographic",
    "party",
    "versioned_party",
    "agent",
    "group",
    "organisation",
    "person",
    "role",
    "extension",
    "changes",
    "outbox",
];

/// Today's calls of every connection the bridge counts.
#[derive(Debug)]
pub struct Calls {
    /// The zone a day is read in.
    zone: TimeZone,
    /// The day counted and its tallies.
    day: Mutex<Day>,
}

/// One day's tallies.
#[derive(Debug, Default)]
struct Day {
    /// The day, once a call was counted.
    date: Option<Date>,
    /// The tallies by connection and operation.
    tallies: BTreeMap<(&'static str, String), Tally>,
}

/// One operation's calls of a day.
#[derive(Debug, Default)]
struct Tally {
    /// How many of them were refused.
    refused: u64,
    /// Their latencies.
    latencies: Latencies,
    /// The lanes that made them.
    lanes: BTreeSet<&'static str>,
}

/// One call, as its sender reports it.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    /// The connection, by the name of its readiness indicator.
    pub connection: &'static str,
    /// The operation, an ITS-REST template or a FHIR operation.
    pub operation: &'a str,
    /// How long it took.
    pub latency: Duration,
    /// Whether it failed or was answered outside 2xx.
    pub refused: bool,
}

impl Calls {
    /// Returns an empty count whose days are read in `zone`.
    #[must_use]
    pub fn new(zone: TimeZone) -> Self {
        Self {
            zone,
            day: Mutex::default(),
        }
    }

    /// Counts `call` on the day of `at`, under the lane whose task made it.
    pub fn record(&self, call: &Call<'_>, at: &jiff::Timestamp) {
        let date = at.to_zoned_datetime(self.zone.clone()).date();
        // NOTE: a call made outside every lane's scope is legitimately one of
        // no lane, so the task-local's absence becomes `None`.
        let lane = LANE.try_with(|lane| *lane).ok();
        let mut day = self.lock();
        if day.date != Some(date) {
            *day = Day {
                date: Some(date),
                tallies: BTreeMap::new(),
            };
        }
        let tally = day
            .tallies
            .entry((call.connection, call.operation.to_owned()))
            .or_default();
        tally.latencies.push(call.latency);
        if call.refused {
            tally.refused = tally.refused.saturating_add(1);
        }
        if let Some(lane) = lane {
            tally.lanes.insert(lane);
        }
    }

    /// Returns the calls of `connection` on the day of `at`, the operations
    /// with the most refused first, then the most called.
    #[must_use]
    pub fn today(&self, connection: &str, at: &jiff::Timestamp) -> Vec<OperationCalls> {
        let date = at.to_zoned_datetime(self.zone.clone()).date();
        let day = self.lock();
        if day.date != Some(date) {
            return Vec::new();
        }
        let mut calls: Vec<OperationCalls> = day
            .tallies
            .iter()
            .filter(|((counted, _), _)| *counted == connection)
            .map(|((_, operation), tally)| OperationCalls {
                operation: operation.clone(),
                calls: tally.latencies.seen(),
                p95_ms: tally.latencies.p95(),
                refused: tally.refused,
                lanes: tally.lanes.iter().map(|lane| (*lane).to_owned()).collect(),
            })
            .collect();
        calls.sort_by(|a, b| {
            b.refused
                .cmp(&a.refused)
                .then(b.calls.cmp(&a.calls))
                .then_with(|| a.operation.cmp(&b.operation))
        });
        calls
    }

    /// Locks the day; a poisoned lock still holds whole tallies, since each
    /// change is one entry's.
    fn lock(&self) -> std::sync::MutexGuard<'_, Day> {
        self.day.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs `request` through `next` within the scope of the lane `lane`, so
/// the calls its handler sends count under that lane.
pub async fn scoped(
    axum::extract::State(lane): axum::extract::State<&'static str>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    LANE.scope(lane, next.run(request)).await
}

/// The terminology client's reports of its calls, counted under the
/// connection `terminology`.
#[derive(Debug)]
pub struct Terminology(pub std::sync::Arc<Calls>);

impl ferrobridge_term::client::Observer for Terminology {
    fn sent(&self, sent: &ferrobridge_term::client::Sent) {
        self.0.record(
            &Call {
                connection: "terminology",
                operation: sent.operation,
                latency: sent.latency,
                refused: sent.refused,
            },
            &jiff::Timestamp::now(),
        );
    }
}

/// The latencies of a stream of exchanges: how many it saw and the last
/// [`SAMPLES`] of them, in milliseconds.
#[derive(Debug, Clone, Default)]
pub struct Latencies {
    /// How many it saw.
    seen: u64,
    /// The last [`SAMPLES`] it saw, a ring the count indexes.
    kept: Vec<u64>,
}

impl Latencies {
    /// Counts one exchange that took `latency`.
    pub fn push(&mut self, latency: Duration) {
        let millis = u64::try_from(latency.as_millis()).unwrap_or(u64::MAX);
        let slot = usize::try_from(self.seen).unwrap_or(usize::MAX) % SAMPLES;
        match self.kept.get_mut(slot) {
            Some(kept) => *kept = millis,
            None => self.kept.push(millis),
        }
        self.seen = self.seen.saturating_add(1);
    }

    /// Returns how many exchanges it saw.
    #[must_use]
    pub const fn seen(&self) -> u64 {
        self.seen
    }

    /// Returns the 95th percentile of the kept latencies by the nearest-rank
    /// method; `0` for none.
    #[must_use]
    pub fn p95(&self) -> u64 {
        p95(&self.kept)
    }
}

/// Returns the 95th percentile of `latencies` by the nearest-rank method;
/// `0` for none.
fn p95(latencies: &[u64]) -> u64 {
    let mut sorted = latencies.to_vec();
    sorted.sort_unstable();
    // NOTE: the nearest rank is ceil(0.95 * n), counted from one.
    let rank = sorted.len().saturating_mul(95).div_ceil(100);
    rank.checked_sub(1)
        .and_then(|at| sorted.get(at))
        .copied()
        .unwrap_or(0)
}

/// Returns the operation an ITS-REST call of `method` on `path` counts under.
///
/// `path` is relative to the CDR's base; every segment that is not an
/// ITS-REST resource or operation name is written `{id}`.
#[must_use]
pub fn its_rest(method: &http::Method, path: &str) -> String {
    let template: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            if ITS_REST_SEGMENTS.contains(&segment) {
                segment
            } else {
                "{id}"
            }
        })
        .collect();
    format!("{method} /{}", template.join("/"))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jiff::tz::TimeZone;

    use super::{Call, Calls, LANE, its_rest, p95};

    fn call(operation: &str, millis: u64, refused: bool) -> Call<'_> {
        Call {
            connection: "cdr",
            operation,
            latency: Duration::from_millis(millis),
            refused,
        }
    }

    #[test]
    fn an_its_rest_path_keeps_its_names_and_hides_its_ids() {
        assert_eq!(
            "GET /ehr/{id}/composition/{id}",
            its_rest(
                &http::Method::GET,
                "/ehr/7d44b88c-4199-4bad-97dc-d78268e01398/composition/8849182c-82ad-4088-a07f-48ead4180515::bridge.example::1",
            ),
        );
        assert_eq!(
            "POST /query/aql",
            its_rest(&http::Method::POST, "/query/aql")
        );
        assert_eq!(
            "GET /definition/template/adl1.4/{id}",
            its_rest(
                &http::Method::GET,
                "/definition/template/adl1.4/vital_signs.v1"
            ),
        );
    }

    #[test]
    fn the_p95_is_the_nearest_rank() {
        let latencies: Vec<u64> = (1..=100).collect();
        assert_eq!(95, p95(&latencies));
        assert_eq!(7, p95(&[7]));
        assert_eq!(0, p95(&[]));
    }

    #[tokio::test]
    async fn a_call_counts_under_its_operation_and_its_lane() {
        let calls = Calls::new(TimeZone::UTC);
        let at: jiff::Timestamp = "2026-12-18T10:00:00Z".parse().expect("a timestamp");
        LANE.scope("facade", async {
            calls.record(&call("GET /ehr/{id}", 40, false), &at);
            calls.record(&call("POST /query/aql", 90, true), &at);
        })
        .await;
        calls.record(&call("GET /ehr/{id}", 60, false), &at);
        let today = calls.today("cdr", &at);
        assert_eq!(
            vec![("POST /query/aql", 1, 1), ("GET /ehr/{id}", 2, 0)],
            today
                .iter()
                .map(|counted| (counted.operation.as_str(), counted.calls, counted.refused))
                .collect::<Vec<_>>(),
            "the refused first"
        );
        assert_eq!(
            Some(&vec![String::from("facade")]),
            today.get(1).map(|counted| &counted.lanes)
        );
        assert_eq!(0, calls.today("terminology", &at).len());
    }

    #[test]
    fn a_new_day_starts_the_count_again() {
        let calls = Calls::new(TimeZone::UTC);
        let monday: jiff::Timestamp = "2026-12-14T23:00:00Z".parse().expect("a timestamp");
        let tuesday: jiff::Timestamp = "2026-12-15T01:00:00Z".parse().expect("a timestamp");
        calls.record(&call("GET /ehr/{id}", 40, false), &monday);
        assert_eq!(
            0,
            calls.today("cdr", &tuesday).len(),
            "a day not counted yet"
        );
        calls.record(&call("GET /ehr/{id}", 40, false), &tuesday);
        assert_eq!(0, calls.today("cdr", &monday).len(), "the day passed");
        assert_eq!(1, calls.today("cdr", &tuesday).len());
    }
}
