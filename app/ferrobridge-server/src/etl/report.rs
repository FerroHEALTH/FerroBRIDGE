// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The run report: what one ETL run wrote, counted per mapping and in total,
//! and every record it refused with the reason.
//!
//! The counts are the ones the architecture fixes for a run: rows per table,
//! `concept_id = 0` assignments, `relationship_concept_id = 0` links, source
//! fields no mapping wrote, and refusals, beside the compositions checked for
//! a deletion and the rows removed. The report renders as text for a
//! person and as JSON for a machine. No specification governs its shape: our
//! own design.

use crate::etl::tie::Tie;
use ferrobridge_operator_api::etl::{RunVersions, SweepMode};
use omop_cdm::graph::{key::Source, report::Refusal, report::Report};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The counts of one mapping.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MappingTotals {
    /// Rows written, by table.
    pub rows: BTreeMap<String, u64>,
    /// `concept_id = 0` assignments, by `table.column`.
    pub concept_zero: BTreeMap<String, u64>,
    /// Source fields the mapping wrote nowhere.
    pub unmapped_fields: u64,
    /// Records refused.
    pub refusals: u64,
}

/// One refused record, as the report lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefusalEntry {
    /// The versioned composition, when the refusal belongs to one.
    pub composition: Option<String>,
    /// The FHIR resource an `etl fhir` run refused, as `type/id`, or its place in
    /// the input when it has no id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// The version, when the refusal belongs to one.
    pub version: Option<String>,
    /// The mapping.
    pub mapping: Option<String>,
    /// The CDM table.
    pub table: Option<String>,
    /// The CDM column.
    pub column: Option<String>,
    /// The openEHR element, as an RM path.
    pub element: Option<String>,
    /// Why.
    pub reason: String,
}

/// One source field no mapping wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnmappedEntry {
    /// The versioned composition, or the FHIR resource of an `etl fhir` run.
    pub composition: String,
    /// The mapping.
    pub mapping: String,
    /// The element, as an RM path.
    pub element: String,
}

/// The compositions a run read, and what became of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Compositions {
    /// Rows the composition query answered.
    pub read: u64,
    /// Compositions committed.
    pub committed: u64,
    /// Compositions skipped because the watermark names the same version.
    pub skipped: u64,
    /// Compositions refused whole.
    pub refused: u64,
    /// Committed compositions tied to a derived visit.
    pub with_visit: u64,
    /// Committed compositions inside no derived visit of their EHR.
    pub without_visit: u64,
    /// Committed compositions inside several derived visits that the
    /// facility did not decide between, written with no visit.
    pub ambiguous_visit: u64,
}

/// The rows each derived table holds after the run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Derived {
    /// `VISIT_OCCURRENCE` rows the visit query wrote.
    pub visit_occurrence: u64,
    /// `VISIT_OCCURRENCE` rows removed because the visit query no longer
    /// answers their visit and no row names them.
    pub visit_occurrence_removed: u64,
    /// Visits the visit query no longer answers that a row still names, so
    /// they were kept.
    pub visit_occurrence_referenced: u64,
    /// `OBSERVATION_PERIOD` rows.
    pub observation_period: u64,
    /// `CONDITION_ERA` rows.
    pub condition_era: u64,
    /// `DRUG_ERA` rows.
    pub drug_era: u64,
}

/// The `PERSON` rows after the run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Persons {
    /// `PERSON` rows.
    pub total: u64,
    /// `PERSON` rows no mapping wrote, the placeholders of persons whose
    /// compositions carry no `PERSON` source.
    pub placeholders: u64,
}

/// The compositions an earlier run committed that this run's query did not
/// answer, and what the CDR said of each.
///
/// The report names compositions by their versioned object id and counts
/// rows; it never carries a clinical value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Deletions {
    /// Whether the run swept for deletions.
    pub mode: SweepMode,
    /// Compositions checked with the CDR.
    pub checked: u64,
    /// Checked compositions the existence query answered, whose rows are
    /// kept.
    pub extant: u64,
    /// Checked compositions the existence query did not answer and the
    /// composition read found: a disagreement between the query and the
    /// store, whose rows are kept.
    pub extant_unqueried: Vec<String>,
    /// Compositions the CDR reports deleted, whose rows were removed.
    pub removed: Vec<String>,
    /// Compositions the CDR reports deleted, whose rows the `report` policy
    /// kept.
    pub kept: Vec<String>,
    /// Checked compositions the CDR does not know (`404`), whose rows are
    /// kept because no deletion is confirmed.
    pub unknown: Vec<String>,
    /// Confirmed deletions a commit of a newer version overtook, so nothing
    /// was removed.
    pub superseded: u64,
    /// Rows removed, by table.
    pub rows: BTreeMap<String, u64>,
}

