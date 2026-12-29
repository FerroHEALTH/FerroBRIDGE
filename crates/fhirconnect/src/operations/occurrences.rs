// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The occurrences of each context's start archetype `$tofhir` maps, each run on
//! its own with an identity sink anchored at it.
//!
//! Several contexts can map one template, such as a prescription and a dispense.
//! What the composition holds says which of them run: an entry is mapped by the
//! context that starts at its archetype and whose condition holds at it.

use core::fmt;
use std::collections::BTreeSet;
use std::sync::Arc;

use fhir_types::codec::Value;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;

use crate::engine::context::CallContext;
use crate::engine::identity;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Outcome;
use crate::engine::outcome::Warning;
use crate::engine::seam::ReferenceError;
use crate::engine::seam::Seams;
use crate::engine::seam::identity::IdentityRequest;
use crate::engine::seam::identity::IdentitySink;
use crate::engine::traverse;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::occurrence;
use crate::engine::traverse::occurrence::StartOccurrence;
use crate::operations::error::OperationError;
use crate::operations::run::composition_uid;
use crate::operations::uncovered::uncovered;
use crate::resolve::program::Program;
use crate::resolve::select::SelectError;
use crate::tree::element::Table;

/// One occurrence of a start archetype that mapped.
pub(super) struct MappedOccurrence<'set> {
    /// The program that mapped it.
    pub(super) program: &'set Program,
    /// The 1-based instance of each repeating axis down to it.
    pub(super) positions: Vec<u32>,
    /// What names it in the composition ([`StartOccurrence::name`]).
    pub(super) name: String,
    /// Its run.
    pub(super) outcome: Outcome<Value>,
}

/// One program and the occurrences of its start archetype in the composition.
type Held<'set> = (&'set Program, Vec<StartOccurrence>);

/// What the runs of one program over its occurrences gave.
#[derive(Default)]
struct Ran<'set> {
    /// Each occurrence that mapped.
    mapped: Vec<MappedOccurrence<'set>>,
    /// The place of each occurrence that mapped.
    places: Vec<String>,
    /// The place of each occurrence the context's condition does not admit.
    inapplicable: Vec<String>,
    /// The place of each occurrence about somebody else than the patient.
    left_out: Vec<String>,
}

/// The identity sink of one occurrence's run: a created resource takes the
/// deterministic id [`identity::created_id`] derives under the occurrence,
/// the id the FHIR facade gives it too, and a composition with no uid falls
/// back to the caller's sink.
struct Anchored<'a> {
    /// The version container of the composition.
    versioned_object_uid: &'a str,
    /// The entry path of the occurrence.
    entry_path: &'a str,
}

impl fmt::Debug for Anchored<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Anchored")
            .field("entry_path", &self.entry_path)
            .finish_non_exhaustive()
    }
}

impl IdentitySink for Anchored<'_> {
    fn identify(&self, request: &IdentityRequest) -> Result<String, ReferenceError> {
        Ok(identity::created_id(
            self.versioned_object_uid,
            self.entry_path,
            request,
        ))
    }
}

/// Returns the sink anchored at the occurrence at `entry_path` of the
/// composition whose version container is `container`, when it has one.
fn anchored<'a>(container: Option<&'a str>, entry_path: &'a str) -> Option<Anchored<'a>> {
    container.map(|versioned_object_uid| Anchored {
        versioned_object_uid,
        entry_path,
    })
}

/// Returns every occurrence of the start archetypes of `programs` that maps, with
/// the run of each, and the losses of the occurrences that did not.
///
/// `$tofhir` answers "one or more FHIR resources" (`engine/rest-api.adoc`
/// §`$tofhir`), so each occurrence of a start archetype the composition holds
/// more than once is its own resource, named as [`traverse::to_fhir_each`]
/// names it. An occurrence no context's condition admits maps no
/// resource and is counted as [`Loss::InapplicableOccurrences`], and one about
/// somebody else than the patient as [`Loss::AnotherSubject`]. An entry that no
/// context starts at or reads is counted as [`Loss::Uncovered`]. When
/// none maps, the run refuses as [`traverse::to_fhir`] does. A composition
/// that holds no occurrence gives the run nowhere to begin (FHIRconnect 1.0.0
/// `types-of-mapping-files/context-mappings.adoc` §Start) and no resource to
/// answer, so it refuses the same way. Each run names the resources it
/// creates under its own occurrence, so a new version of the composition
/// keeps every created id (`engine/id-management.adoc` §Deterministic IDs).
/// No specification governs the naming, nor which of several contexts of one
/// template runs: our own design.
///
/// # Errors
///
/// Returns [`OperationError::Mapping`] for an occurrence the program cannot
/// map, when the composition holds no occurrence, and when no condition
/// admits one, and [`OperationError::Select`] when two programs map one entry.
pub(super) fn occurrences<'set, T: Table + ?Sized>(
    programs: &[&'set Arc<Program>],
    table: &T,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    seams: &Seams<'_>,
    context: &CallContext,
) -> Result<(Vec<MappedOccurrence<'set>>, Vec<Warning>), OperationError> {
    let mut held: Vec<Held<'set>> = Vec::new();
    for &program in programs {
        let found = occurrence::occurrences(program, table, index, composition).map_err(refused)?;
        held.push((program, found));
    }
    refuse_shared(&held)?;
    let mut ran = Vec::new();
    for (program, found) in &held {
        ran.push(run(
            program,
            found,
            (table, index),
            composition,
            seams,
            context,
        )?);
    }
    // An entry that another context maps is not lost, and one that none maps is told once.
    let mut told: BTreeSet<String> = (ran.iter())
        .flat_map(|one| one.places.iter().cloned())
        .collect();
    let mut mapped = Vec::new();
    let mut inapplicable = Vec::new();
    let mut left_out = Vec::new();
    for ((program, _), one) in held.iter().zip(ran) {
        mapped.extend(one.mapped);
        let mut untold = |places: Vec<String>| {
            (places.into_iter())
                .filter(|place| told.insert(place.clone()))
                .count()
        };
        inapplicable.push((*program, untold(one.inapplicable)));
        left_out.push((*program, untold(one.left_out)));
    }
    if mapped.is_empty() {
        return Err(refused(nothing_mapped(&held)));
    }
    let mut warnings = Vec::new();
    for (program, count) in inapplicable.into_iter().filter(|&(_, count)| count > 0) {
        warnings.push(Warning::new(
            Loss::InapplicableOccurrences {
                archetype: traverse::start_archetype(program),
                count,
            },
            Location::default(),
        ));
    }
    for (program, count) in left_out.into_iter().filter(|&(_, count)| count > 0) {
        warnings.push(traverse::left_out_of(program, count));
    }
    let started: Vec<&str> = (held.iter())
        .flat_map(|(_, found)| found.iter().map(StartOccurrence::pointer))
        .collect();
    let mapping: Vec<&Program> = mapped.iter().map(|one| one.program).collect();
    warnings.extend(uncovered(composition.value(), &started, &mapping));
    Ok((mapped, warnings))
}

