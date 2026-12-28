// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator API: the engine state and the mapping files, read by an
//! operator console under the operator scope.
//!
//! The API is mounted under `/operator` when `[operator] enabled` is true,
//! which the configuration refuses without `[auth]`, and every route passes
//! the layer of [`guard::layer`]. `GET /operator/state` answers what the running load
//! compiled, `GET /operator/mappings` every mapping file with its digest, owner,
//! state and counts and `GET /operator/programs/{path}` what one compiled to
//! ([`programs`]), `GET /operator/mappings/{path}` one file's verbatim bytes with its
//! digest as the `ETag`, and `GET /operator/configuration` the configuration
//! the bridge started on, every secret by reference alone
//! ([`crate::config::document`]), `GET /operator/etl/runs` the OMOP ETL runs the bridge
//! schema keeps, one of them, its report, and Run now and a retry ([`etl`]),
//! `GET /operator/templates/{id}/example` a synthetic example composition
//! of a template ([`templates`]),
//! `GET /operator/hl7v2/concept-maps` the HL7 v2 face's `ConceptMap`
//! directory, `GET /operator/events` the change-feed consumers, their
//! parked events and the AMQP topology, and `POST
//! /operator/events/{consumer}/parked/{id}/replay` a replay of one
//! (`crate::change_feed::report`). With `[state]`, `POST
//! /operator/mappings/check` checks a draft over the running set, `PUT
//! /operator/mappings/{path}` saves one as a new running revision, and `POST
//! /operator/reload` compiles the provisioned files and the running revision
//! again ([`save`], [`reload`]), and `GET /operator/revisions`, one revision,
//! its `/diff` and `POST /operator/revisions/{id}/apply` read and apply the
//! history of the console files ([`revisions`]), with the export of a
//! revision as a ZIP and the import of one as an unapplied revision. Every
//! replica runs the running revision ([`watch`]). No specification governs
//! the operator surface: our own design.

pub mod audit;
mod connections;
pub mod etl;
pub mod facade;
pub mod failures;
pub mod guard;
pub mod hl7v2;
pub mod inbound;
pub mod journal;
mod lane;
pub mod notifications;
pub mod omop;
pub mod overview;
pub mod programs;
mod refused;
pub mod registers;
pub mod reload;
pub mod revisions;
pub mod samples;
pub mod save;
mod settle;
pub mod snapshot;
pub mod sources;
pub mod templates;
pub mod test_cases;
mod trial;
pub mod watch;
mod words;

use std::sync::Arc;

use ferrohealth_health::lifecycle::Lifecycle;
use ferrohealth_health::registry::Registry;
use std::sync::RwLock;

use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use http::StatusCode;
use http::header;

use crate::mappings::files;
use crate::mappings::files::Root;
use crate::mappings::revisions::Revisions;
use crate::mappings::shipped::holds::Holds;
use crate::operator::snapshot::Snapshot;
use crate::problem::Kind;
use lane::Lane;
use refused::Refused;

/// What the operator routes read and write.
#[derive(Debug)]
pub struct Operator {
    /// The provisioned mapping directories.
    roots: Vec<Root>,
    /// The running load, swapped whole on a reload.
    snapshot: RwLock<Arc<Snapshot>>,
    /// What a reload compiles against, when saving is configured.
    reloader: Option<reload::Reloader>,
    /// Held for the whole of a check, a save or a reload, so they never
    /// interleave on this replica.
    saving: tokio::sync::Mutex<()>,
    /// The configuration the bridge started on, when it is answered.
    configuration: Option<ferrobridge_operator_api::configuration::Configuration>,
    /// The mapping-set revisions, when saving is configured.
    revisions: Option<Revisions>,
    /// The shipped templates the CDR does not serve as shipped.
    holds: Arc<Holds>,
}

impl Operator {
    /// Returns the read-only operator surface over `roots` and the running
    /// load `snapshot` describes.
    #[must_use]
    pub fn new(roots: Vec<Root>, snapshot: Snapshot) -> Self {
        Self {
            roots,
            snapshot: RwLock::new(Arc::new(snapshot)),
            reloader: None,
            saving: tokio::sync::Mutex::new(()),
            configuration: None,
            revisions: None,
            holds: Arc::default(),
        }
    }

