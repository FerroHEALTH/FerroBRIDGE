// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/overview`: the traffic record, the mappings running, the
//! connections up and what needs the operator, in one document.
//!
//! Each fact comes from the source its own operator document reads: the
//! running load, the readiness indicators, the change feed's dead-letter
//! store, the run history and the revision store. A source that refuses
//! refuses the overview with its own problem, never an empty list. No
//! specification governs this document: our own design
//! (`docs/architecture.md` section 4.10).

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use ferrobridge_operator_api::etl::{Progress, Run, RunSummary};
use ferrobridge_operator_api::overview::{
    Attention, AttentionKind, AttentionState, ChangeFeed, Connections, LaneTraffic, Mappings,
    Overview, TrafficLane,
};
use ferrohealth_health::document::{Readiness, State as Health};
use ferrohealth_health::lifecycle::Lifecycle;
use ferrohealth_health::registry::Registry;
use openehr_mapping_core::diagnostic::Severity;

use super::Operator;
use super::refused::Refused;
use super::save::Failure;
use crate::etl::history::summary;
use crate::problem::Kind;
use crate::traffic::{Counted, Outcome, Traffic};

/// How far back the overview reads finished runs: past the start of yesterday
/// in every time zone, whatever a clock change makes of the day. The traffic
/// record leaves out what is older than it shows.
const COUNTED: jiff::SignedDuration = jiff::SignedDuration::from_hours(72);

/// What the overview reads.
#[derive(Debug, Clone)]
pub struct Sources {
    /// The running load and the revision store.
    pub operator: Arc<Operator>,
    /// The readiness indicators.
    pub health: Registry,
    /// The process lifecycle the indicators are read under.
    pub lifecycle: Lifecycle,
    /// The traffic record.
    pub traffic: Arc<Traffic>,
    /// The change feed's consumers, when one runs.
    pub change_feed: Option<Arc<crate::change_feed::report::Report>>,
    /// The run history, when the bridge has a CDM database.
    pub etl_history: Option<Arc<crate::etl::history::Store>>,
    /// The inbound sources, when the bridge keeps any.
    pub inbound: Option<Arc<crate::sources::Sources>>,
}

/// `GET /operator/overview`.
pub async fn overview(State(sources): State<Sources>) -> Response {
    match read(&sources).await {
        Ok(overview) => axum::Json(overview).into_response(),
        Err(refused) => refused,
    }
}

/// Reads every source into the overview.
async fn read(sources: &Sources) -> Result<Overview, Response> {
    let at = jiff::Timestamp::now();
    let snapshot = sources.operator.snapshot();
    let state = snapshot.document(sources.operator.roots());
    let readiness = sources.health.readiness(&sources.lifecycle).await;
    let mut attention = connections_down(&readiness);
    let mut counted = Vec::new();
    let mut change_feed = None;
    if let Some(inbound) = &sources.inbound {
        attention.extend(inbound.uncovered().into_iter().map(losing));
    }
    attention.extend(mapping_files(&state.diagnostics, snapshot.loaded()));
    if let Some(report) = &sources.change_feed {
        let events = report
            .document()
            .await
            .map_err(|error| super::dead_letters_unavailable(&error).into_response())?;
        attention.extend(parked(&events));
        change_feed = Some(consumers(&events));
    }
    if let Some(history) = &sources.etl_history {
        let (newest, last, finished) = tokio::try_join!(
            history.newest(),
            history.newest_finished(),
            history.finished_since(at - COUNTED)
        )
        .map_err(|error| super::etl::history_unavailable(&error).into_response())?;
        attention.extend(newest.as_ref().and_then(stopped_run));
        attention.extend(last.as_ref().and_then(refusing_run));
        counted.extend(run_counts(&finished)?);
    }
    match super::revisions::routes::listing(Arc::clone(&sources.operator)).await {
        Ok(revisions) => attention.extend(waiting(&revisions)),
        Err(Failure::Unconfigured) => {}
        Err(failure) => return Err(failure.into_response()),
    }
    let reading = sources.traffic.read(&at, &counted);
    let (errors, warnings) =
        state
            .diagnostics
            .iter()
            .fold((0, 0), |(e, w), diagnostic| match diagnostic.severity() {
                Severity::Error => (e + 1, w),
                Severity::Warning => (e, w + 1),
            });
    Ok(Overview {
        at: at.to_string(),
        today: reading.today,
        yesterday: reading.yesterday,
        lanes: reading
            .lanes
            .into_iter()
            .map(|(lane, counts)| LaneTraffic { lane, counts })
            .collect(),
        hours: reading.hours,
        mappings: Mappings {
            fhirconnect: state.counts.programs,
            omocl: state.counts.omocl_files,
            errors,
            warnings,
        },
        connections: Connections {
            up: readiness
                .indicators
                .iter()
                .filter(|indicator| indicator.state == Health::Up)
                .count(),
            total: readiness.indicators.len(),
            checked: at.to_string(),
        },
        change_feed,
        attention,
    })
}

