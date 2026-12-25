// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Data Quality Dashboard checks over the CDM `etl fhir` writes from
//! every conformance case (`docs/architecture.md` §5.6 and §11), behind the
//! `FERROBRIDGE_E2E` gate.

#![expect(
    clippy::disallowed_types,
    reason = "the cases are FHIR JSON read at the test seam"
)]

use super::reading;
use std::error::Error;

use ferrobridge_server::config::EtlSettings;
use ferrobridge_server::etl::fhir_omop::run;
use ferrobridge_server::etl::fhir_omop::values::{Answer, ValueError, ValueMap, ValueSource};
use ferrobridge_server::etl::mapper::CdmVocabulary;
use ferrobridge_testkit::containers;
use omop_cdm::quality::definitions::KahnCategory;
use omop_cdm::quality::plan::{Plan, PlanOptions};
use omop_cdm::vocabulary::{ConceptId, ConceptResolver};
use omop_cdm::writer::input::RunId;

use super::load::{EXTRACTED, cdm, settings};
use super::values::Package;
use super::{read_cases, resources};
use crate::structuremap::omop_guide::patched;

/// The value maps with each concept checked against the loaded vocabulary, as
/// the job answers them: the synthetic one holds few of the concepts, and the
/// others are written as concept 0.
struct Checked {
    package: Package,
    vocabulary: ConceptResolver,
}

impl ValueSource for Checked {
    async fn concept(&self, map: &'static ValueMap, code: &str) -> Result<Answer, ValueError> {
        let answer = self.package.concept(map, code).await?;
        if let Answer::Concept(concept) = answer
            && !self.is_standard(concept).await?
        {
            return Ok(Answer::NotStandard);
        }
        Ok(answer)
    }

    async fn is_standard(&self, concept: ConceptId) -> Result<bool, ValueError> {
        self.vocabulary
            .is_standard(concept)
            .await
            .map_err(ValueError::Vocabulary)
    }

    fn key_field(&self, table: &str) -> Option<ConceptId> {
        self.package.key_field(table)
    }

    async fn is_code(&self, map: &'static ValueMap, text: &str) -> bool {
        self.package.is_code(map, text).await
    }

    async fn is_system(&self, text: &str) -> bool {
        self.package.is_system(text).await
    }
}

/// Every resource of the cases, a Bundle's entries among them.
fn every_resource() -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    Ok(read_cases()?
        .values()
        .flat_map(resources)
        .filter(|resource| resource["resourceType"] != "Bundle")
        .cloned()
        .collect())
}

#[tokio::test]
async fn the_quality_checks_pass_on_the_rows_of_every_case() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let vocabulary = ConceptResolver::new(database.pool.clone());
    let scratch = tempfile::tempdir()?;
    let report = run(
        &every_resource()?,
        &reading(&patched(scratch.path())?)?,
        (
            &CdmVocabulary::new(vocabulary.clone()),
            &Checked {
                package: Package::load()?,
                vocabulary,
            },
        ),
        (
            &EtlSettings {
                // The synthetic vocabulary's type concept of an observation period.
                observation_period_type_concept_id: 5102,
                ..settings()?
            },
            EXTRACTED,
        ),
        &mut database.writer,
        &RunId::new("quality")?,
    )
    .await?;
    for table in [
        "person",
        "death",
        "visit_occurrence",
        "condition_occurrence",
        "procedure_occurrence",
        "drug_exposure",
        "measurement",
        "observation",
        "note",
    ] {
        assert!(
            report.rows.contains_key(table),
            "the cases write {table}: {report}"
        );
    }
    let plan = Plan::new(&PlanOptions::default())?;
    let results = omop_cdm::quality::run::run(&database.pool, &plan).await;
    // The completeness checks count the concepts the synthetic vocabulary lacks.
    let failing: Vec<String> = results
        .iter()
        .filter(|result| {
            result.is_error
                || (result.failed
                    && matches!(
                        result.category,
                        KahnCategory::Conformance | KahnCategory::Plausibility
                    ))
        })
        .map(|result| format!("{} {:?}", result.check_id, result.error))
        .collect();
    assert!(
        failing.is_empty(),
        "the checks of {} rules, over {report}: {failing:#?}",
        results.len()
    );
    database.pool.pool().close().await;
    Ok(())
}
