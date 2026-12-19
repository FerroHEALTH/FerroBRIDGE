// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facade's request record: every request under the FHIR base, read or
//! write, per hour for the last 24 hours, and today's refusals and SMART
//! scopes, in the bridge's own time zone.
//!
//! Two layers feed it. [`count`] wraps the facade's routes outside the
//! guard, so it sees a refusal at the gate too, and times each request.
//! [`credit`] runs inside the guard, where the caller's access is known,
//! and names the caller's scopes and client to the request. A refusal is
//! counted by its status and the issue code the facade answered with
//! ([`crate::facade::reply::Answered`]), never by its text, so no count
//! carries a token, a secret or a patient's identifier. A restart empties
//! the record. No specification governs it: our own design.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use ferrobridge_operator_api::facade::{
    Facade, Refusal, RequestHour, Requests as Count, ScopeUse, Security, ServedType,
};
use ferrohealth_smart::resource::Access;
use http::StatusCode;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use crate::connections::calls::Latencies;
use crate::facade::guard::Interaction;
use crate::facade::reply::Answered;
use crate::traffic::{HOURS, hour_of};

/// Whether a request reads or writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A read, a search, a history, a document, the capability or the
    /// discovery document.
    Read,
    /// Every other request.
    Write,
}

impl Kind {
    /// Returns the kind of `interaction`.
    #[must_use]
    pub const fn of(interaction: Interaction) -> Self {
        match interaction {
            Interaction::Capabilities
            | Interaction::Read
            | Interaction::Vread
            | Interaction::History
            | Interaction::Document
            | Interaction::Search
            | Interaction::Discovery => Self::Read,
            Interaction::Create
            | Interaction::Update
            | Interaction::Delete
            | Interaction::Validate
            | Interaction::Transaction
            | Interaction::Batch
            | Interaction::Operation
            | Interaction::Unclassified => Self::Write,
        }
    }
}

/// The caller an admitted request came from: the scopes its token granted
/// and its client.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    /// The granted scopes.
    pub scopes: Vec<String>,
    /// The client, when the token names one.
    pub client: Option<String>,
}

/// One answered request, as the layers saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Whether it read or wrote.
    pub kind: Kind,
    /// The status it was answered with.
    pub status: StatusCode,
    /// The issue code of an `OperationOutcome` answer.
    pub code: Option<&'static str>,
    /// How long it took.
    pub latency: Duration,
    /// The caller, when the guard admitted one.
    pub caller: Option<Caller>,
}

/// One scope's requests of a day.
#[derive(Debug, Clone, Default)]
struct ScopeTally {
    /// The requests and refusals.
    count: Count,
    /// The clients that made them.
    clients: BTreeSet<String>,
}

/// What the record holds for one day.
#[derive(Debug, Clone, Default)]
struct Day {
    /// The day, in the record's zone.
    date: Option<Date>,
    /// The requests and refusals.
    count: Count,
    /// Their latencies.
    latencies: Latencies,
    /// The refusals by status and issue code.
    refusals: BTreeMap<(u16, Option<&'static str>), u64>,
    /// The admitted requests by scope.
    scopes: BTreeMap<String, ScopeTally>,
    /// The requests no admitted caller made.
    uncredited: Count,
}

/// What the record holds between two reads.
#[derive(Debug, Clone, Default)]
struct Held {
    /// Today.
    day: Day,
    /// Each hour that counted something, oldest first, by the instant it
    /// starts, with its reads and writes.
    hours: VecDeque<(Timestamp, u64, u64)>,
}

impl Held {
    /// Moves the record to the day `date` and drops every hour that starts
    /// at or before `horizon`.
    fn roll(&mut self, date: Date, horizon: Timestamp) {
        if self.day.date != Some(date) {
            self.day = Day {
                date: Some(date),
                ..Day::default()
            };
        }
        while self
            .hours
            .front()
            .is_some_and(|(start, _, _)| *start <= horizon)
        {
            self.hours.pop_front();
        }
    }
}

/// Adds one request, refused or not, to `count`.
const fn tally(count: Count, refused: bool) -> Count {
    Count {
        requests: count.requests.saturating_add(1),
        refused: if refused {
            count.refused.saturating_add(1)
        } else {
            count.refused
        },
    }
}

/// The request record of one facade.
#[derive(Debug)]
pub struct Requests {
    zone: TimeZone,
    held: Mutex<Held>,
}

impl Default for Requests {
    /// Returns an empty record that keeps its days in the system's zone.
    fn default() -> Self {
        Self::new(TimeZone::system())
    }
}

impl Requests {
    /// Returns an empty record that keeps its days in `zone`.
    #[must_use]
    pub fn new(zone: TimeZone) -> Self {
        Self {
            zone,
            held: Mutex::new(Held::default()),
        }
    }

