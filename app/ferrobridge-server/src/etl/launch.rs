// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An OMOP ETL run started from the operator API: Run now, and the retry of
//! an earlier run's refused compositions.
//!
//! The [`Launcher`] starts one run at a time in the server's process, the
//! same job `etl run` runs ([`crate::etl::job::execute`]) over the OMOCL set
//! of the running revision, and answers the run's id once the run
//! history shows it as going on; a run the history cannot show does not start. A
//! second start while a run goes
//! on is refused. With `[state]` the run also holds the `omop-etl-run`
//! lease, so no other replica starts one beside it, and a run whose lease
//! another replica takes is stopped. No specification governs the operator
//! surface: our own design.

use std::sync::Arc;
use std::time::Duration;

use omop_cdm::writer::input::RunId;

use crate::cdr::CdrClient;
use crate::config::{CdmSettings, EtlSettings, Settings};
use crate::etl::RunOptions;
use crate::etl::job::{JobError, Start};
use crate::etl::report::RunReport;
use crate::store::Store;
use crate::store::lease::{Generation, Lane, Lease, LeaseError, Renewed};

/// The lane the lease of a started run names.
pub const LANE: &str = "omop-etl-run";

/// How long a claim or a renewal of the run's lease holds it.
const LEASE_TTL: Duration = Duration::from_secs(30);

/// The job a started run executes.
#[async_trait::async_trait]
pub trait Execute: Send + Sync + std::fmt::Debug + 'static {
    /// Runs the ETL once as `start` begins it, under `options`, and tells
    /// `start.begun` once the run history shows it.
    ///
    /// # Errors
    ///
    /// Returns the [`JobError`] of the step that stopped the run.
    async fn execute(&self, options: &RunOptions, start: Start) -> Result<RunReport, JobError>;

    /// Records that the run `run_id`, started at `started` under `options`, was
    /// stopped because another replica took its lease.
    async fn lost(&self, options: &RunOptions, run_id: &RunId, started: jiff::Timestamp);
}

/// The `etl run` job over the server's configuration.
#[derive(Debug)]
pub struct Job {
    /// The `[etl]` section.
    etl: EtlSettings,
    /// The `[cdm]` section.
    cdm: CdmSettings,
    /// The CDR the compositions are read from.
    cdr: CdrClient,
    /// The provisioned OMOCL directory.
    omocl: Option<std::path::PathBuf>,
    /// The shipped OMOCL sets below it.
    shipped: Vec<crate::mappings::shipped::omop::OmoclSet>,
    /// The store the console's OMOCL files are read from, when they join
    /// the set.
    console: Option<Store>,
    /// The state store whose failures queue keeps each run's refusals.
    failures: Option<Store>,
}

impl Job {
    /// Returns the job over `settings`, reading through `cdr` and, when the
    /// console's files join the OMOCL set, the running revision `store`
    /// keeps, and keeping each run's refusals in the failures queue of `store`;
    /// `None` when `settings` lack a section `etl run` needs.
    #[must_use]
    pub fn new(settings: &Settings, cdr: &CdrClient, store: Option<&Store>) -> Option<Self> {
        if crate::etl::job::missing_section(settings).is_some() {
            return None;
        }
        let console = if crate::etl::job::console_omocl(settings) {
            Some(store?.clone())
        } else {
            None
        };
        Some(Self {
            etl: settings.etl.clone()?,
            cdm: settings.cdm.clone()?,
            cdr: cdr.clone(),
            omocl: settings.omocl_directory.clone(),
            shipped: settings.shipped_omocl.clone(),
            console,
            failures: store.cloned(),
        })
    }
}

#[async_trait::async_trait]
impl Execute for Job {
    async fn execute(&self, options: &RunOptions, start: Start) -> Result<RunReport, JobError> {
        let set = crate::etl::job::omocl_read(
            self.omocl.as_deref(),
            &self.shipped,
            self.console.as_ref(),
        )
        .await?;
        let report =
            crate::etl::job::execute((&self.etl, &self.cdm, &self.cdr), set, options, start)
                .await?;
        crate::etl::job::queued(self.failures.as_ref(), report, Some(options)).await
    }

    async fn lost(&self, options: &RunOptions, run_id: &RunId, started: jiff::Timestamp) {
        crate::etl::job::lost((&self.etl, &self.cdm), (run_id, started), options).await;
    }
}