    /// Returns this surface naming the templates of `holds` as waiting.
    #[must_use]
    pub fn with_holds(mut self, holds: Arc<Holds>) -> Self {
        self.holds = holds;
        self
    }

    /// Returns this surface answering `configuration` as the running
    /// configuration.
    #[must_use]
    pub fn with_configuration(
        mut self,
        configuration: ferrobridge_operator_api::configuration::Configuration,
    ) -> Self {
        self.configuration = Some(configuration);
        self
    }

    /// Returns this surface saving revisions into `revisions` and reloading
    /// through `reloader`.
    ///
    /// The running revision's files join the set beside the provisioned
    /// ones.
    #[must_use]
    pub fn with_saving(mut self, revisions: Revisions, reloader: reload::Reloader) -> Self {
        self.revisions = Some(revisions);
        self.reloader = Some(reloader);
        self
    }

    /// Returns the FHIR Mapping Language maps of the running revision, which
    /// every reload on this replica replaces, when saving is configured.
    #[must_use]
    pub fn structuremaps(&self) -> Option<&Arc<crate::structuremap::Running>> {
        self.reloader
            .as_ref()
            .and_then(|reloader| reloader.structuremaps.as_ref())
    }

    /// Returns the provisioned mapping directories.
    #[must_use]
    pub fn roots(&self) -> &[Root] {
        &self.roots
    }

    /// Returns the mapping-set revisions, when saving is configured.
    #[must_use]
    pub const fn revisions(&self) -> Option<&Revisions> {
        self.revisions.as_ref()
    }