    /// Counts `answer`, answered at `at`.
    pub fn record(&self, answer: Answer, at: &Timestamp) {
        let now = at.to_zoned_datetime(self.zone.clone());
        let hour = hour_of(&now);
        let refused = answer.status.is_client_error() || answer.status.is_server_error();
        let mut held = self.lock();
        held.roll(now.date(), *at - SignedDuration::from_hours(HOURS));
        let day = &mut held.day;
        day.count = tally(day.count, refused);
        day.latencies.push(answer.latency);
        if refused {
            let refusals = day
                .refusals
                .entry((answer.status.as_u16(), answer.code))
                .or_default();
            *refusals = refusals.saturating_add(1);
        }
        match answer.caller {
            Some(caller) => {
                for scope in caller.scopes {
                    let scope = day.scopes.entry(scope).or_default();
                    scope.count = tally(scope.count, refused);
                    if let Some(client) = caller.client.as_ref() {
                        scope.clients.insert(client.clone());
                    }
                }
            }
            None => day.uncredited = tally(day.uncredited, refused),
        }
        let place = held.hours.partition_point(|(start, _, _)| *start < hour);
        if !matches!(held.hours.get(place), Some((start, _, _)) if *start == hour) {
            held.hours.insert(place, (hour, 0, 0));
        }
        if let Some((_, read, write)) = held.hours.get_mut(place) {
            let counted = match answer.kind {
                Kind::Read => read,
                Kind::Write => write,
            };
            *counted = counted.saturating_add(1);
        }
    }

    /// Returns the facade's document at `at`, with `resources` the types
    /// its mappings serve.
    #[must_use]
    pub fn facade(&self, at: &Timestamp, resources: Vec<ServedType>) -> Facade {
        let held = self.read(at);
        let mut refusals: Vec<Refusal> = held
            .day
            .refusals
            .iter()
            .map(|((status, code), count)| Refusal {
                status: *status,
                code: code.map(str::to_owned),
                count: *count,
            })
            .collect();
        refusals.sort_by(|a, b| b.count.cmp(&a.count).then(a.status.cmp(&b.status)));
        Facade {
            at: at.to_string(),
            today: held.day.count,
            hours: held
                .hours
                .iter()
                .map(|(start, read, write)| RequestHour {
                    start: start.to_string(),
                    read: *read,
                    write: *write,
                })
                .collect(),
            p95_ms: (held.day.latencies.seen() > 0).then(|| held.day.latencies.p95()),
            refusals,
            resources,
        }
    }

    /// Returns the security document at `at`.
    #[must_use]
    pub fn security(&self, at: &Timestamp) -> Security {
        let held = self.read(at);
        Security {
            at: at.to_string(),
            scopes: held
                .day
                .scopes
                .iter()
                .map(|(scope, tally)| ScopeUse {
                    scope: scope.clone(),
                    requests: tally.count.requests,
                    refused: tally.count.refused,
                    clients: u64::try_from(tally.clients.len()).unwrap_or(u64::MAX),
                })
                .collect(),
            uncredited: held.day.uncredited,
        }
    }

    /// Returns a copy of what the record holds at `at`.
    fn read(&self, at: &Timestamp) -> Held {
        let now = at.to_zoned_datetime(self.zone.clone());
        let mut held = self.lock();
        held.roll(now.date(), *at - SignedDuration::from_hours(HOURS));
        held.clone()
    }