/// Returns the refusal of a run the engine refused, with no loss before it.
fn refused(source: EngineError) -> OperationError {
    OperationError::Mapping {
        source: Box::new(source),
        warnings: Vec::new(),
    }
}

/// Returns the occurrences among `found` that give a resource.
fn answering(found: &[StartOccurrence]) -> impl Iterator<Item = &StartOccurrence> {
    (found.iter()).filter(|one| one.is_about_patient() && one.is_admitted())
}

/// Refuses a composition in which two programs map one entry, or one of them an entry inside
/// that of the other: both resources would say the same thing.
///
/// # Errors
///
/// Returns [`OperationError::Select`] naming the two contexts.
fn refuse_shared(held: &[Held<'_>]) -> Result<(), OperationError> {
    for (place, (program, found)) in held.iter().enumerate() {
        for (other, beside) in held.iter().skip(place.saturating_add(1)) {
            let shared = answering(found).any(|one| {
                answering(beside).any(|two| {
                    within(one.pointer(), two.pointer()) || within(two.pointer(), one.pointer())
                })
            });
            if shared {
                return Err(OperationError::Select {
                    source: SelectError::ambiguous(
                        format!("one entry of the template `{}`", program.template().id()),
                        &[program, other],
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Returns whether the place `inner` is `outer` or lies in it (RFC 6901 JSON pointers).
pub(super) fn within(inner: &str, outer: &str) -> bool {
    inner
        .strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Returns why no occurrence in `held` maps.
fn nothing_mapped(held: &[Held<'_>]) -> EngineError {
    let context = (held.iter())
        .map(|(program, _)| program.context().as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut found = held.iter().flat_map(|(_, found)| found).peekable();
    if found.peek().is_some() && found.all(|one| !one.is_about_patient()) {
        EngineError::AnotherSubject { context }
    } else {
        EngineError::NotApplicable { context }
    }
}

/// Runs `program` over each of its occurrences in `named`.
///
/// # Errors
///
/// Returns [`OperationError::Mapping`] for an occurrence the program cannot map.
fn run<'set, T: Table + ?Sized>(
    program: &'set Program,
    named: &[StartOccurrence],
    (table, index): (&T, &WebTemplateIndex),
    composition: &CanonicalComposition,
    seams: &Seams<'_>,
    context: &CallContext,
) -> Result<Ran<'set>, OperationError> {
    let container = composition_uid(composition).map(identity::versioned_object_uid);
    let mut ran = Ran::default();
    for one in named {
        if !one.is_about_patient() {
            ran.left_out.push(one.pointer().to_owned());
            continue;
        }
        let sink = anchored(container.as_deref(), one.name());
        let run = match sink {
            Some(ref sink) => occurrence::to_fhir_at(
                program,
                table,
                index,
                composition,
                &seams.with_identities(sink),
                context,
                one,
            ),
            None => occurrence::to_fhir_at(program, table, index, composition, seams, context, one),
        };
        match run {
            Ok(mut outcome) => {
                if let Some(standing) = one.beside() {
                    outcome.warn(Warning::new(
                        Loss::Beside { standing },
                        Location::default().with_openehr(one.path()),
                    ));
                }
                ran.places.push(one.pointer().to_owned());
                ran.mapped.push(MappedOccurrence {
                    program,
                    positions: one.positions().to_vec(),
                    name: one.name().to_owned(),
                    outcome,
                });
            }
            Err(EngineError::NotApplicable { .. }) => {
                ran.inapplicable.push(one.pointer().to_owned());
            }
            Err(error) => return Err(refused(error)),
        }
    }
    Ok(ran)
}
