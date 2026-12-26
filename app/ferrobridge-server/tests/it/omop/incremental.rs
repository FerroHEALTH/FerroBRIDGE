// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The incremental OMOP load over the reference CDR and a CDM v5.4
//! PostgreSQL, behind the `FERROBRIDGE_E2E` gate.
//!
//! The round trip's three laboratory compositions are committed over
//! ITS-REST 1.1.0, and the incremental load is handed one change-feed event
//! per composition, then settles the pass. A batch `etl run` after it leaves
//! the CDM database as the load wrote it. The second composition is then
//! deleted with `composition_delete` (openEHR RM Common 1.1.0 §6.2.5); its
//! event retracts the composition's rows, and a batch run after that changes
//! nothing again.

use std::error::Error;

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::change_feed::follow::Consumer;
use ferrobridge_server::change_feed::{ChangedVersion, Domain, Event, Position, Seq};
use ferrobridge_server::config::Process;
use ferrobridge_server::etl::incremental::Incremental;
use ferrobridge_testkit::containers;
use ferrobridge_testkit::fixtures::LABORATORY_REPORT_OPT;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::ehr::client::CompositionDeleteOutcome;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;

use super::support::{
    LABORATORIES, build_cdm, canonical, configuration, copy_mappings, create, create_ehr, etl_run,
    rows, update, upload_template,
};

/// Returns the event of the commit of `version` in `ehr`, at `seq`, with
/// the audit change type `change_type`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn event(
    seq: u64,
    ehr: &EhrId,
    version: &ObjectVersionId,
    change_type: &str,
) -> Result<Event, Box<dyn Error>> {
    Ok(Event {
        position: Position::Outbox {
            domain: Domain::Clinical,
            seq: Seq::new(seq),
        },
        erasure: false,
        contribution_id: None,
        ehr_id: Some(ehr.clone()),
        committed_at: None,
        versions: vec![ChangedVersion {
            vo_id: Some(version.versioned_object_id().value().parse()?),
            kind: String::from("COMPOSITION"),
            sys_version: None,
            version_tree_id: None,
            change_type: change_type.to_owned(),
            template_id: None,
        }],
        envelope: serde_json::Map::new(),
    })
}

/// Returns the number of `cdm.measurement` rows.
async fn measurements(postgres: &containers::Postgres) -> Result<String, Box<dyn Error>> {
    let answered = rows(postgres, "SELECT count(*) FROM cdm.measurement").await?;
    Ok(answered
        .first()
        .and_then(|row| row.first())
        .ok_or("one cell")?
        .clone())
}

