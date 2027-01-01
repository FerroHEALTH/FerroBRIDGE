// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a whole withdrawal finds of a report that somebody marked as no longer valid for use.
//!
//! Its deletion makes nothing current again, so it goes through, unless somebody else wrote in
//! the report as well.

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_term::codes::VersionLifecycleState;

use super::overwritten::version_before;
use super::withdrawn::is_own;
use crate::cdr::held::Stored;
use crate::cdr::ids::EhrId;
use crate::facade::ingest::whose::Touch;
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
    Ok(held.is_some_and(|held| says_the_same(&held.composition, &standing.composition)))
}

/// Returns the latest version of `container` in `ehr_id` that a message follows with `what`, an
/// inactive one for the withdrawal of the whole report alone.
///
/// # Errors
///
/// Returns the refusal of an inactive version that would be changed, of a draft, and of the read.
pub(super) async fn followed(
    ingest: &Ingest<'_>,
    (ehr_id, container): (&EhrId, &HierObjectId),
    what: Touch,
) -> Result<Option<Stored>, Refused> {
    match what {
        Touch::Withdrawal => ingest.withdrawable(ehr_id, container).await,
        Touch::Change => ingest.finished(ehr_id, container).await,
    }
}

/// Whether both compositions say the same, whoever stored each and in whatever version.
fn says_the_same(one: &Composition, other: &Composition) -> bool {
    let named = Composition {
        uid: other.uid.clone(),
        composer: other.composer.clone(),
        ..one.clone()
    };
    named == *other
}