    /// Returns the running load, taken once per request.
    #[must_use]
    pub fn snapshot(&self) -> Arc<Snapshot> {
        // NOTE: no specification governs this: our own design; the lock only
        // guards an `Arc` swap, so a poisoned lock still holds a whole set.
        Arc::clone(
            &self
                .snapshot
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Replaces the running load every later request reads.
    pub fn replace(&self, snapshot: Snapshot) {
        *self
            .snapshot
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(snapshot);
    }

    /// Returns `report` as a check answers it, each file by its wire path.
    #[must_use]
    pub fn load_report(
        &self,
        report: &crate::check::Report,
    ) -> ferrobridge_operator_api::operator::LoadReport {
        ferrobridge_operator_api::operator::LoadReport {
            clean: report.is_clean(),
            counts: report.counts(),
            diagnostics: report
                .diagnostics()
                .iter()
                .map(|diagnostic| {
                    crate::check::shown_diagnostic(
                        diagnostic,
                        &snapshot::shown(&self.roots, diagnostic.file()),
                    )
                })
                .collect(),
        }
    }
}

/// What the failures are settled through: the queue, what moves a composition to another
/// record, and the facade a report in dispute is changed through.
type Settling = (
    Option<Arc<crate::failures::queue::Queue>>,
    Option<Arc<crate::misfiled::Misfiled>>,
    Option<Arc<crate::facade::Facade>>,
);

/// Returns the operator routes, every one guarded by the gate of `smart` and its
/// operator scope.
///
/// They read `sources`, the `concept_maps` of the HL7 v2 face, the ETL
/// `launcher`, the failures `queue` with what `misfiled` moves and the
/// facade a report in `disputed` is changed through, and the
/// `connections`.
pub fn routes(
    sources: overview::Sources,
    smart: &crate::smart::Smart,
    concept_maps: Option<Arc<crate::hl7v2::directory::Directory>>,
    launcher: Option<Arc<crate::etl::launch::Launcher>>,
    (queue, misfiled, disputed): Settling,
    connections: crate::connections::Listing,
) -> Router {
    let operator = Arc::clone(&sources.operator);
    let change_feed = sources.change_feed.clone();
    let etl_history = sources.etl_history.clone();
    let compiled = programs::routes(programs::Programs {
        operator: Arc::clone(&operator),
        traffic: Arc::clone(&sources.traffic),
        etl_history: etl_history.clone(),
        queue: queue.clone(),
    });
    let readiness = Router::new()
        .route("/operator/readiness", get(readiness))
        .with_state((sources.health.clone(), sources.lifecycle.clone()));
    let summary = Router::new()
        .route("/operator/overview", get(overview::overview))
        .with_state(sources);
    let lane = Router::new()
        .route("/operator/events", get(events_lane))
        .route(
            "/operator/events/{consumer}/parked/{id}/{decision}",
            post(settle_parked),
        )
        .with_state(change_feed);
    let failed = failures::routes(failures::Failures {
        queue,
        launcher: launcher.clone(),
        misfiled,
        facade: disputed,
    });
    let cdm = omop::routes(etl_history.clone());
    let history = etl::routes(etl::Etl {
        history: etl_history,
        launcher,
    });
    let face = Router::new()
        .route("/operator/hl7v2/concept-maps", get(concept_map_directory))
        .with_state(concept_maps);
    Router::new()
        .route("/operator/state", get(state))
        .route("/operator/configuration", get(running_configuration))
        .route("/operator/mappings/check", post(save::check))
        .route("/operator/mappings/{*path}", get(mapping).put(save::save))
        .route("/operator/reload", post(save::reload))
        .route("/operator/templates", get(templates::list))
        .route("/operator/templates/{id}/example", get(templates::example))
        .route("/operator/revisions", get(revisions::routes::list))
        .route(
            "/operator/revisions/import",
            post(revisions::exchange::import),
        )
        .route(
            "/operator/revisions/{id}/export",
            get(revisions::exchange::export),
        )
        .route("/operator/revisions/{id}", get(revisions::routes::one))
        .route(
            "/operator/revisions/{id}/diff",
            get(revisions::routes::differences),
        )
        .route(
            "/operator/revisions/{id}/apply",
            post(revisions::routes::apply),
        )
        .with_state(operator)
        .merge(readiness)
        .merge(summary)
        .merge(lane)
        .merge(history)
        .merge(failed)
        .merge(face)
        .merge(compiled)
        .merge(connections::routes(connections))
        .merge(cdm)
        .route_layer(guard::layer(smart))
}

/// `GET /operator/readiness`: the readiness document with each indicator's
/// detail, which the open `/health/readiness` withholds; `200` while the
/// process is ready and `503` otherwise.
async fn readiness(State((health, lifecycle)): State<(Registry, Lifecycle)>) -> Response {
    let document = health.readiness(&lifecycle).await;
    let status = if document.is_ready() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, axum::Json(document)).into_response()
}

/// `GET /operator/events`: the change-feed consumers with their open parked
/// events and the AMQP topology, an empty document when no consumer runs.
async fn events_lane(
    State(report): State<Option<Arc<crate::change_feed::report::Report>>>,
) -> Response {
    let Some(report) = report else {
        return axum::Json(ferrobridge_operator_api::events::Events::default()).into_response();
    };
    match report.document().await {
        Ok(document) => axum::Json(document).into_response(),
        Err(error) => dead_letters_unavailable(&error).into_response(),
    }
}

/// `POST /operator/events/{consumer}/parked/{id}/{decision}`: settles one
/// parked event by `retry`, offered again before its consumer's next page
/// (`202`), or `discard`, never offered again (`204`), recording who decided
/// and the reason the `ferrobridge-reason` header gives; `400` without a
/// reason, `404` when no running consumer, open parked event or decision has
/// the name.
async fn settle_parked(
    State(report): State<Option<Arc<crate::change_feed::report::Report>>>,
    Path((consumer, id, decision)): Path<(String, String, String)>,
    headers: HeaderMap,
    access: ferrohealth_smart::resource::Access,
) -> Response {
    use crate::change_feed::report::Ruled;
    use crate::retry::Decision;

    let (Some(report), Ok(id), Some(decision)) =
        (report, id.parse::<u64>(), Decision::parse(&decision))
    else {
        return Refused::Problem(Kind::NotFound, "no parked event has this number").into_response();
    };
    let settled = settle::settle(
        &access,
        decision,
        save::reason(&headers),
        "a settlement names its reason in one short line of the ferrobridge-reason header",
        async |decided| match report.settle(&consumer, id, decided).await {
            Ok(Ruled::Recorded) => Ok(()),
            Ok(Ruled::UnknownConsumer) => Err(Refused::Problem(
                Kind::NotFound,
                "no change-feed consumer runs under this name",
            )),
            Ok(Ruled::UnknownEvent) => Err(Refused::Problem(
                Kind::NotFound,
                "no open parked event has this number",
            )),
            Err(error) => Err(dead_letters_unavailable(&error)),
        },
    )
    .await;
    let decided = match settled {
        Ok(decided) => decided,
        Err(refused) => return refused.into_response(),
    };
    let status = match decision {
        Decision::Retry => StatusCode::ACCEPTED,
        Decision::Discard => StatusCode::NO_CONTENT,
    };
    guard::audited!(
        decided.by.as_str(),
        decision.as_str(),
        status,
        reason = decided.reason.as_str(),
        consumer = consumer.as_str(),
        parked = id,
    )
    .await;
    status.into_response()
}

/// `GET /operator/hl7v2/concept-maps`: the HL7 v2 face's `ConceptMap`
/// directory with the messages each map served, `404` when the face is off.
async fn concept_map_directory(
    Lane(directory): Lane<crate::hl7v2::directory::Directory>,
) -> Response {
    axum::Json(directory.document()).into_response()
}

/// Returns the `500` of a dead-letter store that refused, its cause logged.
fn dead_letters_unavailable(error: &crate::change_feed::dead_letter::DeadLetterError) -> Refused {
    tracing::error!(reason = %crate::indicators::reason(error), "the dead-letter store refused the call");
    Refused::Problem(
        Kind::DeadLettersUnavailable,
        "the dead-letter store could not be read or written",
    )
}

/// `GET /operator/state`: the running load.
async fn state(State(operator): State<Arc<Operator>>) -> Response {
    axum::Json(operator.snapshot().document(&operator.roots)).into_response()
}

/// `GET /operator/configuration`: the configuration the bridge started on.
async fn running_configuration(State(operator): State<Arc<Operator>>) -> Response {
    match operator.configuration.as_ref() {
        Some(configuration) => axum::Json(configuration).into_response(),
        None => Refused::Problem(
            Kind::NotFound,
            "this operator API answers no running configuration",
        )
        .into_response(),
    }
}

/// `GET /operator/mappings/{path}`: one file's verbatim bytes.
async fn mapping(State(operator): State<Arc<Operator>>, Path(path): Path<String>) -> Response {
    blocking(move || read_mapping(&operator, &path)).await
}

/// Resolves and reads the file `path` names, on a blocking thread: a
/// provisioned file from disk, otherwise a console file of the running
/// revision.
fn read_mapping(operator: &Operator, path: &str) -> Response {
    let Some(media_type) = ferrobridge_operator_api::operator::media_type(path) else {
        return NO_MAPPING_FILE.into_response();
    };
    let located = match files::resolve(&operator.roots, path) {
        Ok(located) => located,
        Err(files::PathError::Read { path, source }) => {
            return unreadable(&crate::walk::Error { path, source });
        }
        Err(files::PathError::UnknownRoot | files::PathError::Absent) => {
            return match operator.snapshot().console().files().get(path) {
                Some(bytes) => served(bytes.to_vec(), media_type),
                None => NO_MAPPING_FILE.into_response(),
            };
        }
        Err(files::PathError::Step) => return NO_MAPPING_FILE.into_response(),
    };
    match std::fs::read(located.path()) {
        Ok(bytes) => served(bytes, media_type),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            NO_MAPPING_FILE.into_response()
        }
        Err(error) => unreadable(&crate::walk::Error {
            path: located.path().to_path_buf(),
            source: error,
        }),
    }
}

