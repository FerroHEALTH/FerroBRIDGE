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

use fhirconnect::resolve::program::hierarchy::{Hierarchy, Split};
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;

use crate::facade::engine::entry::Entry;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;

use super::Refused;

/// Refuses the change of `entry` in `standing` for one resource when it answers
/// as more than one resource of `program`.
///
/// # Errors
///
/// Returns a `422` [`Refused`] that says how many it holds.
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
    let held = entry.held_at(standing, split.path()).len();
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
