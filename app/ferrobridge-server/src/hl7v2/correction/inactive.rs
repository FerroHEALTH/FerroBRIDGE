// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a whole withdrawal finds of a report that somebody marked as no longer valid for use.
//!
//! Its deletion makes nothing current again, so it goes through, unless somebody else wrote in
//! the report as well.

use openehr_rm::v1_2::composition::composition::Composition;
use openehr_term::codes::VersionLifecycleState;
use serde_json::Value;

use super::overwritten::version_before;
use super::withdrawn::is_own;
use crate::cdr::held::Stored;
use crate::cdr::ids::EhrId;
use crate::facade::ingest::{Ingest, Refused};
use crate::identity::result::Report;

/// Whether `standing`, the latest version of the composition of `report` in `ehr_id`, holds what
/// the bridge alone wrote: it is its own, or an inactive one with the same content that follows
/// its own.
///
/// # Errors
///
/// Returns the CDR's refusal of a read.
pub(super) async fn is_as_written(
    ingest: &Ingest<'_>,
    (ehr_id, report): (&EhrId, &Report),
    standing: &Stored,
) -> Result<bool, Refused> {
    if is_own(ingest, (ehr_id, report), &standing.uid).await? {
        return Ok(true);
    }
    if standing.state != VersionLifecycleState::Inactive {
        return Ok(false);
    }
    // NOTE: no specification governs this: our own design; only the version right before is asked,
    // so after any other change by somebody else a person decides.
    let Some(before) = version_before(&standing.uid) else {
        return Ok(false);
    };
    if !is_own(ingest, (ehr_id, report), &before).await? {
        return Ok(false);
    }
    let container = before.versioned_object_id();
    let held = ingest.held_at(ehr_id, (&container, Some(&before))).await?;
    Ok(held.is_some_and(|held| content(&held.composition) == content(&standing.composition)))
}

/// Returns what `composition` says, without its version and without who stored it.
fn content(composition: &Composition) -> Value {
    let mut content = openehr_its::json::to_canonical_value(composition);
    if let Some(members) = content.as_object_mut() {
        members.remove("uid");
        members.remove("composer");
    }
    content
}
