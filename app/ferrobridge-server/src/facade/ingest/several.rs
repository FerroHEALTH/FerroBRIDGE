// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An entry that answers as more than one resource, which no change to one of
//! them may replace or withdraw.
//!
//! A `hierarchy.split` makes each occurrence of a path in one entry a resource
//! of its own (FHIRconnect v1.0.0
//! `types-of-mappings/concept-type/HierarchyMappings.adoc`, §split): the devices
//! of one type stand in one entry. A resource maps back to a whole entry, which
//! holds that one alone, so replacing the entry would take the others out of the
//! record. No specification governs such an update: our own design.

use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::occurrence::occurrences;
use fhirconnect::resolve::program::hierarchy::{Hierarchy, Split};
use fhirconnect::resolve::program::target::OpenehrTarget;
use http::StatusCode;
use openehr_mapping_core::composition::{CanonicalComposition, RmPosition};

use crate::facade::engine::entry::{Entry, EntryError};
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;

use super::Refused;

/// A committed entry that gives several resources, such as the medicines of one
/// order, each with an id of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Several {
    /// The context of the program that gives them.
    pub context: String,
    /// The composition as the CDR stored it.
    pub composition: CanonicalComposition,
    /// The entry of it.
    pub entry: Entry,
}

/// Refuses the change of `entry` in `standing` for one resource when it answers
/// as more than one resource of `program`.
///
/// # Errors
///
/// Returns a `422` [`Refused`] that says how many it holds, and a `500` when they
/// cannot be counted: what is not counted is not replaced.
pub(super) fn refuse(
    program: &Loaded,
    entry: &Entry,
    standing: &CanonicalComposition,
) -> Result<(), Refused> {
    let hierarchy = program.program().hierarchy();
    let Some(split) = hierarchy
        .filter(|hierarchy| hierarchy.split_fhir().and_then(Split::create).is_some())
        .and_then(Hierarchy::openehr)
    else {
        return Ok(());
    };
    let held = counted(program, entry, split, standing)
        .map_err(EntryError::Engine)?
        .ok_or_else(|| {
            Refused::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception).diagnosing(
                    "the resources of the entry cannot be counted, so nothing is changed",
                ),
            )
        })?;
    if held <= 1 {
        return Ok(());
    }
    Err(Refused::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(IssueType::NotSupported).diagnosing(format!(
            "one entry of the record holds {held} {} resources, and changing or withdrawing this one would take the others with it, so nothing is changed",
            program.program().resource().as_str()
        )),
    ))
}

/// Counts the occurrences of `split` that `entry` holds in `standing`, by the
/// positions the engine's own walk gives it, and `None` when that walk does not
/// find the entry.
fn counted(
    program: &Loaded,
    entry: &Entry,
    split: &OpenehrTarget,
    standing: &CanonicalComposition,
) -> Result<Option<usize>, EngineError> {
    let (mapping, index) = (program.program(), program.index());
    let found = occurrences(mapping, &fhir_types::r4::schema::SCHEMAS, index, standing)?;
    let Some(own) = found
        .iter()
        .find(|occurrence| occurrence.path() == entry.identity_path())
    else {
        return Ok(None);
    };
    let position = |place: u32| {
        RmPosition::new(place).map_err(|source| EngineError::Position {
            mapping: String::from(mapping.context().as_str()),
            source,
        })
    };
    let mut at = own
        .positions()
        .iter()
        .map(|place| position(*place))
        .collect::<Result<Vec<_>, _>>()?;
    let mut held = 0;
    for place in 1.. {
        at.push(position(place)?);
        let there =
            index
                .holds(standing, split.node(), &at)
                .map_err(|source| EngineError::Template {
                    mapping: String::from(mapping.context().as_str()),
                    node: String::from(split.node().aql_path().as_str()),
                    source: Box::new(source),
                })?;
        if !there {
            break;
        }
        at.pop();
        held += 1;
    }
    Ok(Some(held))
}