    /// Locks the record; a poisoned lock still holds whole counts, since
    /// each change is one request's.
    fn lock(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where [`credit`] names the caller of a request to [`count`].
#[derive(Debug, Clone, Default)]
struct Credited(Arc<Mutex<Option<Caller>>>);

/// Counts each request under the FHIR base in `requests`, outside the
/// guard, so a refusal at the gate counts too.
pub async fn count(
    State(requests): State<Arc<Requests>>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(kind) = request
        .extensions()
        .get::<MatchedPath>()
        .and_then(|template| {
            crate::facade::guard::classify(
                request.method(),
                template.as_str(),
                request.uri().path(),
            )
        })
        .map(|classified| Kind::of(classified.interaction))
    else {
        return next.run(request).await;
    };
    let credited = Credited::default();
    request.extensions_mut().insert(credited.clone());
    let started = Instant::now();
    let response = next.run(request).await;
    let caller = credited
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    requests.record(
        Answer {
            kind,
            status: response.status(),
            code: response
                .extensions()
                .get::<Answered>()
                .map(|answered| answered.0.as_str()),
            latency: started.elapsed(),
            caller,
        },
        &Timestamp::now(),
    );
    response
}

/// Names the caller the guard admitted to [`count`], inside the guard.
pub async fn credit(request: Request, next: Next) -> Response {
    if let (Some(credited), Some(caller)) = (
        request.extensions().get::<Credited>(),
        request
            .extensions()
            .get::<Access>()
            .and_then(Access::caller),
    ) {
        *credited.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Caller {
            scopes: caller.scope().to_vec(),
            client: caller.client_id().map(str::to_owned),
        });
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ferrobridge_operator_api::facade::{Refusal, Requests as Count};
    use http::StatusCode;
    use jiff::Timestamp;
    use jiff::tz::TimeZone;

    use super::{Answer, Caller, Kind, Requests};

    fn at(text: &str) -> Timestamp {
        text.parse().expect("a test instant")
    }

    fn answer(kind: Kind, status: StatusCode, code: Option<&'static str>) -> Answer {
        Answer {
            kind,
            status,
            code,
            latency: Duration::from_millis(20),
            caller: Some(Caller {
                scopes: vec![String::from("user/Observation.rs")],
                client: Some(String::from("ward-app")),
            }),
        }
    }

    #[test]
    fn a_refusal_counts_under_its_status_code_and_scope() {
        let requests = Requests::new(TimeZone::UTC);
        let now = at("2026-12-19T09:15:00Z");
        requests.record(answer(Kind::Read, StatusCode::OK, None), &now);
        requests.record(
            answer(Kind::Write, StatusCode::FORBIDDEN, Some("forbidden")),
            &now,
        );

        let facade = requests.facade(&now, Vec::new());
        assert_eq!(
            Count {
                requests: 2,
                refused: 1
            },
            facade.today
        );
        assert_eq!(
            vec![Refusal {
                status: 403,
                code: Some(String::from("forbidden")),
                count: 1,
            }],
            facade.refusals
        );
        assert_eq!(Some(20), facade.p95_ms);
        assert_eq!(
            vec![(1, 1)],
            facade
                .hours
                .iter()
                .map(|hour| (hour.read, hour.write))
                .collect::<Vec<_>>()
        );
        let security = requests.security(&now);
        let scope = security.scopes.first().expect("the scope is counted");
        assert_eq!(
            ("user/Observation.rs", 2, 1, 1),
            (
                scope.scope.as_str(),
                scope.requests,
                scope.refused,
                scope.clients
            )
        );
    }

    #[test]
    fn a_request_no_caller_made_counts_uncredited() {
        let requests = Requests::new(TimeZone::UTC);
        let now = at("2026-12-19T09:15:00Z");
        let mut refused = answer(Kind::Read, StatusCode::UNAUTHORIZED, Some("login"));
        refused.caller = None;
        requests.record(refused, &now);

        let security = requests.security(&now);
        assert_eq!(0, security.scopes.len());
        assert_eq!(
            Count {
                requests: 1,
                refused: 1
            },
            security.uncredited
        );
    }

    #[test]
    fn the_day_and_the_hours_roll_over() {
        let requests = Requests::new(TimeZone::UTC);
        requests.record(
            answer(Kind::Read, StatusCode::OK, None),
            &at("2026-12-18T09:15:00Z"),
        );
        requests.record(
            answer(Kind::Read, StatusCode::OK, None),
            &at("2026-12-19T08:30:00Z"),
        );

        let later = requests.facade(&at("2026-12-19T09:20:00Z"), Vec::new());
        assert_eq!(1, later.today.requests, "yesterday's request is gone");
        assert_eq!(1, later.hours.len(), "the hour a day back is gone");
        assert_eq!(
            None,
            requests
                .facade(&at("2026-12-20T00:00:00Z"), Vec::new())
                .p95_ms
        );
    }
}