/// The change feed's consumers, those following and the events they park.
fn consumers(events: &ferrobridge_operator_api::events::Events) -> ChangeFeed {
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    ChangeFeed {
        consumers: count(events.consumers.len()),
        following: count(
            events
                .consumers
                .iter()
                .filter(|consumer| {
                    consumer.state == ferrobridge_operator_api::events::State::Following
                })
                .count(),
        ),
        parked: count(
            events
                .consumers
                .iter()
                .map(|consumer| consumer.parked.len())
                .sum(),
        ),
    }
}

/// An item for every readiness check that is not up, down first.
fn connections_down(readiness: &Readiness) -> Vec<Attention> {
    let mut items: Vec<Attention> = readiness
        .indicators
        .iter()
        .filter_map(|indicator| {
            let state = match indicator.state {
                Health::Up => return None,
                Health::Degraded => AttentionState::Degraded,
                Health::Down => AttentionState::Down,
            };
            Some(Attention {
                kind: AttentionKind::Connection,
                state,
                subject: indicator.name.clone(),
                count: 1,
                since: None,
                resource: String::from("/operator/readiness"),
            })
        })
        .collect();
    items.sort_by_key(|item| item.state != AttentionState::Down);
    items
}

/// The item for the identifier domain `system`, whose patients reach the index
/// as a whole, so what an HL7 v2 message leaves out is gone there.
fn losing(system: String) -> Attention {
    Attention {
        kind: AttentionKind::PatientFeed,
        state: AttentionState::LosesValues,
        subject: system,
        count: 1,
        since: None,
        resource: String::from("/operator/sources"),
    }
}

/// An item for every mapping file with diagnostics: its errors when it has
/// any, else its warnings.
fn mapping_files(
    diagnostics: &[openehr_mapping_core::diagnostic::Diagnostic],
    loaded: jiff::Timestamp,
) -> Vec<Attention> {
    let mut files: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for diagnostic in diagnostics {
        let counted = files
            .entry(diagnostic.file().to_string_lossy().into_owned())
            .or_default();
        match diagnostic.severity() {
            Severity::Error => counted.0 = counted.0.saturating_add(1),
            Severity::Warning => counted.1 = counted.1.saturating_add(1),
        }
    }
    let mut items: Vec<Attention> = files
        .into_iter()
        .map(|(file, (errors, warnings))| {
            let (state, count) = if errors > 0 {
                (AttentionState::Errors, errors)
            } else {
                (AttentionState::Warnings, warnings)
            };
            Attention {
                kind: AttentionKind::Mapping,
                state,
                resource: format!("/operator/mappings/{file}"),
                subject: file,
                count,
                since: Some(loaded.to_string()),
            }
        })
        .collect();
    items.sort_by_key(|item| item.state != AttentionState::Errors);
    items
}

/// An item for every consumer holding open parked events, since the oldest.
fn parked(events: &ferrobridge_operator_api::events::Events) -> Vec<Attention> {
    events
        .consumers
        .iter()
        .filter(|consumer| !consumer.parked.is_empty())
        .map(|consumer| Attention {
            kind: AttentionKind::ChangeFeed,
            state: AttentionState::Parked,
            subject: consumer.name.clone(),
            count: u64::try_from(consumer.parked.len()).unwrap_or(u64::MAX),
            since: consumer.parked.iter().map(|event| event.at.clone()).min(),
            resource: String::from("/operator/events"),
        })
        .collect()
}

