// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `POST /operator/etl/runs`, `POST /operator/etl/runs/{run_id}/retry` and
//! `GET /operator/etl/runs/{run_id}/report`: Run now starts one run at a
//! time, a retry maps exactly a run's refused compositions again, and the
//! report downloads as a file.

use std::collections::BTreeSet;
use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::etl::{RunKind, Started};
use ferrobridge_server::etl::RunOptions;
use ferrobridge_server::etl::history::{self, Store};
use ferrobridge_server::etl::job::{JobError, Start};
use ferrobridge_server::etl::launch::{Execute, Launcher};
use ferrobridge_server::etl::report::{RefusalEntry, RunReport};
use ferrobridge_testkit::containers;
use http::StatusCode;
use omop_cdm::ddl::SchemaName;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::input::{PersonPolicy, RunId};
use tokio::sync::{Mutex, mpsc, oneshot};

use super::{Case, OPERATOR, bytes};

/// A job that hands the options of each run to the test and finishes when
/// the test releases it.
#[derive(Debug)]
struct Held {
    /// Where each run's options and its release go.
    runs: mpsc::UnboundedSender<(RunOptions, oneshot::Sender<()>)>,
}

#[async_trait::async_trait]
impl Execute for Held {
    async fn execute(&self, options: &RunOptions, start: Start) -> Result<RunReport, JobError> {
        if let Some(begun) = start.begun {
            let _shown = begun.send(());
        }
        let (release, released) = oneshot::channel();
        // NOTE: no specification governs this: our own design; a test that dropped its
        // receiver lets the run finish at once.
        let _sent = self.runs.send((options.clone(), release));
        let _released = released.await;
        Ok(RunReport::new(start.run_id.as_str()))
    }

    async fn lost(&self, _options: &RunOptions, _run_id: &RunId, _started: jiff::Timestamp) {}
}

/// A job whose run stops before the run history shows it.
#[derive(Debug)]
struct Unshown;

#[async_trait::async_trait]
impl Execute for Unshown {
    async fn execute(&self, _options: &RunOptions, _start: Start) -> Result<RunReport, JobError> {
        Err(JobError::Missing("a [cdm] section"))
    }

    async fn lost(&self, _options: &RunOptions, _run_id: &RunId, _started: jiff::Timestamp) {}
}

/// Where a held job hands each run's options and its release.
type Runs = Mutex<mpsc::UnboundedReceiver<(RunOptions, oneshot::Sender<()>)>>;

/// Returns a launcher over a held job and the receiver of its runs.
fn held() -> Result<(Arc<Launcher>, Runs), Box<dyn Error>> {
    let (runs, received) = mpsc::unbounded_channel();
    let launcher = Launcher::new(Arc::new(Held { runs }), None)?;
    Ok((Arc::new(launcher), Mutex::new(received)))
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's wire assertions are JSON"
)]
async fn run_now_starts_one_run_and_refuses_a_second_while_it_goes_on() -> Result<(), Box<dyn Error>>
{
    let (launcher, received) = held()?;
    let case = Case::launching(None, Arc::clone(&launcher)).await?;

    let response = case.post("/operator/etl/runs", OPERATOR).await?;
    assert_eq!(StatusCode::ACCEPTED, response.status());
    let started: Started = serde_json::from_slice(&bytes(response).await?)?;
    assert!(!started.id.is_empty(), "the started run names its id");
    assert_eq!(None, started.retries);
    let (options, release) = received
        .lock()
        .await
        .recv()
        .await
        .ok_or("the run reached the job")?;
    assert_eq!(RunOptions::default(), options, "Run now runs the whole job");

    let response = case.post("/operator/etl/runs", OPERATOR).await?;
    assert_eq!(StatusCode::CONFLICT, response.status());
    let problem: serde_json::Value = serde_json::from_slice(&bytes(response).await?)?;
    assert_eq!(
        Some("https://ferrobridge.eu/docs/operate/problems.html#run-in-progress"),
        problem["type"].as_str()
    );

    release
        .send(())
        .map_err(|()| "the run waits for its release")?;
    launcher.idle().await;
    let response = case.post("/operator/etl/runs", OPERATOR).await?;
    assert_eq!(
        StatusCode::ACCEPTED,
        response.status(),
        "a finished run frees the launcher"
    );
    Ok(())
}

#[tokio::test]
async fn a_run_the_history_cannot_show_is_refused_and_no_run_goes_on() -> Result<(), Box<dyn Error>>
{
    let launcher = Arc::new(Launcher::new(Arc::new(Unshown), None)?);
    let case = Case::launching(None, Arc::clone(&launcher)).await?;
    for _attempt in 0..2 {
        let response = case.post("/operator/etl/runs", OPERATOR).await?;
        assert_eq!(StatusCode::SERVICE_UNAVAILABLE, response.status());
        let body = String::from_utf8(bytes(response).await?)?;
        assert!(body.contains("ferrobridge cdm init"), "{body}");
        launcher.idle().await;
    }
    Ok(())
}

