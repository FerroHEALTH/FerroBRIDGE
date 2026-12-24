// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/etl/runs` and `GET /operator/etl/runs/{run_id}`: the OMOP
//! ETL runs the bridge schema keeps, `404` without a `[cdm]`, and the
//! `run-history-unavailable` problem while the CDM database does not answer.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::etl::{Progress, Run, RunKind, RunVersions, Runs, Stop, SweepMode};
use ferrobridge_server::config::Process;
use ferrobridge_server::etl::history::{self, Store};
use ferrobridge_server::etl::report::{RefusalEntry, RunReport};
use ferrobridge_testkit::containers;
use http::StatusCode;
use omop_cdm::ddl::SchemaName;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::input::{PersonPolicy, RunId};

use super::{Case, OPERATOR, bytes};

/// Returns the `[cdm]` settings over the database at `url`.
pub(super) fn cdm(url: &str) -> Result<ferrobridge_server::config::CdmSettings, Box<dyn Error>> {
    let settings = ferrobridge_server::config::Config::from_sources(
        Some(&format!("[cdm]\nurl = \"{url}\"\n")),
        &BTreeMap::new(),
    )?
    .resolve(Process::Server)?;
    Ok(settings.cdm.ok_or("the [cdm] section resolves")?)
}

/// A synthetic report: three compositions read, one refused.
fn report(run_id: &str) -> RunReport {
    let mut report = RunReport::new(run_id);
    report.compositions.read = 3;
    report.compositions.committed = 2;
    report.compositions.refused = 1;
    report.rows.insert(String::from("measurement"), 4);
    report.refusals.push(RefusalEntry {
        composition: Some(String::from("8849182c-82ad-4088-a07f-48ead4180515")),
        resource: None,
        version: None,
        mapping: None,
        table: None,
        column: None,
        element: None,
        reason: String::from("the composition names no template"),
    });
    report
        .deletions
        .removed
        .push(String::from("7d44b88c-4199-4bad-97dc-d78268e01398"));
    report
}

#[test]
fn a_report_becomes_its_run_document_and_summary() -> Result<(), Box<dyn Error>> {
    let run = history::document(
        &report("0b6c5a3e-1d3f-4c7e-9a43-000000000001"),
        RunKind::Compositions,
        "2026-11-03T09:00:00Z".parse()?,
        "2026-11-03T09:01:30Z".parse()?,
    );
    assert_eq!("2026-11-03T09:00:00Z", run.started);
    assert_eq!(Some("2026-11-03T09:01:30Z"), run.course.finished.as_deref());
    assert_eq!(Progress::Finished, run.course.progress);
    assert_eq!(1, run.compositions.refused);
    assert_eq!(
        Some("the composition names no template"),
        run.refusals.first().map(|refusal| refusal.reason.as_str())
    );
    let summary = history::summary(&run);
    assert_eq!((4, 1, 1), (summary.rows, summary.refusals, summary.removed));
    Ok(())
}

#[test]
fn a_run_names_what_it_was_made_with() -> Result<(), Box<dyn Error>> {
    let versions = RunVersions {
        software: String::from("0.0.44"),
        cdm: String::from("5.4"),
        vocabulary: Some(String::from("v5.0 synthetic-1")),
        guide: Some(String::from("hl7.fhir.uv.omop 2.0.0")),
    };
    let mut report = report("0b6c5a3e-1d3f-4c7e-9a43-000000000003");
    report.started = Some(String::from("2026-11-03T09:00:00Z"));
    report.versions = Some(versions.clone());
    let printed = report.to_string();
    for line in [
        "started: 2026-11-03T09:00:00Z\n",
        "versions: FerroBRIDGE 0.0.44, OMOP CDM 5.4, OHDSI vocabulary v5.0 synthetic-1, guide hl7.fhir.uv.omop 2.0.0\n",
    ] {
        assert!(printed.contains(line), "{printed}");
    }
    let run = history::document(
        &report,
        RunKind::Fhir,
        "2026-11-03T09:00:00Z".parse()?,
        "2026-11-03T09:01:30Z".parse()?,
    );
    assert_eq!(Some(versions), run.versions);
    Ok(())
}

#[test]
fn the_run_document_carries_the_sweep_mode_and_the_unqueried_compositions()
-> Result<(), Box<dyn Error>> {
    let mut report = report("0b6c5a3e-1d3f-4c7e-9a43-000000000002");
    report.deletions.mode = SweepMode::SkippedIncremental;
    report
        .deletions
        .extant_unqueried
        .push(String::from("5a11c9de-6b0e-4c2f-9d3a-2f6e8b1c0a77"));
    let run = history::document(
        &report,
        RunKind::Compositions,
        "2026-11-03T09:00:00Z".parse()?,
        "2026-11-03T09:01:30Z".parse()?,
    );
    assert_eq!(SweepMode::SkippedIncremental, run.deletions.mode);
    assert_eq!(
        vec![String::from("5a11c9de-6b0e-4c2f-9d3a-2f6e8b1c0a77")],
        run.deletions.extant_unqueried
    );
    Ok(())
}