/// What one ETL run did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RunReport {
    /// The run's identifier, recorded with every watermark it wrote.
    pub run_id: String,
    /// When the run started, RFC 3339 UTC, set once the run is closed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    /// The versions the run was made with, set by the job that runs it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub versions: Option<RunVersions>,
    /// The compositions read.
    pub compositions: Compositions,
    /// Rows written, by table, over every mapping.
    pub rows: BTreeMap<String, u64>,
    /// `concept_id = 0` assignments over every mapping.
    pub concept_zero: u64,
    /// `FACT_RELATIONSHIP` rows written with `relationship_concept_id = 0`.
    pub zero_relationship_links: u64,
    /// The counts of each mapping.
    pub mappings: BTreeMap<String, MappingTotals>,
    /// The derived tables.
    pub derived: Derived,
    /// The `PERSON` rows.
    pub persons: Persons,
    /// The compositions checked for a deletion in the CDR.
    pub deletions: Deletions,
    /// Compositions refused because their person has no `PERSON` row and
    /// `[cdm] person_policy` creates none.
    #[serde(skip_serializing_if = "none")]
    pub without_person: u64,
    /// Every refused record.
    pub refusals: Vec<RefusalEntry>,
    /// The versioned compositions the run committed, or found committed at the
    /// version it read, and for an `etl fhir` run the resources it committed. The
    /// failures queue reads them, and no report prints them.
    #[serde(skip)]
    pub taken: BTreeSet<String>,
    /// The FHIR resource an `etl fhir` run is reading, by the name its refusals and
    /// its commit are kept under.
    #[serde(skip)]
    pub reading: Option<String>,
    /// The records left out by reason, since what they say did not happen to the
    /// person: an entry about someone else, a summary, an action not performed.
    /// A draft with no finished version is counted here once, as a whole.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub left_out: BTreeMap<String, u64>,
    /// Every source field no mapping wrote.
    pub unmapped_fields: Vec<UnmappedEntry>,
    /// The rows of each CDM table whose ids the writer assigns that no entry
    /// of the bridge's side table owns: rows another load wrote.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub foreign_rows: BTreeMap<String, u64>,
    /// What the operator has to know of the configuration the run was made with.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The codes the loaded vocabulary gave no standard concept, by why and
    /// then by `vocabulary_id`, each counted as often as it was looked up.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub vocabulary_misses: super::mapper::Misses,
    /// The verdicts of the quality checks run after the load, when
    /// `[etl] quality_checks` is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quality: Option<crate::quality::QualityVerdicts>,
    /// The FHIR resources an `etl fhir` run read, absent from an `etl run`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<crate::etl::fhir_omop::Resources>,
    /// The run whose refused compositions this run retried, when it is a
    /// retry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retries: Option<String>,
}

impl RunReport {
    /// Starts the report of the run `run_id`.
    #[must_use]
    pub fn new(run_id: impl Into<String>) -> Self {
        Self {
            run_id: run_id.into(),
            ..Self::default()
        }
    }

    /// Returns the name of what `source` keys: the FHIR resource being read, else
    /// the versioned composition.
    fn named(&self, source: &Source) -> String {
        self.reading
            .clone()
            .unwrap_or_else(|| source.versioned_object_uid().value().to_owned())
    }

    /// Adds the report of one committed composition.
    pub fn committed(&mut self, source: &Source, report: &Report) {
        self.compositions.committed = self.compositions.committed.saturating_add(1);
        self.taken.insert(self.named(source));
        for ((mapping, table), rows) in report.rows() {
            add(self.rows.entry((*table).to_owned()).or_default(), *rows);
            let totals = self.mappings.entry(mapping.to_string()).or_default();
            add(totals.rows.entry((*table).to_owned()).or_default(), *rows);
        }
        for ((mapping, table, column), count) in report.concept_zero() {
            self.concept_zero = self.concept_zero.saturating_add(*count);
            let totals = self.mappings.entry(mapping.to_string()).or_default();
            add(
                totals
                    .concept_zero
                    .entry(format!("{table}.{column}"))
                    .or_default(),
                *count,
            );
        }
        self.zero_relationship_links = self
            .zero_relationship_links
            .saturating_add(report.zero_relationship_links());
        self.engine_outcomes(Some(source), report);
    }

    /// Adds the unmapped fields and the record refusals the engine counted
    /// for one composition, whether or not it committed.
    pub fn engine_outcomes(&mut self, source: Option<&Source>, report: &Report) {
        let named = source.map_or_else(String::new, |source| self.named(source));
        for field in report.unmapped_fields() {
            let composition = named.clone();
            let totals = self
                .mappings
                .entry(field.mapping().to_string())
                .or_default();
            totals.unmapped_fields = totals.unmapped_fields.saturating_add(1);
            self.unmapped_fields.push(UnmappedEntry {
                composition,
                mapping: field.mapping().to_string(),
                element: field.element().to_owned(),
            });
        }
        for refusal in report.refusals() {
            self.refusal(source, refusal);
        }
        for ((_mapping, reason), count) in report.left_out() {
            add(self.left_out.entry(reason.clone()).or_default(), *count);
        }
    }