/// Returns the answer that serves one mapping file's `bytes` as
/// `media_type`, its digest as the `ETag`.
fn served(bytes: Vec<u8>, media_type: &'static str) -> Response {
    let etag = format!("\"{}\"", files::sha256(&bytes));
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, media_type.to_owned()),
            (header::ETAG, etag),
        ],
        bytes,
    )
        .into_response()
}

/// Runs `work`, which reads the file system, off the async runtime.
///
/// A task that panics answers `500` through the same refusal as a read fault.
async fn blocking(work: impl FnOnce() -> Response + Send + 'static) -> Response {
    match tokio::task::spawn_blocking(work).await {
        Ok(response) => response,
        Err(error) => {
            tracing::error!(%error, "an operator file read did not finish");
            UNREADABLE.into_response()
        }
    }
}

/// The `404` of a path that names no mapping file.
const NO_MAPPING_FILE: Refused =
    Refused::Problem(Kind::NotFound, "no mapping file is at this path");

/// The `500` of a mapping directory that could not be read.
const UNREADABLE: Refused =
    Refused::Problem(Kind::Unreadable, "a mapping directory could not be read");

/// Returns the `500` of a mapping directory that could not be read.
fn unreadable(error: &crate::walk::Error) -> Response {
    tracing::error!(
        path = %error.path.display(),
        error = %error.source,
        "a mapping directory could not be read"
    );
    UNREADABLE.into_response()
}

