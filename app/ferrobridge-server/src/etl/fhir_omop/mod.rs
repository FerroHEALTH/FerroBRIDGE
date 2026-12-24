// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `etl fhir`: FHIR R4 resources into the OMOP CDM through the R4 maps of the
//! HL7 FHIR to OMOP guide 2.0.0 on the FHIR Mapping Language engine, with no
//! CDR (`docs/architecture.md` §5.6).
//!
//! Patients commit first and Encounters next, so the rows of the other
//! resources find the PERSON and the visit they name ([`rows`]).
//! A resource the guide's status and modifier rules exclude reaches no map
//! ([`screen`]). Each other resource runs through the maps of its type
//! ([`guide`]), each
//! `translate` is answered from the OHDSI vocabulary, and the rows it writes
//! are committed through the CDM writer, one resource per transaction
//! ([`rows`]). A resource no map reads, or for which no map writes a row, is
//! counted by its type in the report; a resource a map or the writer refuses
//! is reported with the reason. A resource whose current version writes no
//! row loses the rows an earlier version wrote.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are read as the JSON the input holds"
)]

mod answers;
mod bounded;
mod ends;
pub mod guide;
pub mod input;
pub mod keys;
pub mod medicine;
mod note;
pub mod priority;
mod race;
pub mod rows;
pub mod screen;
mod stated;
pub mod systems;
mod tables;
pub mod tally;
mod uncoded;
pub mod values;

use std::borrow::Cow;
use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use omocl::engine::concept::ConceptSource;
use omop_cdm::graph::RecordGraph;
use omop_cdm::graph::key::Source;
use omop_cdm::graph::report::Refusal;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::input::RunId;
use omop_cdm::writer::origin::ResourceOrigin;
use serde::Serialize;
use serde_json::Value;

use self::keys::System;
use self::priority::Hierarchy;
use self::rows::{Clock, Mapped, Stop};
use self::screen::Verdict;
use self::tally::{Counts, Tally};
use self::values::ValueSource;

use crate::config::EtlSettings;
use crate::etl::RunError;
use crate::etl::report::RunReport;
use crate::structuremap::engine::vocabulary::Systems;

/// The resources a run read, and what each came to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Resources {
    /// The name of the system the resources were read from.
    pub source: String,
    /// The time zone the dates and datetimes of the rows are written in.
    pub time_zone: String,
    /// The resources read from the input.
    pub read: u64,
    /// The resources whose rows the writer committed.
    pub written: u64,
    /// The resources a map or the writer refused, or that carry no id or no
    /// subject.
    pub refused: u64,
    /// The resources no map of the guide wrote a row for, counted by type.
    pub unmapped: BTreeMap<String, u64>,
    /// The resources the guide's status and modifier rules kept from the
    /// maps, counted by type and reason (§f2o-062).
    pub excluded: BTreeMap<String, BTreeMap<String, u64>>,
    /// The resources an earlier run committed whose version read now writes no
    /// row, so none of their rows stays.
    pub retracted: u64,
    /// The resources refused by a rule of the route, counted by type and
    /// reason; each is also one of `refused` and listed in the run's refusals.
    pub refused_by_rule: BTreeMap<String, BTreeMap<String, u64>>,
    /// The refused resources, counted by type.
    pub refused_by_type: BTreeMap<String, u64>,
    /// The rows written to another table than their map's, since the domain of
    /// their concept decides it, counted by both tables (§f2o-037).
    pub moved: BTreeMap<String, u64>,
    /// The columns of the moved rows their new table has no place for, counted
    /// by the map's table and column.
    pub left_out: BTreeMap<String, u64>,
    /// The codes of a system the route reads no OHDSI vocabulary for, counted
    /// by the system; one neither the guide nor the site names is counted under
    /// [`tally::OTHER_SYSTEM`].
    pub unread_systems: BTreeMap<String, u64>,
    /// The codes that wrote concept 0 because the terminology server's map
    /// holds no equivalent concept, counted by value set and code (§f2o-063).
    pub no_equivalent: Counts,
    /// The codes that wrote concept 0 because the loaded vocabulary holds
    /// their concept as no Standard one, counted by value set and code.
    pub not_standard: Counts,
    /// The rows written as concept 0 from a text with no code, and the texts cut
    /// to fit their column.
    pub uncoded: BTreeMap<String, u64>,
    /// The text results too long for their column, each written to a `NOTE`.
    pub notes: u64,
    /// The notes that do not name the row they belong to, since the loaded
    /// vocabulary holds no concept for its key column.
    pub unlinked_notes: u64,
    /// The values of a person with several races or ethnicities that were left
    /// out, since the input holds no visit to date them by.
    pub undated: u64,
    /// What the modifier elements of the loaded resources state that their rows
    /// do not say in full, counted by the statement (§f2o-063).
    pub stated: BTreeMap<String, u64>,
    /// The ends the resources do not state, counted by the rule that gave each.
    pub derived_ends: BTreeMap<String, u64>,
}