    /// Counts one more thing left out for `reason`.
    pub fn leave_out(&mut self, reason: &str) {
        add(self.left_out.entry(reason.to_owned()).or_default(), 1);
    }

    /// Adds one refused record, or one refused composition when the refusal
    /// names no table.
    pub fn refusal(&mut self, source: Option<&Source>, refusal: &Refusal) {
        if let Some(mapping) = refusal.mapping() {
            let totals = self.mappings.entry(mapping.to_string()).or_default();
            totals.refusals = totals.refusals.saturating_add(1);
        }
        // A FHIR resource goes by its own name; the ids its rows are keyed by are derived.
        let source = source.filter(|_source| self.reading.is_none());
        self.refusals.push(RefusalEntry {
            resource: self.reading.clone(),
            composition: source.map(|source| source.versioned_object_uid().value().to_owned()),
            version: source.map(|source| source.version_uid().value().to_owned()),
            mapping: refusal.mapping().map(ToString::to_string),
            table: refusal.table().map(str::to_owned),
            column: refusal.column().map(str::to_owned),
            element: refusal.element().map(str::to_owned),
            reason: refusal.reason().to_owned(),
        });
    }

    /// Counts the visit tie of one committed composition; a run that derives
    /// no visits ties nothing and counts nothing.
    pub fn tied(&mut self, tie: Option<&Tie>) {
        let count = match tie {
            Some(Tie::Visit(_)) => &mut self.compositions.with_visit,
            Some(Tie::Outside) => &mut self.compositions.without_visit,
            Some(Tie::Ambiguous) => &mut self.compositions.ambiguous_visit,
            None => return,
        };
        *count = count.saturating_add(1);
    }

    /// Adds a composition whose rows were removed because the CDR reports it
    /// deleted, with the rows removed by table.
    pub fn removed(&mut self, composition: String, rows: &BTreeMap<&'static str, u64>) {
        for (table, count) in rows {
            add(
                self.deletions.rows.entry((*table).to_owned()).or_default(),
                *count,
            );
        }
        self.deletions.removed.push(composition);
    }

    /// Returns the line a finished run closes with: what it read and what it
    /// refused, by count alone, so it may go where a log goes.
    #[must_use]
    pub fn closing(&self) -> String {
        let (what, read, refused) = match self.resources.as_ref() {
            Some(resources) => ("resources", resources.read, resources.refused),
            None => (
                "compositions",
                self.compositions.read,
                self.compositions.refused,
            ),
        };
        // A composition may commit while a record in it was refused, so the two counts differ.
        format!(
            "ferrobridge: run {} finished; {what}: {read} read, {refused} refused; refusals in the report: {}",
            self.run_id,
            self.refusals.len()
        )
    }

    /// Adds a composition refused whole.
    pub fn composition_refused(&mut self, source: Option<&Source>, refusal: &Refusal) {
        self.compositions.refused = self.compositions.refused.saturating_add(1);
        self.refusal(source, refusal);
    }
}

/// Whether `count` counts nothing.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde hands `skip_serializing_if` a reference"
)]
const fn none(count: &u64) -> bool {
    *count == 0
}

/// Adds `count` to `total`, saturating.
fn add(total: &mut u64, count: u64) {
    *total = total.saturating_add(count);
}

impl RunReport {
    /// Writes when the run started and the versions it was made with.
    fn write_origin(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(ref started) = self.started {
            writeln!(f, "started: {started}")?;
        }
        let Some(ref versions) = self.versions else {
            return Ok(());
        };
        let vocabulary = versions
            .vocabulary
            .as_deref()
            .unwrap_or("of no named release");
        write!(
            f,
            "versions: FerroBRIDGE {}, OMOP CDM {}, OHDSI vocabulary {vocabulary}",
            versions.software, versions.cdm
        )?;
        if let Some(ref guide) = versions.guide {
            write!(f, ", guide {guide}")?;
        }
        writeln!(f)
    }

    /// Writes what the persons without a source cost the run, and the setting
    /// that decides it.
    fn write_without_person(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.without_person == 0 {
            return Ok(());
        }
        if self.rows.is_empty() {
            writeln!(f, "NOTHING WAS WRITTEN.")?;
        }
        writeln!(
            f,
            "{} compositions were refused because their person has no PERSON row. [cdm] person_policy is \"existing\": a person needs a source with a year of birth, such as an openEHR-EHR-ADMIN_ENTRY.person_data.v0 composition. With \"create_on_first_sight\" the run writes a placeholder person instead.",
            self.without_person
        )
    }