#[tokio::test]
async fn a_bridge_that_cannot_run_the_etl_answers_not_found() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    for path in [
        "/operator/etl/runs",
        "/operator/etl/runs/0b6c5a3e-1d3f-4c7e-9a43-000000000001/retry",
    ] {
        let response = case.post(path, OPERATOR).await?;
        assert_eq!(StatusCode::NOT_FOUND, response.status(), "{path}");
    }
    let response = case
        .get(
            "/operator/etl/runs/0b6c5a3e-1d3f-4c7e-9a43-000000000001/report",
            Some(OPERATOR),
        )
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, response.status());
    Ok(())
}

#[tokio::test]
async fn starting_a_run_needs_the_operator_scope() -> Result<(), Box<dyn Error>> {
    let (launcher, _received) = held()?;
    let case = Case::launching(None, launcher).await?;
    let response = case
        .post("/operator/etl/runs", "system/*.cruds openid")
        .await?;
    assert_eq!(StatusCode::FORBIDDEN, response.status());
    Ok(())
}

/// A refusal of `composition`, or of a row that named none.
fn refusal(composition: Option<&str>) -> RefusalEntry {
    RefusalEntry {
        composition: composition.map(str::to_owned),
        resource: None,
        version: None,
        mapping: None,
        table: None,
        column: None,
        element: None,
        reason: String::from("the mapping refused the composition"),
    }
}

#[tokio::test]
async fn a_retry_maps_exactly_the_refused_compositions_again() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let mut writer = CdmWriter::connect(
        postgres.url(),
        SchemaName::new("cdm")?,
        SchemaName::new("ferrobridge")?,
        PersonPolicy::CreateOnFirstSight,
    )
    .await?
    .in_time_zone("UTC");
    writer.init().await?;
    let mut refused = RunReport::new("0b6c5a3e-1d3f-4c7e-9a43-000000000011");
    refused.refusals = vec![
        refusal(Some("8849182c-82ad-4088-a07f-48ead4180515")),
        refusal(Some("8849182c-82ad-4088-a07f-48ead4180515")),
        refusal(Some("5a11c9de-6b0e-4c2f-9d3a-2f6e8b1c0a77")),
        refusal(None),
    ];
    let clean = RunReport::new("0b6c5a3e-1d3f-4c7e-9a43-000000000012");
    for report in [&refused, &clean] {
        let run = history::document(
            report,
            RunKind::Compositions,
            "2026-11-03T09:00:00Z".parse()?,
            "2026-11-03T09:01:30Z".parse()?,
        );
        history::record(&writer, &run).await?;
    }
    let (launcher, received) = held()?;
    let case = Case::launching(
        Some(Arc::new(Store::new(&super::etl_runs::cdm(
            postgres.url(),
        )?)?)),
        launcher,
    )
    .await?;

    let response = case
        .post(
            "/operator/etl/runs/0b6c5a3e-1d3f-4c7e-9a43-000000000011/retry",
            OPERATOR,
        )
        .await?;
    assert_eq!(StatusCode::ACCEPTED, response.status());
    let started: Started = serde_json::from_slice(&bytes(response).await?)?;
    assert_eq!(Some(refused.run_id.as_str()), started.retries.as_deref());
    let (options, release) = received
        .lock()
        .await
        .recv()
        .await
        .ok_or("the retry reached the job")?;
    let retry = options.retry.ok_or("the run is a retry")?;
    assert_eq!(refused.run_id, retry.of);
    assert_eq!(
        BTreeSet::from([
            String::from("5a11c9de-6b0e-4c2f-9d3a-2f6e8b1c0a77"),
            String::from("8849182c-82ad-4088-a07f-48ead4180515"),
        ]),
        retry.compositions,
        "each refused composition once, and no row that named none"
    );
    drop(release);

    let response = case
        .post(
            "/operator/etl/runs/0b6c5a3e-1d3f-4c7e-9a43-000000000012/retry",
            OPERATOR,
        )
        .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, response.status());

    let response = case
        .get(
            "/operator/etl/runs/0b6c5a3e-1d3f-4c7e-9a43-000000000011/report",
            Some(OPERATOR),
        )
        .await?;
    assert_eq!(StatusCode::OK, response.status());
    assert_eq!(
        Some("attachment; filename=\"ferrobridge-run-0b6c5a3e-1d3f-4c7e-9a43-000000000011.json\""),
        response
            .headers()
            .get(http::header::CONTENT_DISPOSITION)
            .and_then(|value| value.to_str().ok())
    );
    Ok(())
}