impl Resources {
    /// Counts a resource whose rows were committed, and what became of them.
    fn add(&mut self, mapped: &Mapped, systems: &Systems) {
        self.written = self.written.saturating_add(1);
        for (from, to) in &mapped.moves {
            add_one(&mut self.moved, format!("{from} to {to}"));
        }
        for column in &mapped.left_out {
            add_one(&mut self.left_out, column.clone());
        }
        for system in &mapped.unread {
            add_one(
                &mut self.unread_systems,
                tally::system_name(systems, system).to_owned(),
            );
        }
        self.undated = self.undated.saturating_add(mapped.undated);
        self.notes = self.notes.saturating_add(mapped.notes);
        self.unlinked_notes = self.unlinked_notes.saturating_add(mapped.unlinked_notes);
        for text in &mapped.uncoded {
            add_one(&mut self.uncoded, (*text).to_owned());
        }
        for statement in &mapped.stated {
            add_one(&mut self.stated, (*statement).to_owned());
        }
        for rule in &mapped.derived_ends {
            add_one(&mut self.derived_ends, (*rule).to_owned());
        }
    }
}

impl std::fmt::Display for Resources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let unmapped: u64 = self.unmapped.values().sum();
        let excluded: u64 = self.excluded.values().flat_map(BTreeMap::values).sum();
        write!(
            f,
            "resources: {} read, {} written, {} refused, {unmapped} unmapped, {excluded} excluded, {} retracted",
            self.read, self.written, self.refused, self.retracted
        )?;
        write!(f, "; from {}; datetimes in {}", self.source, self.time_zone)?;
        for (kind, count) in &self.unmapped {
            write!(f, "; {count} {kind}")?;
        }
        for (kind, reasons) in &self.excluded {
            for (reason, count) in reasons {
                write!(f, "; {count} {kind} excluded: {reason}")?;
            }
        }
        for (kind, reasons) in &self.refused_by_rule {
            for (reason, count) in reasons {
                write!(f, "; {count} {kind} refused: {reason}")?;
            }
        }
        for (counts, what) in [
            (&self.refused_by_type, "refused, by type"),
            (&self.moved, "rows moved to the table of their concept"),
            (&self.left_out, "columns the new table has no place for"),
            (&self.unread_systems, "codes not looked up, by code system"),
            (&self.uncoded, "written as concept 0 from a text"),
            (&self.derived_ends, "end dates the input does not state"),
            (&self.stated, "stated by the resources"),
        ] {
            if !counts.is_empty() {
                write!(f, "\n{what}:")?;
                for (name, count) in counts {
                    write!(f, " {name} ({count})")?;
                }
            }
        }
        if self.undated > 0 {
            write!(
                f,
                "\nraces and ethnicities left out, since no visit dates them: {}",
                self.undated
            )?;
        }
        if self.notes > 0 {
            write!(f, "\nlong text results written to NOTE: {}", self.notes)?;
        }
        if self.unlinked_notes > 0 {
            write!(
                f,
                "\nnotes that do not name their row, since the vocabulary CDM is not loaded: {}",
                self.unlinked_notes
            )?;
        }
        for (sets, why) in [
            (&self.no_equivalent, "no equivalent concept"),
            (
                &self.not_standard,
                "a concept the loaded vocabulary does not hold as Standard",
            ),
        ] {
            for (set, codes) in sets {
                write!(f, "\nwritten as concept 0, {set}, {why}:")?;
                for (code, count) in codes {
                    write!(f, " {code} ({count})")?;
                }
            }
        }
        Ok(())
    }
}