#[tokio::test]
async fn a_batch_run_after_the_incremental_load_leaves_the_cdm_as_it_was()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let postgres = containers::postgres().await?;
    build_cdm(&postgres).await?;
    upload_template(&cdr).await?;
    let client = CdrClient::new(&CdrConfig::new(format!("{}/", cdr.base_url()).parse()?))?;
    let ehrs = [create_ehr(&client).await?, create_ehr(&client).await?];
    let index = WebTemplateIndex::build(&TemplateSource::opt14(LABORATORY_REPORT_OPT)?)?;
    let mut committed = Vec::new();
    for laboratory in &LABORATORIES {
        let ehr = ehrs.get(laboratory.ehr).ok_or("an EHR")?;
        let version = create(&client, ehr, &canonical(&index, laboratory)?).await?;
        committed.push((ehr.clone(), version));
    }
    let scratch = tempfile::tempdir()?;
    let mappings = tempfile::tempdir()?;
    copy_mappings(mappings.path())?;
    let config = configuration(scratch.path(), &cdr, &postgres, mappings.path())?;
    let settings = ferrobridge_server::config::Config::from_loaded(
        ferrobridge_server::config::Config::load(Some(&config), &[])?,
    )
    .resolve(Process::Server)?;
    let traffic = std::sync::Arc::new(ferrobridge_server::traffic::Traffic::new(
        jiff::tz::TimeZone::UTC,
    ));
    let load = Incremental::start(&settings, None, client.clone())
        .await?
        .with_traffic(std::sync::Arc::clone(&traffic));

    let mut seq = 0;
    for (ehr, version) in &committed {
        seq += 1;
        load.process(&event(seq, ehr, version, "249")?).await?;
    }
    load.settle().await?;
    assert_eq!("6", measurements(&postgres).await?);
    assert_eq!(
        (3, 0, 0),
        crate::support::lane_today(
            &traffic,
            ferrobridge_operator_api::overview::TrafficLane::Omop
        ),
        "each committed composition counts as mapped"
    );
    let incremental = crate::etl::dump(&postgres).await?;
    let batch = etl_run(&config).await?;
    assert_eq!(
        3, batch.compositions.committed,
        "the batch run commits every composition"
    );
    assert_eq!(
        incremental,
        crate::etl::dump(&postgres).await?,
        "a batch run after the incremental load writes the same rows"
    );

    let (doomed_ehr, doomed) = committed.get(1).ok_or("the second composition")?;
    match client.delete_composition(doomed_ehr, doomed).await?.outcome {
        CompositionDeleteOutcome::NoContent { .. } => {}
        other => return Err(format!("the CDR refused the delete: {other:?}").into()),
    }
    load.process(&event(seq + 1, doomed_ehr, doomed, "523")?)
        .await?;
    load.settle().await?;
    assert_eq!("4", measurements(&postgres).await?, "the deletion retracts");
    assert_eq!(0, crate::etl::orphans(&postgres).await?);
    let retracted = crate::etl::dump_without_derived_ids(&postgres).await?;
    let after = etl_run(&config).await?;
    assert_eq!(
        2, after.compositions.committed,
        "the batch run commits the compositions that stand"
    );
    assert_eq!(
        0,
        after.deletions.removed.len(),
        "the batch run finds no deletion the incremental load left"
    );
    assert_eq!(
        retracted,
        crate::etl::dump_without_derived_ids(&postgres).await?,
        "a batch run after the retraction writes the same rows, derived ids aside"
    );
    Ok(())
}

/// Returns the derived and visit rows of the person of `ehr`, ids included,
/// each table's rows in id order.
async fn person_rows(
    postgres: &containers::Postgres,
    ehr: &EhrId,
) -> Result<Vec<Vec<String>>, Box<dyn Error>> {
    let person = format!(
        "(SELECT person_id FROM ferrobridge.person_map WHERE ehr_id = '{}')",
        ehr.as_str()
    );
    let mut all = Vec::new();
    for table in [
        "observation_period",
        "condition_era",
        "drug_era",
        "visit_occurrence",
    ] {
        all.extend(
            rows(
                postgres,
                &format!("SELECT * FROM cdm.{table} WHERE person_id = {person} ORDER BY 1"),
            )
            .await?,
        );
    }
    Ok(all)
}

