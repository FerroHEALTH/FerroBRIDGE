// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How an allergy the bridge stored stands in the record now: as the bridge wrote it,
//! as somebody else did, or not at all. No specification governs this: our own design.

use std::sync::Arc;

use http::StatusCode;

use super::allergies::ALLERGY;
use super::{Stands, Unsettled, stands};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::{Ingest, Update};
use crate::identity::allergy::Allergy;

/// How an allergy the bridge stored stands in the record.
pub(super) enum Latest {
    /// At the version the bridge wrote.
    Ours(Box<Update>, String),
    /// At another one.
    Another(Box<Update>, String),
    /// Nowhere.
    Gone,
}

impl Latest {
    /// Returns its composition, `None` when it is gone.
    pub(super) fn composition(&self) -> Option<String> {
        match self {
            Self::Ours(update, _) | Self::Another(update, _) => {
                Some(update.binding.versioned_object_uid.clone())
            }
            Self::Gone => None,
        }
    }
}

/// Returns how `one`, an allergy of a patient whose EHRs are `ehrs`, stands.
pub(super) async fn latest(
    facade: &Facade,
    ingest: &Ingest<'_>,
    one: &Allergy,
    ehrs: &[EhrId],
) -> Result<Latest, Unsettled> {
    let id = one.resource.as_deref().unwrap_or_default();
    let Stands::Here(mut update) = stands(facade, (ALLERGY, id), ehrs).await? else {
        return Ok(Latest::Gone);
    };
    let binding = &update.binding;
    let (ehr, container) = (binding.ehr(&update.id)?, binding.container(&update.id)?);
    match ingest.finished(&ehr, &container).await {
        Ok(Some(standing)) => {
            let version = standing.uid.value().to_owned();
            update.standing = Some(Arc::new(standing));
            Ok(if one.version.as_ref() == Some(&version) {
                Latest::Ours(update, version)
            } else {
                Latest::Another(update, version)
            })
        }
        Ok(None) => Ok(Latest::Gone),
        Err(refused) => match refused.status() {
            StatusCode::GONE | StatusCode::NOT_FOUND => Ok(Latest::Gone),
            // An author is still writing it, so it is no longer what the bridge wrote.
            StatusCode::CONFLICT => Ok(Latest::Another(
                update,
                one.version.clone().unwrap_or_default(),
            )),
            _ => Err(Unsettled::Upstream(refused)),
        },
    }
}