/// Runs `resources` through `guide` into the CDM through `writer`, answering
/// each `translate` from `concepts`, or from `values` when the map it names
/// is a value map, and returns the run's report.
///
/// `extracted` is the day the input left its source.
///
/// A resource the guide maps no row for and one a map or the writer refuses
/// are each counted in the report and the run goes on; the visit derivation
/// needs a CDR, so the run derives no visit.
///
/// # Errors
///
/// Returns [`RunError::Database`] when the CDM database stops the run and
/// [`RunError::Value`] when the terminology server does not answer a value;
/// the resources committed before it stay committed.
pub async fn run<C: ConceptSource + Hierarchy, V: ValueSource>(
    resources: &[Value],
    guide: &guide::Guide,
    (concepts, values): (&C, &V),
    (settings, extracted): (&EtlSettings, Date),
    writer: &mut CdmWriter,
    run_id: &RunId,
) -> Result<RunReport, RunError> {
    let mut report = RunReport::new(run_id.as_str());
    let (system, zone) = load_of(settings, writer).await?;
    let clock = Clock {
        zone,
        extracted,
        visited: None,
    };
    let mut counts = Resources {
        source: system.name().to_owned(),
        time_zone: zone.iana_name().unwrap_or_default().to_owned(),
        ..Resources::default()
    };
    let mut tally = Tally::default();
    let named = medicine::named(resources);
    let ordered = in_order(&named);
    let visits = race::last_visits(&ordered, zone);
    for (place, resource) in ordered {
        counts.read = counts.read.saturating_add(1);
        let kind = input::resource_type(resource).unwrap_or_default();
        report.reading = Some(name_of(resource, kind, place));
        let unmapped = |counts: &mut Resources| {
            let count = counts.unmapped.entry(kind.to_owned()).or_default();
            *count = count.saturating_add(1);
        };
        if guide.routes(kind).is_empty() {
            unmapped(&mut counts);
            continue;
        }
        let verdict = screen::screen(resource, kind);
        if let Verdict::Excluded(reason) = verdict {
            count(&mut counts.excluded, kind, reason);
        }
        let source = match keys::source_of(&system, resource, kind) {
            Ok(source) => source,
            Err(_unnamed) if matches!(verdict, Verdict::Excluded(_)) => continue,
            Err(reason) => {
                refused((&mut report, &mut counts), kind, None, &reason);
                continue;
            }
        };
        let origin = origin_of(resource, kind, system.name());
        if let Verdict::Refused(reason) = verdict {
            refused((&mut report, &mut counts), kind, Some(&source), reason);
            count(&mut counts.refused_by_rule, kind, reason);
        }
        if verdict != Verdict::Admitted {
            retract(writer, &source, run_id, &origin, &mut counts).await?;
            continue;
        }
        let clock = Clock {
            visited: patient(resource, kind).and_then(|patient| visits.get(&patient).copied()),
            ..clock
        };
        let mapped = match rows::graph(
            guide,
            (concepts, values),
            (resource, kind),
            (&system, &source),
            clock,
        )
        .await
        {
            Ok(mapped) => mapped,
            Err(stop) => {
                stopped(stop, (&mut report, &mut counts), &source, kind)?;
                continue;
            }
        };
        let graph = &mapped.graph;
        if graph.rows().is_empty() {
            unmapped(&mut counts);
            retract(writer, &source, run_id, &origin, &mut counts).await?;
            continue;
        }
        report.compositions.read = report.compositions.read.saturating_add(1);
        match writer.commit(graph, run_id, Some(&origin)).await {
            Ok(written) => {
                counts.add(&mapped, guide.systems());
                tally.add_operators(&mapped.no_operator);
                tally.add(mapped.untranslated);
                report.committed(&source, &written);
            }
            Err(error) if writer.is_closed() => return Err(RunError::Database(error)),
            Err(error) => {
                report.engine_outcomes(Some(&source), graph.report());
                let reason = ferrohealth_server::run::chain(&error);
                refused((&mut report, &mut counts), kind, Some(&source), &reason);
            }
        }
    }
    (counts.no_equivalent, counts.not_standard) = tally.counts(values).await;
    report.reading = None;
    report.resources = Some(counts);
    crate::etl::derive(settings, writer, &mut report, None).await?;
    Ok(report)
}

/// Returns the system and the zone `settings` name, when the rows of the
/// database are in that zone and its FHIR rows are keyed by their system, or it
/// holds none.
///
/// # Errors
///
/// Returns [`RunError::NoSource`] when no source is set,
/// [`RunError::EarlierKeys`] when an earlier release keyed the rows,
/// [`RunError::TimeZone`] when an earlier load wrote in another zone, and
/// [`RunError::Database`] when the side tables cannot be read.
async fn load_of<'a>(
    settings: &'a EtlSettings,
    writer: &CdmWriter,
) -> Result<(System, &'a TimeZone), RunError> {
    let system = System::new(settings.source.as_deref().ok_or(RunError::NoSource)?);
    // NOTE: no specification governs this: our own design; one release writes every key of a
    // database the same way, so one row shows whether they hold the system.
    let held = writer.an_origin().await.map_err(RunError::Database)?;
    if let Some((uid, origin)) = held {
        let reference = format!("{}/{}", origin.resource_type, origin.id);
        if System::new(origin.source).uuid(&reference).to_string() != uid {
            return Err(RunError::EarlierKeys);
        }
    }
    Ok((system, crate::etl::one_zone(settings, writer).await?))
}