    /// Writes the lines a run adds only when it has them: the rows the bridge
    /// does not own, the quality verdicts and the FHIR resources read.
    fn write_notices(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for warning in &self.warnings {
            writeln!(f, "warning: {warning}")?;
        }
        for (table, rows) in &self.foreign_rows {
            writeln!(
                f,
                "warning: {table} holds {rows} rows the bridge did not write"
            )?;
        }
        for (reason, count) in &self.left_out {
            writeln!(f, "left out, {reason}: {count}")?;
        }
        for (why, vocabularies) in &self.vocabulary_misses {
            write!(f, "codes with no standard concept, {why}:")?;
            for (vocabulary, count) in vocabularies {
                write!(f, " {vocabulary} ({count})")?;
            }
            writeln!(f)?;
        }
        if let Some(ref quality) = self.quality {
            writeln!(f, "{quality}")?;
        }
        if let Some(ref resources) = self.resources {
            writeln!(f, "{resources}")?;
        }
        Ok(())
    }
}

impl fmt::Display for RunReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let compositions = &self.compositions;
        writeln!(f, "run {}", self.run_id)?;
        self.write_without_person(f)?;
        self.write_origin(f)?;
        self.write_notices(f)?;
        writeln!(
            f,
            "compositions: {} read, {} committed, {} skipped, {} refused",
            compositions.read, compositions.committed, compositions.skipped, compositions.refused
        )?;
        writeln!(
            f,
            "visits: {} compositions tied, {} inside no visit, {} inside several",
            compositions.with_visit, compositions.without_visit, compositions.ambiguous_visit
        )?;
        for (table, rows) in &self.rows {
            writeln!(f, "rows {table}: {rows}")?;
        }
        writeln!(f, "concept 0 assignments: {}", self.concept_zero)?;
        writeln!(
            f,
            "fact relationships with relationship_concept_id 0: {}",
            self.zero_relationship_links
        )?;
        let derived = &self.derived;
        writeln!(
            f,
            "derived: visit_occurrence {} ({} removed, {} unanswered and kept), observation_period {}, condition_era {}, drug_era {}",
            derived.visit_occurrence,
            derived.visit_occurrence_removed,
            derived.visit_occurrence_referenced,
            derived.observation_period,
            derived.condition_era,
            derived.drug_era
        )?;
        writeln!(
            f,
            "persons: {}, {} placeholders with no PERSON source",
            self.persons.total, self.persons.placeholders
        )?;
        write!(f, "{}", self.deletions)?;
        for (mapping, totals) in &self.mappings {
            let rows = totals
                .rows
                .values()
                .fold(0_u64, |sum, rows| sum.saturating_add(*rows));
            let zero = totals
                .concept_zero
                .values()
                .fold(0_u64, |sum, zero| sum.saturating_add(*zero));
            writeln!(
                f,
                "mapping {mapping}: {rows} rows, {zero} concept 0, {} unmapped fields, {} refusals",
                totals.unmapped_fields, totals.refusals
            )?;
        }
        for refusal in &self.refusals {
            let place = [
                refusal.composition.as_deref(),
                refusal.resource.as_deref(),
                refusal.mapping.as_deref(),
                refusal.table.as_deref(),
                refusal.column.as_deref(),
                refusal.element.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
            writeln!(f, "refused {place}: {}", refusal.reason)?;
        }
        Ok(())
    }
}

impl fmt::Display for Deletions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "deletions ({}): {} checked, {} extant, {} extant but unqueried, {} removed, {} deleted and kept, {} unknown to the CDR, {} superseded",
            match self.mode {
                SweepMode::Swept => "swept",
                SweepMode::SkippedIncremental => "skipped, an incremental run",
                SweepMode::SkippedRetry => "skipped, a retry",
            },
            self.checked,
            self.extant,
            self.extant_unqueried.len(),
            self.removed.len(),
            self.kept.len(),
            self.unknown.len(),
            self.superseded
        )?;
        for (table, rows) in &self.rows {
            writeln!(f, "removed rows {table}: {rows}")?;
        }
        for composition in &self.removed {
            writeln!(f, "removed {composition}: deleted in the CDR")?;
        }
        for composition in &self.kept {
            writeln!(f, "kept {composition}: deleted in the CDR, policy report")?;
        }
        for composition in &self.unknown {
            writeln!(f, "kept {composition}: unknown to the CDR")?;
        }
        for composition in &self.extant_unqueried {
            writeln!(
                f,
                "kept {composition}: held by the CDR, not answered by the existence query"
            )?;
        }
        Ok(())
    }
}
