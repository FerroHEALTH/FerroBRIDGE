// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What becomes of a resource `etl fhir` refuses, behind the `FERROBRIDGE_E2E`
//! gate: it is in the failures queue and in the report by its own name, and a
//! later load that takes it resolves it. One Bundle is refused in part, one
//! whole.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are FHIR JSON written for the case"
)]

use std::error::Error;

use ferrobridge_operator_api::etl::RunKind;
use ferrobridge_operator_api::failures::State;
use ferrobridge_server::etl::fhir_omop::guide::Guide;
use ferrobridge_server::etl::fhir_omop::{input, run};
use ferrobridge_server::etl::history;
use ferrobridge_server::etl::mapper::CdmVocabulary;
use ferrobridge_server::etl::report::RunReport;
use ferrobridge_server::failures;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_testkit::containers;
use omop_cdm::vocabulary::ConceptResolver;
use omop_cdm::writer::input::RunId;
use serde_json::{Value, json};

use super::load::{Cdm, EXTRACTED, cdm, settings};
use super::values::Package;
use crate::structuremap::omop_guide::patched;

/// A synthetic family name, which no queue, report or log may hold.
const FAMILY: &str = "Synthetic-Familyname";

/// A synthetic Patient `id`, born on `birth`; without it the row of `PERSON`
/// lacks its `year_of_birth`, so the resource is refused.
fn patient(id: &str, birth: Option<&str>) -> Value {
    let mut patient = json!({"resourceType": "Patient", "id": id, "gender": "female",
                             "name": [{"family": FAMILY}]});
    if let Some(birth) = birth {
        patient["birthDate"] = json!(birth);
    }
    patient
}

/// A synthetic Condition with neither an id nor a subject.
fn condition() -> Value {
    json!({"resourceType": "Condition",
           "code": {"coding": [{"system": "http://snomed.info/sct", "code": "SYN-COND-1"}]}})
}

/// Loads a Bundle of `resources` from a file into `database` as the run `id`.
async fn load(
    database: &mut Cdm,
    id: &str,
    resources: Vec<Value>,
) -> Result<RunReport, Box<dyn Error>> {
    let entries: Vec<Value> = resources
        .into_iter()
        .map(|resource| json!({"resource": resource}))
        .collect();
    let scratch = tempfile::tempdir()?;
    let file = scratch.path().join("bundle.json");
    let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": entries});
    std::fs::write(&file, bundle.to_string())?;
    let guide = Guide::load(&patched(scratch.path())?)?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    Ok(run(
        &input::read(&file)?,
        &guide,
        (&concepts, &Package::load()?),
        (&settings()?, EXTRACTED),
        &mut database.writer,
        &RunId::new(id)?,
    )
    .await?)
}

/// The names of the resources `report` refused.
fn refused(report: &RunReport) -> Vec<&str> {
    report
        .refusals
        .iter()
        .filter_map(|refusal| refusal.resource.as_deref())
        .collect()
}

/// The records and reason codes of the open failures of `queue`, sorted.
async fn open(queue: &Queue) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let page = queue
        .page(&Filter {
            states: vec![State::NeedsMappingChange],
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let shown = serde_json::to_string(&page)?;
    assert!(!shown.contains(FAMILY), "{shown}");
    let mut open: Vec<_> = page
        .failures
        .into_iter()
        .map(|failure| (failure.record, failure.reason_code))
        .collect();
    open.sort();
    Ok(open)
}

#[tokio::test]
async fn a_refused_resource_is_in_the_queue_and_the_report_by_its_own_name()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let logs = crate::support::Logs::default();
    let _capture = tracing::subscriber::set_default(crate::support::subscriber(
        ferrohealth_telemetry::section::Rendering::Json,
        "info",
        false,
        logs.clone(),
    ));
    let mut database = cdm().await?;
    let state = containers::postgres().await?;
    let (store, _term) = crate::change_feed::led(state.url()).await?;
    let queue = Queue::new(store.pool().clone());
    let record = |name: &str| (format!("clinic-a {name}"), String::from("resource-refused"));

    // Refused in part: the second has no birth date, the third neither id nor subject.
    let part = vec![
        patient("p-1", Some("1970-03-14")),
        patient("p-2", None),
        condition(),
    ];
    let report = load(&mut database, "run-part", part).await?;
    let nameless = "Condition at place 3 of the input";
    assert_eq!(vec!["Patient/p-2", nameless], refused(&report), "{report}");
    let resources = report.resources.as_ref().ok_or("the resources")?;
    assert_eq!(
        (3, 1, 2),
        (resources.read, resources.written, resources.refused)
    );
    assert_eq!(Some(&1), resources.refused_by_type.get("Patient"));
    failures::loaded(store.pool(), &report).await?;
    assert_eq!(
        vec![record(nameless), record("Patient/p-2")],
        open(&queue).await?
    );
    let at = jiff::Timestamp::now();
    let document = history::document(&report, RunKind::Fhir, at, at);
    assert!(
        ferrobridge_server::etl::Retry::of(&document)
            .compositions
            .is_empty(),
        "no run over the CDR reads a file again"
    );

    // Refused whole.
    let whole = vec![patient("p-3", None), condition()];
    let report = load(&mut database, "run-whole", whole).await?;
    let resources = report.resources.as_ref().ok_or("the resources")?;
    assert_eq!(
        (2, 0, 2),
        (resources.read, resources.written, resources.refused)
    );
    assert_eq!(
        "ferrobridge: run run-whole finished; resources: 2 read, 2 refused; refusals in the report: 2",
        report.closing()
    );
    failures::loaded(store.pool(), &report).await?;
    assert_eq!(
        4,
        open(&queue).await?.len(),
        "nothing of the first load is lost"
    );

    // A later load takes the second and was not given the others.
    let corrected = vec![patient("p-2", Some("1970-03-14"))];
    let report = load(&mut database, "run-corrected", corrected).await?;
    failures::loaded(store.pool(), &report).await?;
    let left = open(&queue).await?;
    assert!(!left.contains(&record("Patient/p-2")), "{left:?}");
    assert_eq!(3, left.len(), "{left:?}");

    let shown = format!("{report}{}", serde_json::to_string(&report)?);
    assert!(!shown.contains(FAMILY), "{shown}");
    let logged = logs.text();
    for text in [FAMILY, "Patient/p-", "\"p-"] {
        assert!(!logged.contains(text), "{text} in {logged}");
    }
    database.pool.pool().close().await;
    Ok(())
}