/// Counts the resource `source` names, of type `kind`, as refused by `stop`.
///
/// # Errors
///
/// Returns [`RunError::Value`] when a value could not be translated, which stops
/// the run.
fn stopped(
    stop: Stop,
    (report, counts): (&mut RunReport, &mut Resources),
    source: &Source,
    kind: &str,
) -> Result<(), RunError> {
    let by_rule = matches!(stop, Stop::Several { .. } | Stop::Medicine);
    let reason = match stop {
        Stop::Value(error) => return Err(RunError::Value(Box::new(error))),
        stop => stop.to_string(),
    };
    refused((report, counts), kind, Some(source), &reason);
    if by_rule {
        count(&mut counts.refused_by_rule, kind, &reason);
    }
    Ok(())
}

/// Returns the resources of `named` in the order they commit, each with its place
/// in the input.
fn in_order<'a>(named: &'a [Cow<'_, Value>]) -> Vec<(usize, &'a Value)> {
    let mut ordered: Vec<(usize, &Value)> = named.iter().map(AsRef::as_ref).enumerate().collect();
    // NOTE: no specification governs this: our own design; a row names a PERSON or a visit
    // another resource's map writes, so Patients commit first, then Encounters.
    ordered.sort_by_key(|(_place, resource)| match input::resource_type(resource) {
        Some("Patient") => 0,
        Some("Encounter") => 1,
        _ => 2,
    });
    ordered
}

/// Returns the name `resource`, of type `kind`, goes by in the report and the
/// failures queue: its `type/id`, or its `place` in the input, from 1, when it
/// has no id.
fn name_of(resource: &Value, kind: &str, place: usize) -> String {
    match resource.get("id").and_then(Value::as_str) {
        Some(id) if !id.is_empty() => format!("{kind}/{id}"),
        _ => format!("{kind} at place {} of the input", place.saturating_add(1)),
    }
}

/// Returns the reference that names `resource` when it is a `Patient`.
fn patient(resource: &Value, kind: &str) -> Option<String> {
    let id = resource.get("id")?.as_str()?;
    (kind == "Patient").then(|| format!("Patient/{id}"))
}

/// Returns the origin the writer records for `resource`, of type `kind`,
/// read from `source`.
fn origin_of(resource: &Value, kind: &str, source: &str) -> ResourceOrigin {
    ResourceOrigin {
        source: source.to_owned(),
        resource_type: kind.to_owned(),
        id: resource
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        version: resource
            .pointer("/meta/versionId")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }
}

/// Removes the rows an earlier version of the resource `source` names wrote,
/// when one was committed: the version read writes none.
///
/// # Errors
///
/// Returns [`RunError::Database`] when the side table cannot be read or the
/// rows cannot be removed, since rows the source withdrew would stay.
async fn retract(
    writer: &mut CdmWriter,
    source: &Source,
    run_id: &RunId,
    origin: &ResourceOrigin,
    counts: &mut Resources,
) -> Result<(), RunError> {
    let committed = writer
        .watermark(source.versioned_object_uid())
        .await
        .map_err(RunError::Database)?;
    if committed.is_none() {
        return Ok(());
    }
    writer
        .commit(&RecordGraph::new(source.clone()), run_id, Some(origin))
        .await
        .map_err(RunError::Database)?;
    counts.retracted = counts.retracted.saturating_add(1);
    Ok(())
}

/// Counts one more of `name`.
fn add_one(counts: &mut BTreeMap<String, u64>, name: String) {
    let count = counts.entry(name).or_default();
    *count = count.saturating_add(1);
}

/// Counts one resource of type `kind` under `reason`.
fn count(by: &mut BTreeMap<String, BTreeMap<String, u64>>, kind: &str, reason: &str) {
    let count = by
        .entry(kind.to_owned())
        .or_default()
        .entry(reason.to_owned())
        .or_default();
    *count = count.saturating_add(1);
}

/// Counts the resource `source` names as refused for `reason`.
fn refused(
    (report, counts): (&mut RunReport, &mut Resources),
    kind: &str,
    source: Option<&Source>,
    reason: &str,
) {
    add_one(&mut counts.refused_by_type, kind.to_owned());
    counts.refused = counts.refused.saturating_add(1);
    report.composition_refused(source, &Refusal::new(reason));
}