#[tokio::test]
async fn a_one_composition_pass_derives_again_only_for_its_person() -> Result<(), Box<dyn Error>> {
    // No specification governs this: our own design; a pass derives the derived
    // tables and reads the visits again only for the persons and EHRs it touched.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let postgres = containers::postgres().await?;
    build_cdm(&postgres).await?;
    upload_template(&cdr).await?;
    let client = CdrClient::new(&CdrConfig::new(format!("{}/", cdr.base_url()).parse()?))?;
    let ehrs = [create_ehr(&client).await?, create_ehr(&client).await?];
    let index = WebTemplateIndex::build(&TemplateSource::opt14(LABORATORY_REPORT_OPT)?)?;
    let [first, second, third] = LABORATORIES;
    let (ehr_a, ehr_b) = (ehrs.first().ok_or("an EHR")?, ehrs.get(1).ok_or("an EHR")?);
    let lab_1 = create(&client, ehr_a, &canonical(&index, &first)?).await?;
    let lab_3 = create(&client, ehr_b, &canonical(&index, &third)?).await?;
    let scratch = tempfile::tempdir()?;
    let mappings = tempfile::tempdir()?;
    copy_mappings(mappings.path())?;
    let config = configuration(scratch.path(), &cdr, &postgres, mappings.path())?;
    let settings = ferrobridge_server::config::Config::from_loaded(
        ferrobridge_server::config::Config::load(Some(&config), &[])?,
    )
    .resolve(Process::Server)?;
    let load = Incremental::start(&settings, None, client.clone()).await?;
    load.process(&event(1, ehr_a, &lab_1, "249")?).await?;
    load.process(&event(2, ehr_b, &lab_3, "249")?).await?;
    load.settle().await?;
    let untouched = person_rows(&postgres, ehr_b).await?;
    let before = person_rows(&postgres, ehr_a).await?;
    assert!(
        !untouched.is_empty() && !before.is_empty(),
        "both persons derived"
    );

    let lab_2 = create(&client, ehr_a, &canonical(&index, &second)?).await?;
    load.process(&event(3, ehr_a, &lab_2, "249")?).await?;
    load.settle().await?;
    assert_eq!(
        untouched,
        person_rows(&postgres, ehr_b).await?,
        "the untouched person's derived and visit rows stay byte for byte"
    );
    let period = rows(
        &postgres,
        &format!(
            "SELECT observation_period_end_date::text FROM cdm.observation_period
             WHERE person_id = (SELECT person_id FROM ferrobridge.person_map WHERE ehr_id = '{}')",
            ehr_a.as_str()
        ),
    )
    .await?;
    assert_eq!(
        vec![vec![String::from("2026-09-21")]],
        period,
        "the touched person's period reaches its new composition"
    );
    assert_ne!(before, person_rows(&postgres, ehr_a).await?);

    let quiet = crate::etl::dump(&postgres).await?;
    let nobody = create_ehr(&client).await?;
    load.process(&event(4, &nobody, &lab_2, "249")?).await?;
    load.settle().await?;
    assert_eq!(
        quiet,
        crate::etl::dump(&postgres).await?,
        "a pass that touches no person derives nothing"
    );
    Ok(())
}

#[tokio::test]
async fn an_older_version_that_arrives_last_leaves_the_newer_one_in_the_cdm()
-> Result<(), Box<dyn Error>> {
    // No specification governs the feed: our own design. The load reads the latest version
    // whatever the event names, so the order the events arrive in changes nothing.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let postgres = containers::postgres().await?;
    build_cdm(&postgres).await?;
    upload_template(&cdr).await?;
    let client = CdrClient::new(&CdrConfig::new(format!("{}/", cdr.base_url()).parse()?))?;
    let ehr = create_ehr(&client).await?;
    let index = WebTemplateIndex::build(&TemplateSource::opt14(LABORATORY_REPORT_OPT)?)?;
    let [mut laboratory, _, _] = LABORATORIES;
    let older = create(&client, &ehr, &canonical(&index, &laboratory)?).await?;
    if let Some(analyte) = laboratory.analytes.first_mut() {
        analyte.magnitude = 5.4;
    }
    let newer = update(&client, &ehr, &older, &canonical(&index, &laboratory)?).await?;
    let scratch = tempfile::tempdir()?;
    let mappings = tempfile::tempdir()?;
    copy_mappings(mappings.path())?;
    let config = configuration(scratch.path(), &cdr, &postgres, mappings.path())?;
    let settings = ferrobridge_server::config::Config::from_loaded(
        ferrobridge_server::config::Config::load(Some(&config), &[])?,
    )
    .resolve(Process::Server)?;
    let load = Incremental::start(&settings, None, client.clone()).await?;
    load.process(&event(7, &ehr, &newer, "251")?).await?;
    load.settle().await?;
    let stands = crate::etl::dump(&postgres).await?;
    load.process(&event(8, &ehr, &older, "249")?).await?;
    load.settle().await?;
    assert_eq!(stands, crate::etl::dump(&postgres).await?);
    let values = rows(
        &postgres,
        "SELECT count(*) FROM cdm.measurement WHERE value_as_number = 5.4",
    )
    .await?;
    assert_eq!(vec![vec![String::from("1")]], values);

    let held = load.held(None).await?;
    let held: Vec<(&EhrId, String)> = held
        .compositions
        .iter()
        .map(|one| (&one.ehr_id, one.composition.to_string()))
        .collect();
    assert_eq!(
        vec![(&ehr, older.versioned_object_id().value().to_owned())],
        held
    );
    Ok(())
}
