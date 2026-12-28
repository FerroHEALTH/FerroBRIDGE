// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A run into openEHR, whose refusal keeps the losses it noted first.
//!
//! The element that refuses a run is often not the one that is wrong: a
//! reference that names no entry of the Bundle is passed over with a loss, and
//! the composition then lacks what the referenced resource would have written.
//! So the losses noted before a refusal go to the caller beside it (no
//! specification governs it: our own design).

use fhir_types::codec::Value;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::audit::Handling;
use openehr_mapping_core::index::WebTemplateIndex;

use crate::engine::arrival::Reached;
use crate::engine::context::CallContext;
use crate::engine::family;
use crate::engine::outcome::Outcome;
use crate::engine::outcome::Warning;
use crate::engine::seam::Seams;
use crate::engine::sections::Lifted;
use crate::engine::traverse::Run;
use crate::engine::traverse::composition_program;
use crate::engine::traverse::defaults::Defaults;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::results;
use crate::engine::traverse::times;
use crate::resolve::program::Program;
use crate::tree::element::Table;

/// Runs `program` over a FHIR document as [`super::to_openehr`] does, and adds to
/// `noted` the losses a refused run noted before its refusal.
///
/// A run that builds its composition carries its losses itself
/// ([`Outcome::warnings`]) and adds none.
///
/// A section inside another one is read like any section ([`Lifted`]).
///
/// # Errors
///
/// Returns [`EngineError`] exactly where [`super::to_openehr`] does.
pub fn to_openehr_noting<T: Table + ?Sized>(
    program: &Program,
    table: &T,
    index: &WebTemplateIndex,
    document: &Value,
    seams: &Seams<'_>,
    (defaults, context): (&Defaults, &CallContext),
    noted: &mut Vec<Warning>,
) -> Result<Outcome<CanonicalComposition>, EngineError> {
    composition_program(program)?;
    times::required(program.profile().url().as_str(), document)?;
    let lifted = Lifted::of(document);
    let read = lifted.as_ref().map_or(document, Lifted::document);
    let mut run = Run::inbound(program, table, index, seams, context, read);
    let (built, reached) = match composed(&mut run, document, defaults) {
        Ok(composed) => composed,
        Err(error) => {
            let warnings = core::mem::take(&mut run.warnings);
            noted.extend(match lifted {
                Some(ref lifted) => lifted.warnings(warnings),
                None => warnings,
            });
            return Err(error);
        }
    };
    let resolved = core::mem::take(&mut run.resolved);
    let outcome = run.finished(built);
    let outcome = match lifted {
        Some(ref lifted) => lifted.told(outcome),
        None => outcome,
    };
    let held = (outcome.arrived(), outcome.displaced());
    if let Err(error) = results::check(document, &resolved, held) {
        noted.extend_from_slice(outcome.warnings());
        return Err(error);
    }
    Ok(outcome.with_reached(reached))
}

/// Runs every mapping of `run` over `document` and builds the composition of what
/// they wrote, with the nodes it reached.
fn composed<T: Table + ?Sized>(
    run: &mut Run<'_, T>,
    document: &Value,
    defaults: &Defaults,
) -> Result<(CanonicalComposition, Vec<Reached>), EngineError> {
    let (program, index) = (run.program, run.index);
    let latest = times::latest(program.profile().url().as_str(), document)?;
    if let Some(ref latest) = latest {
        run.note_latest(latest);
    }
    let filled_with = latest.map_or(defaults.start_time.as_str(), |latest| latest.time);
    run.whole_program()?;
    run.settle()?;
    let mut defaulted = run.apply_defaults(defaults, filled_with)?;
    let unplaced = run.place_facility(defaults, &mut defaulted)?;
    if let Some(origin) = defaults.origin() {
        run.families.extend(family::feeder_audit(
            index.root(),
            origin,
            defaults.start_time.as_str(),
            &defaulted,
            defaults.facility.as_ref().filter(|_| unplaced),
        ));
    }
    if defaults.origin().is_none() {
        run.lose_worded_times();
    }
    let (values, routed) = run.node_values()?;
    let part = program.inbound_root().node().filter(|_| defaults.part);
    let built = part
        .map(|root| index.node_by_flat_id(root))
        .transpose()
        .and_then(|part| {
            index.build_filled(
                &values,
                part,
                filled_with,
                defaults.origin().map(|origin| Handling {
                    system_id: origin.system_id(),
                    at: defaults.start_time.as_str(),
                }),
                |draft| run.declare_times(draft, &mut defaulted),
            )
        })
        .map_err(|source| EngineError::Build {
            source: Box::new(source),
        })?;
    let built = run.amend_intervals(built)?;
    run.carried_whole(&built, &routed)?;
    let reached = run.reached(&built)?;
    Ok((built, reached))
}