/// The operator API over `operator`, guarded by `smart`'s operator scope:
/// every route runs under the operator action record and its calls count
/// under the `operator` lane.
pub(crate) fn mounted(
    state: &crate::state::AppState,
    operator: &Arc<Operator>,
    smart: &crate::smart::Smart,
) -> Router {
    let record = state.journal().cloned();
    let samples = samples::Samples {
        operator: Arc::clone(operator),
        dry_run: state.dry_run().cloned(),
        packages: state.packages().cloned(),
    };
    routes(
        overview::Sources {
            operator: Arc::clone(operator),
            health: state.health().clone(),
            lifecycle: state.lifecycle().clone(),
            traffic: Arc::clone(state.traffic()),
            change_feed: state.change_feed().cloned(),
            etl_history: state.etl_history().cloned(),
        },
        smart,
        state.concept_maps().cloned(),
        state.etl_launcher().cloned(),
        (
            state
                .store()
                .map(|store| Arc::new(crate::failures::queue::Queue::new(store.pool().clone()))),
            state.misfiled().cloned(),
            state.facade().cloned(),
        ),
        state.connections(),
    )
    .merge(registers::routes(state.registers().cloned(), smart))
    .merge(hl7v2::routes(
        state
            .hl7v2_runs()
            .then(|| Arc::clone(state.hl7v2_messages())),
        state.hl7v2_face().cloned(),
        smart,
    ))
    .merge(facade::routes(
        state
            .facade()
            .map(|mounted| (Arc::clone(mounted), Arc::clone(state.facade_requests()))),
        smart,
    ))
    .merge(sources::routes(state.sources().cloned(), smart))
    .merge(trial::routes(
        (state.sources().cloned(), state.hl7v2_face().cloned()),
        smart,
    ))
    .merge(words::routes(
        (
            state
                .store()
                .map(|store| Arc::new(crate::failures::queue::Queue::new(store.pool().clone()))),
            state.facade().cloned(),
        ),
        smart,
    ))
    .merge(inbound::routes(state.intake().cloned(), smart))
    .merge(audit::routes(record.clone(), smart))
    .merge(notifications::routes(state.notifier().cloned(), smart))
    .merge(test_cases::routes(
        test_cases::Cases {
            store: state.test_cases().cloned(),
            samples: samples.clone(),
            operations: state.operations_handle().cloned(),
        },
        smart,
    ))
    .merge(samples::routes(samples, smart))
    .layer(axum::middleware::from_fn_with_state(
        record,
        journal::scoped,
    ))
    .layer(axum::middleware::from_fn_with_state(
        "operator",
        crate::connections::calls::scoped,
    ))
}