#[tokio::test]
async fn a_bridge_with_no_cdm_answers_not_found() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    for path in [
        "/operator/etl/runs",
        "/operator/etl/runs/0b6c5a3e-1d3f-4c7e-9a43-000000000001",
    ] {
        let response = case.get(path, Some(OPERATOR)).await?;
        assert_eq!(StatusCode::NOT_FOUND, response.status(), "{path}");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_cdm_database_that_does_not_answer_is_a_problem() -> Result<(), Box<dyn Error>> {
    let closed = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    let store = Store::new(&cdm(&format!(
        "postgres://ferrobridge@127.0.0.1:{closed}/ferrobridge?sslmode=disable"
    ))?)?;
    let case = Case::keeping(Arc::new(store)).await?;
    let response = case.get("/operator/etl/runs", Some(OPERATOR)).await?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, response.status());
    let problem: serde_json::Value = serde_json::from_slice(&bytes(response).await?)?;
    assert_eq!(
        Some("https://ferrobridge.eu/docs/operate/problems.html#run-history-unavailable"),
        problem["type"].as_str()
    );
    let response = case
        .get("/operator/etl/runs/no%20such%20run", Some(OPERATOR))
        .await?;
    assert_eq!(
        StatusCode::NOT_FOUND,
        response.status(),
        "an id that is no run id never reaches the database"
    );
    Ok(())
}

#[tokio::test]
async fn a_recorded_run_is_listed_and_read_back_whole() -> Result<(), Box<dyn Error>> {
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
    let older = history::document(
        &report("0b6c5a3e-1d3f-4c7e-9a43-000000000001"),
        RunKind::Compositions,
        "2026-11-03T09:00:00Z".parse()?,
        "2026-11-03T09:01:30Z".parse()?,
    );
    let newer = history::document(
        &RunReport::new("0b6c5a3e-1d3f-4c7e-9a43-000000000002"),
        RunKind::Fhir,
        "2026-11-03T10:00:00Z".parse()?,
        "2026-11-03T10:00:05Z".parse()?,
    );
    history::record(&writer, &older).await?;
    history::record(&writer, &newer).await?;
    let case = Case::keeping(Arc::new(Store::new(&cdm(postgres.url())?)?)).await?;

    let response = case.get("/operator/etl/runs", Some(OPERATOR)).await?;
    assert_eq!(StatusCode::OK, response.status());
    let runs: Runs = serde_json::from_slice(&bytes(response).await?)?;
    let ids: Vec<&str> = runs.runs.iter().map(|run| run.id.as_str()).collect();
    assert_eq!(
        vec![newer.id.as_str(), older.id.as_str()],
        ids,
        "newest first"
    );

    assert_eq!(2, runs.total);

    let response = case
        .get(&format!("/operator/etl/runs/{}", older.id), Some(OPERATOR))
        .await?;
    assert_eq!(StatusCode::OK, response.status());
    let read: Run = serde_json::from_slice(&bytes(response).await?)?;
    assert_eq!(older, read);

    let response = case
        .get(
            "/operator/etl/runs/0b6c5a3e-0000-0000-0000-000000000000",
            Some(OPERATOR),
        )
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, response.status());
    Ok(())
}

/// Reads the page of runs at `uri`.
async fn page(case: &Case, uri: &str) -> Result<Runs, Box<dyn Error>> {
    let response = case.get(uri, Some(OPERATOR)).await?;
    assert_eq!(StatusCode::OK, response.status(), "{uri}");
    Ok(serde_json::from_slice(&bytes(response).await?)?)
}

