// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the record says became of the order an update changes.
//!
//! A write is held against what it reads back as ([`super::meaning`]). For a
//! new order that is what this bridge wrote; for one the record holds already,
//! the later steps that name it decide its status, and they name it still when
//! its composition has a new version. So a plan a step completed is sent back
//! as `completed`, and one sent as `active` is refused, since it would read as
//! `completed` all the same. No specification governs this: our own design.

use fhirconnect::engine::library::request;
use fhirconnect::engine::library::request::Standing;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_mapping_core::steps::Later;

use super::Ingest;
use super::Refused;
use super::Revision;
use super::binding::canonical_as;
use super::refusal::query_refusal;
use super::refusal::stored_identifier;
use crate::facade::engine::entry::{entries_of, entry_named};
use crate::facade::orders::Orders;
use crate::facade::programs::Loaded;

/// Returns what became of an order that is written a moment ago, here: no step
/// can name it yet.
pub(crate) fn just_written() -> Standing {
    Standing {
        own: true,
        later: vec![Later::NoneFound],
    }
}

impl Ingest<'_> {
    /// Returns what became of the order `revision` changes, as it reads once
    /// the change is committed.
    ///
    /// The record is asked only for a program that writes a status from it.
    ///
    /// # Errors
    ///
    /// Returns a `500` [`Refused`] for a standing composition that does not
    /// read, or whose entries cannot be named, and the refusal of the status
    /// table, a `502`, for a CDR that does not say what became of the order.
    pub(super) async fn order_under(
        &self,
        program: &Loaded,
        revision: &Revision<'_>,
    ) -> Result<Standing, Refused> {
        if !request::reads_standing(program.program()) {
            return Ok(just_written());
        }
        let index = program.index();
        let composition = canonical_as(revision.standing, index.template_id(), index.generation())?;
        let entry = entry_named(program.program(), index, &composition, revision.entry_path)?;
        let Some(entry) = entry else {
            return Ok(just_written());
        };
        let orders = Orders::answered(
            &self.settings.system_id,
            &self.client,
            program.program(),
            &[(revision.ehr_id, revision.preceding)],
        )
        .await
        .map_err(|error| query_refusal(&error))?;
        let standing = orders.standing(&composition, revision.preceding, &entry);
        // An order alone in its composition is replaced with the whole of it, by one written here.
        let alone = entries_of(program.program(), index, &composition)?.len() <= 1;
        Ok(Standing {
            own: alone || standing.own,
            later: standing.later,
        })
    }

    /// Returns what became of the order the entry at `position` of a Bundle
    /// changes, as `Ingest::order_under` does; of one it creates, what
    /// [`just_written`] says.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the read of the standing composition, and those
    /// of `Ingest::order_under`.
    pub(super) async fn order_at(
        &self,
        program: &Loaded,
        position: usize,
    ) -> Result<Standing, Refused> {
        let update = self
            .updates
            .get(&position)
            .filter(|_| request::reads_standing(program.program()));
        let Some(update) = update else {
            return Ok(just_written());
        };
        let binding = &update.binding;
        let ehr_id = binding
            .ehr(&update.id)
            .map_err(|error| stored_identifier(&error))?;
        let container = binding
            .container(&update.id)
            .map_err(|error| stored_identifier(&error))?;
        let (latest, standing) = self
            .read(&ehr_id, &UidBasedId::HierObjectId(container.clone()))
            .await?;
        // NOTE: a version the CDR does not name is refused where the update follows it.
        let Some(latest) = latest else {
            return Ok(just_written());
        };
        self.order_under(
            program,
            &Revision {
                ehr_id: &ehr_id,
                container: &container,
                preceding: &latest,
                standing: &standing,
                entry_path: &binding.entry_path,
            },
        )
        .await
    }
}
