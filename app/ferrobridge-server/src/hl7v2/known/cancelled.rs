// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter that its sender cancels.
//!
//! HL7 v2.5.1 §9.2.1.3 calls a document canceled when it "has been 'removed' from a patient's
//! record with no replacement", as one that was "erroneously created or assigned to the
//! incorrect patient". So its composition is deleted, which the CDR keeps the earlier versions
//! of, and the number remembers it, so that a late copy does not bring the letter back.

use std::net::SocketAddr;

use ferrobridge_hl7v2::parse::Message;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::{Settling, Unsettled, documents};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::{Ingest, Update};
use crate::hl7v2::Face;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::kept::{Place, Stored};
use crate::identity::document::Document;
use crate::identity::placed::Key;
use crate::identity::store::StoreError;

/// Why the record no longer holds the letter, as the version that deletes it says.
const BY_ITS_SENDER: &str = "cancelled by its sender (HL7 v2 TXA-19 CA)";

/// A letter that stands and that its sender cancels.
#[derive(Debug)]
pub(super) struct Cancelled {
    /// The EHR it stands in.
    ehr_id: EhrId,
    /// Its composition.
    container: HierObjectId,
    /// The version that was read of it, `None` for one that is deleted already.
    version: Option<String>,
    /// The template of the composition.
    template_id: String,
    /// The number it is known by.
    key: Key,
    /// What is remembered of it.
    record: Document,
}

impl Cancelled {
    /// Returns the cancel of the letter `update` is about, which is remembered as `record`
    /// under `key`.
    ///
    /// # Errors
    ///
    /// Returns [`Unsettled`] for a stored id that is none.
    pub(super) fn new(update: &Update, key: Key, record: Document) -> Result<Self, Unsettled> {
        let version = update.standing.as_ref();
        Ok(Self {
            ehr_id: update.binding.ehr(&update.id)?,
            container: update.binding.container(&update.id)?,
            version: version.map(|stands| stands.uid.value().to_owned()),
            template_id: update.binding.template_id.clone(),
            key,
            record,
        })
    }

    /// Returns `ingest` deleting the letter while it stands as it was read.
    pub(super) fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        ingest
            .with_withdrawals(self.ehr_id.clone(), vec![self.container.clone()])
            .withdrawn_at(self.version.clone())
            .withdrawn_for(BY_ITS_SENDER)
    }

    /// Remembers that the letter is cancelled.
    ///
    /// Answers `false` when another replica changed the row meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the row cannot be read or written.
    pub(super) async fn remember(self, facade: &Facade) -> Result<bool, StoreError> {
        documents::remember(facade, &self.key, self.record).await
    }
}

impl Settling<'_> {
    /// Whether the message cancels a letter that stands.
    #[must_use]
    pub const fn cancels(&self) -> bool {
        self.cancelled.is_some()
    }
}

impl Face {
    /// Deletes through `ingest` the letter that the message `sent` cancels, for one that stores
    /// nothing else, records that and remembers it. A letter somebody deleted already has only
    /// to be remembered.
    pub(in crate::hl7v2) async fn letter_cancelled(
        &self,
        known: &mut Settling<'_>,
        ingest: &Ingest<'_>,
        (place, message, peer): (Place, &Message, Option<SocketAddr>),
    ) -> Settled {
        let Some(letter) = known.cancelled.take() else {
            return Settled::Repeated;
        };
        let container = std::slice::from_ref(&letter.container);
        let withdrawn = match ingest.withdraw(&letter.ehr_id, container).await {
            Ok(withdrawn) => withdrawn,
            Err(refused) => return Settled::Refused(refused),
        };
        let versions = withdrawn.versions.iter();
        let versions = versions.map(|version| crate::audit::hl7v2::Imported {
            version: version.value(),
            template_id: &letter.template_id,
        });
        let stored = withdrawn.contribution.is_some().then(|| Stored {
            ehr_id: &letter.ehr_id,
            versions: versions.collect(),
        });
        if let Err(error) = self.record(place, message, peer, stored).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a cancelled letter is not acknowledged: its import record could not be stored");
            return Settled::Unrecorded;
        }
        match letter.remember(&self.facade).await {
            Ok(true) => Settled::Registered { untaken: 0 },
            Ok(false) => Settled::Unrecorded,
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a cancelled letter is not acknowledged: that it is cancelled could not be stored");
                Settled::Unrecorded
            }
        }
    }
}