#[tokio::test]
async fn a_run_past_the_first_page_is_reached_and_filtered_with_the_true_total()
-> Result<(), Box<dyn Error>> {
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
    .await?;
    writer.init().await?;
    let first: jiff::Timestamp = "2026-11-03T09:00:00Z".parse()?;
    let run = |index: u16| format!("0b6c5a3e-1d3f-4c7e-9a43-{index:012}");
    // The oldest run is the only one of FHIR resources and the only one that refused a record.
    history::record(
        &writer,
        &history::document(&report(&run(0)), RunKind::Fhir, first, first),
    )
    .await?;
    for index in 1..=history::LISTED {
        let at = first + jiff::SignedDuration::from_mins(i64::from(index));
        let empty = RunReport::new(run(index));
        history::record(
            &writer,
            &history::document(&empty, RunKind::Compositions, at, at),
        )
        .await?;
    }
    let every = u64::from(history::LISTED) + 1;
    let case = Case::keeping(Arc::new(Store::new(&cdm(postgres.url())?)?)).await?;

    let newest = page(&case, "/operator/etl/runs").await?;
    assert_eq!(
        (usize::from(history::LISTED), every),
        (newest.runs.len(), newest.total)
    );
    for uri in [
        format!("/operator/etl/runs?offset={}", history::LISTED),
        String::from("/operator/etl/runs?kind=fhir"),
        String::from("/operator/etl/runs?state=refusals&limit=1"),
    ] {
        let oldest = page(&case, &uri).await?;
        let ids: Vec<&str> = oldest.runs.iter().map(|run| run.id.as_str()).collect();
        assert_eq!(vec![run(0).as_str()], ids, "{uri}");
    }
    assert_eq!(1, page(&case, "/operator/etl/runs?kind=fhir").await?.total);
    let finished = page(&case, "/operator/etl/runs?state=finished&offset=49").await?;
    assert_eq!(
        (1, u64::from(history::LISTED)),
        (finished.runs.len(), finished.total)
    );
    let none = page(&case, "/operator/etl/runs?kind=fhir&state=finished").await?;
    assert_eq!((0, 0), (none.runs.len(), none.total));
    let past = page(&case, "/operator/etl/runs?offset=99").await?;
    assert_eq!((0, every), (past.runs.len(), past.total), "past the end");
    let unknown = case
        .get("/operator/etl/runs?state=lost", Some(OPERATOR))
        .await?;
    assert_eq!(StatusCode::BAD_REQUEST, unknown.status());
    Ok(())
}

#[tokio::test]
async fn a_run_is_shown_from_its_start_and_however_it_ended() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let connect = || async {
        CdmWriter::connect(
            postgres.url(),
            SchemaName::new("cdm")?,
            SchemaName::new("ferrobridge")?,
            PersonPolicy::CreateOnFirstSight,
        )
        .await
        .map_err(Box::<dyn Error>::from)
    };
    let mut writer = connect().await?;
    writer.init().await?;
    let since = "2026-11-03T09:00:00Z".parse()?;
    let start = async |writer: &CdmWriter, id: &str| -> Result<Run, Box<dyn Error>> {
        let run_id = RunId::new(id.to_owned())?;
        writer.hold_run(&run_id).await?;
        let run = history::begun(&run_id, RunKind::Compositions, since, None);
        history::record(writer, &run).await?;
        Ok(run)
    };
    let (going, broken) = (
        "0b6c5a3e-1d3f-4c7e-9a43-000000000021",
        "0b6c5a3e-1d3f-4c7e-9a43-000000000022",
    );
    start(&writer, going).await?;
    let other = connect().await?;
    let open = start(&other, broken).await?;
    let ended = "2026-11-03T09:01:30Z".parse()?;
    history::record(&other, &history::broken(open, Stop::Cdr, ended)).await?;

    let case = Case::keeping(Arc::new(Store::new(&cdm(postgres.url())?)?)).await?;
    let one = async |uri: &str| -> Result<(String, Progress, Option<Stop>), Box<dyn Error>> {
        let page = page(&case, uri).await?;
        assert_eq!(1, page.total, "{uri}");
        let run = page.runs.into_iter().next().ok_or("one run")?;
        Ok((run.id, run.course.progress, run.course.stopped))
    };
    assert_eq!(
        (going.to_owned(), Progress::Running, None),
        one("/operator/etl/runs?state=running").await?
    );
    assert_eq!(
        (broken.to_owned(), Progress::BrokenOff, Some(Stop::Cdr)),
        one("/operator/etl/runs?state=broken_off").await?
    );
    assert_eq!(
        0,
        page(&case, "/operator/etl/runs?state=finished")
            .await?
            .total
    );

    // The connection of a process that died closes with it; the server notices on its own.
    drop(writer);
    let gone = async {
        while page(&case, "/operator/etl/runs?state=never_ended")
            .await?
            .total
            == 0
        {
            tokio::task::yield_now().await;
        }
        Ok::<_, Box<dyn Error>>(())
    };
    tokio::time::timeout(std::time::Duration::from_secs(60), gone).await??;
    assert_eq!(
        (going.to_owned(), Progress::NeverEnded, None),
        one("/operator/etl/runs?state=never_ended").await?
    );
    Ok(())
}