/// Why a run did not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StartError {
    /// A run goes on, on this replica or another.
    #[error("an ETL run goes on")]
    Busy,
    /// The run's lease could not be taken.
    #[error("taking the lease of the ETL run")]
    Lease(#[source] LeaseError),
    /// The run identifier could not be formed.
    #[error("forming the run identifier")]
    RunId(#[source] JobError),
    /// The run stopped before the run history showed it; the log holds why.
    #[error("the run history does not show the ETL run")]
    Unrecorded,
}

/// Starts the operator's ETL runs, one at a time.
#[derive(Debug)]
pub struct Launcher {
    /// The job a run executes.
    job: Arc<dyn Execute>,
    /// Whether a run goes on in this process.
    running: Arc<tokio::sync::watch::Sender<bool>>,
    /// The lease a run holds across replicas, with `[state]`.
    lease: Option<Lease>,
}

/// Clears the running flag when the run's task ends, however it ends.
struct Finished(Arc<tokio::sync::watch::Sender<bool>>);

impl Drop for Finished {
    fn drop(&mut self) {
        self.0.send_replace(false);
    }
}

impl Launcher {
    /// Returns the launcher of `job`, holding the run's lease in `store`
    /// when given.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError::Lane`] when the lane name is refused.
    pub fn new(job: Arc<dyn Execute>, store: Option<&Store>) -> Result<Self, LeaseError> {
        let lease = match store {
            Some(store) => Some(store.lease(Lane::new(LANE)?, LEASE_TTL)),
            None => None,
        };
        Ok(Self {
            job,
            running: Arc::new(tokio::sync::watch::Sender::new(false)),
            lease,
        })
    }

    /// Waits until no run this launcher started goes on.
    pub async fn idle(&self) {
        let mut running = self.running.subscribe();
        // NOTE: no specification governs this: our own design; the sender lives as long
        // as the launcher, so the wait ends only when the flag clears.
        let _cleared = running.wait_for(|running| !*running).await;
    }

    /// Starts a run under `options` and returns its id once the run history
    /// shows it; the run goes on in a task of its own.
    ///
    /// # Errors
    ///
    /// Returns [`StartError::Busy`] while a run goes on,
    /// [`StartError::Lease`] when the lease statement fails,
    /// [`StartError::RunId`] when the id cannot be formed and
    /// [`StartError::Unrecorded`] when the run history cannot show the run.
    pub async fn start(&self, options: RunOptions) -> Result<String, StartError> {
        let mut taken = false;
        self.running.send_if_modified(|running| {
            taken = !*running;
            *running = true;
            taken
        });
        if !taken {
            return Err(StartError::Busy);
        }
        let finished = Finished(Arc::clone(&self.running));
        let generation = match self.lease.as_ref() {
            Some(lease) => match lease.claim().await.map_err(StartError::Lease)? {
                Some(generation) => Some(generation),
                None => return Err(StartError::Busy),
            },
            None => None,
        };
        let run_id = match crate::etl::job::run_id() {
            Ok(run_id) => run_id,
            Err(error) => {
                if let (Some(lease), Some(generation)) = (self.lease.as_ref(), generation) {
                    released(lease, generation).await;
                }
                return Err(StartError::RunId(error));
            }
        };
        let id = run_id.as_str().to_owned();
        let job = Arc::clone(&self.job);
        let held = self.lease.clone().zip(generation);
        let (begun, shown) = tokio::sync::oneshot::channel();
        let start = Start {
            run_id: run_id.clone(),
            started: jiff::Timestamp::now(),
            begun: Some(begun),
        };
        let started = start.started;
        tokio::spawn(crate::connections::calls::LANE.scope("etl", async move {
            let _finished = finished;
            let outcome = match held.as_ref() {
                Some((lease, generation)) => {
                    tokio::select! {
                        outcome = job.execute(&options, start) => Some(outcome),
                        () = kept(lease, *generation) => None,
                    }
                }
                None => Some(job.execute(&options, start).await),
            };
            if outcome.is_none() {
                job.lost(&options, &run_id, started).await;
            }
            logged(run_id.as_str(), outcome);
            if let Some((lease, generation)) = held {
                released(&lease, generation).await;
            }
        }));
        // NOTE: no specification governs this: our own design; the task drops the sender when the
        // run ends unshown, and logs why, so the answer names the state alone.
        match shown.await {
            Ok(()) => Ok(id),
            Err(_dropped) => Err(StartError::Unrecorded),
        }
    }
}

/// Renews `lease` until another replica takes it or a renewal fails, and
/// then returns.
async fn kept(lease: &Lease, generation: Generation) {
    loop {
        tokio::time::sleep(lease.renew_every()).await;
        match lease.renew(generation).await {
            Ok(Renewed::Held) => {}
            Ok(Renewed::Lost) => {
                tracing::warn!(
                    lane = LANE,
                    "another replica took the ETL run's lease; the run stops"
                );
                return;
            }
            Err(error) => {
                tracing::error!(lane = LANE, reason = %crate::indicators::reason(&error), "the ETL run's lease could not be renewed; the run stops");
                return;
            }
        }
    }
}

/// Gives up `lease`, logging a failure.
async fn released(lease: &Lease, generation: Generation) {
    if let Err(error) = lease.release(generation).await {
        tracing::warn!(lane = LANE, reason = %crate::indicators::reason(&error), "the ETL run's lease could not be released; it runs out");
    }
}

/// Logs how the run `id` ended: its counts, the step that stopped it, or
/// the lease it lost (`None`).
fn logged(id: &str, outcome: Option<Result<RunReport, JobError>>) {
    match outcome {
        Some(Ok(report)) => tracing::info!(
            run = id,
            read = report.compositions.read,
            committed = report.compositions.committed,
            refused = report.compositions.refused,
            "the ETL run finished"
        ),
        Some(Err(error)) => tracing::error!(
            run = id,
            reason = %crate::indicators::reason(&error),
            "the ETL run stopped"
        ),
        None => tracing::warn!(run = id, "the ETL run stopped: its lease was lost"),
    }
}
