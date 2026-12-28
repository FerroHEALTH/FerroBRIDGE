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
//! record. A laboratory entry can hold the reports of two laboratories, each an event,
//! and does not say so ([`fhirconnect::engine::traverse::groups::Unnamed`]): it is
//! replaced only by what holds all the results that stand there. No specification
//! governs such an update: our own design.

use fhirconnect::engine::identity::ROOT_PATH;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::groups::leaves_out;
use fhirconnect::engine::traverse::occurrence::occurrences;
use fhirconnect::resolve::program::hierarchy::{Hierarchy, Split};
use fhirconnect::resolve::program::target::OpenehrTarget;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::{CanonicalComposition, RmPosition};

use crate::facade::engine::entry::{Entry, EntryError, entry_of};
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

/// Refuses the update of `entry` in `standing`, the version `version`, by the one of
/// `built` where the record does not say which of its groups of results the report
/// is, and the update leaves out an event or a result that stands there: it may be of
/// the report of another laboratory.
///
/// A resource that maps to the whole composition speaks for all of it.
///
/// # Errors
///
/// Returns a `422` [`Refused`] that names the composition, and the refusal of a
/// composition whose entries cannot be named.
pub(super) fn refuse_left_out(
    program: &Loaded,
    (standing, entry, version): (&CanonicalComposition, &Entry, &ObjectVersionId),
    built: &CanonicalComposition,
) -> Result<(), Refused> {
    if entry.unnamed_events().is_none() || entry.identity_path() == ROOT_PATH {
        return Ok(());
    }
    let sent = entry_of(program.program(), program.index(), built)?;
    let sent = sent.as_ref().and_then(|entry| entry.item(built));
    let is_whole = entry
        .item(standing)
        .zip(sent)
        .is_none_or(|(stood, sent)| !leaves_out(stood, sent));
    if is_whole {
        return Ok(());
    }
    Err(Refused::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(IssueType::NotSupported).diagnosing(format!(
            "the entry of the record holds results that this {} leaves out, and it does not say whether they are of another report, such as one of another laboratory. The update would take them out of the record, so nothing is changed. Read the composition {} in the CDR, and have the application that wrote it change the record",
            program.program().resource().as_str(),
            version.value()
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
        .find(|occurrence| occurrence.name() == entry.identity_path())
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