/// An item for the newest run `run` when something stopped it or it never ended.
fn stopped_run(run: &Run) -> Option<Attention> {
    matches!(
        run.course.progress,
        Progress::BrokenOff | Progress::NeverEnded
    )
    .then(|| Attention {
        kind: AttentionKind::Run,
        state: AttentionState::BrokenOff,
        subject: run.id.clone(),
        count: 1,
        since: run
            .course
            .finished
            .clone()
            .or_else(|| Some(run.started.clone())),
        resource: format!("/operator/etl/runs/{}", run.id),
    })
}

/// An item for the newest finished run `run` when it refused records.
fn refusing_run(run: &Run) -> Option<Attention> {
    let refusals = summary(run).refusals;
    (refusals > 0).then(|| Attention {
        kind: AttentionKind::Run,
        state: AttentionState::Refusals,
        subject: run.id.clone(),
        count: refusals,
        since: run.course.finished.clone(),
        resource: format!("/operator/etl/runs/{}", run.id),
    })
}

/// The records each run of `runs` mapped and refused, at the instant it
/// ended; a run whose end is no instant refuses the overview.
fn run_counts(runs: &[RunSummary]) -> Result<Vec<Counted>, Response> {
    let mut counted = Vec::with_capacity(runs.len().saturating_mul(2));
    for run in runs {
        let Some(ended) = run.course.finished.as_deref() else {
            continue;
        };
        let finished = ended.parse::<jiff::Timestamp>().map_err(|error| {
            tracing::error!(%error, "the run history holds a run whose finish is no instant");
            Refused::Problem(
                Kind::RunHistoryUnavailable,
                "the run history could not be read",
            )
            .into_response()
        })?;
        counted.push((
            finished,
            TrafficLane::Omop,
            Outcome::Mapped,
            run.compositions.committed,
        ));
        counted.push((
            finished,
            TrafficLane::Omop,
            Outcome::Refused,
            run.compositions.refused,
        ));
    }
    Ok(counted)
}

/// An item for every revision saved after the running one and not applied.
fn waiting(revisions: &ferrobridge_operator_api::revisions::Revisions) -> Vec<Attention> {
    revisions
        .revisions
        .iter()
        .take_while(|revision| Some(&revision.id) != revisions.running.as_ref())
        .filter(|revision| !revision.applied)
        .map(|revision| Attention {
            kind: AttentionKind::Version,
            state: AttentionState::Waiting,
            subject: revision.id.clone(),
            count: 1,
            since: Some(revision.time.clone()),
            resource: format!("/operator/revisions/{}", revision.id),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::events::{Consumer, Events, Parked, Position, Source, State};
    use ferrobridge_operator_api::overview::ChangeFeed;

    use super::consumers;

    fn position() -> Position {
        Position {
            stream: String::from("clinical"),
            at: String::from("7"),
            versions_at_instant: None,
        }
    }

    fn consumer(state: State, parked: u64) -> Consumer {
        Consumer {
            name: format!("consumer-{parked}"),
            source: Source::Ferroehr,
            reader: String::from("ferrobridge-events"),
            positions: vec![position()],
            state,
            published: 0,
            last_published: None,
            last_error: None,
            parked: (0..parked)
                .map(|id| Parked {
                    id,
                    position: position(),
                    contribution_id: None,
                    ehr_id: None,
                    erasure: false,
                    versions: Vec::new(),
                    cause: String::from("the receiver refused it"),
                    attempts: 3,
                    at: String::from("2026-12-18T12:00:00Z"),
                    replay_requested: false,
                    decision: None,
                })
                .collect(),
        }
    }

    #[test]
    fn the_change_feed_counts_its_consumers_those_following_and_their_parked_events() {
        let events = Events {
            consumers: vec![
                consumer(State::Following, 0),
                consumer(State::Following, 2),
                consumer(State::Stalled, 1),
            ],
            topology: None,
        };
        assert_eq!(
            ChangeFeed {
                consumers: 3,
                following: 2,
                parked: 3,
            },
            consumers(&events)
        );
    }
}
