// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the record says became of the order an update changes.
//!
//! A write is held against what it reads back as ([`super::meaning`]). For a
//! new order that is what this bridge wrote; for one the record holds already,
//! the later steps that name it decide its status, and they name it still when
//! its composition has a new version. So a plan a step completed is sent back
//! as `completed`, and one sent as `active` is refused, since it would read as
//! `completed` all the same.
//!
//! A plan the bridge writes has a `uid` of its own (RM Common 1.1.0,
//! `LOCATABLE.uid`), and an update keeps the one it has, so a step that names an
//! earlier version is of the same plan for certain, whatever else changed
//! ([`openehr_mapping_core::steps`]). No specification governs this: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "the uid of an order is written into its canonical JSON"
)]

use fhirconnect::engine::library::request;
use fhirconnect::engine::library::request::Standing;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::steps::Later;
use serde_json::Value;
use serde_json::json;

use super::Ingest;
use super::Provenance;
use super::Refused;
use super::binding::canonical_as;
use super::refusal::query_refusal;
use super::refusal::stored_identifier;
use super::replace::Part;
use super::replace::alone;
use super::revision::Revision;
use super::single::writing_under;
use crate::facade::engine::entry::{entry_named, entry_of};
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

/// Returns the `uid` of an order nobody wrote before.
#[expect(
    clippy::disallowed_methods,
    reason = "the uid names an order in the record and is no key of a table"
)]
fn new_uid() -> Value {
    json!({ "_type": "HIER_OBJECT_ID", "value": uuid::Uuid::new_v4().to_string() })
}

/// Returns `built` with a `uid` on the order `program` wrote into it: the one
/// `before` has, the order it takes the place of, and a new one otherwise.
///
/// `None` when nothing changes: the program reads no status from the steps of
/// the record, or it wrote no `INSTRUCTION`.
///
/// # Errors
///
/// Returns a `500` [`Refused`] when the entries of `built` cannot be named.
pub(super) fn identified(
    program: &Loaded,
    built: &CanonicalComposition,
    before: Option<&Value>,
) -> Result<Option<CanonicalComposition>, Refused> {
    if !request::reads_standing(program.program()) {
        return Ok(None);
    }
    let Some(entry) = entry_of(program.program(), program.index(), built)? else {
        return Ok(None);
    };
    let Some(mut item) = entry.item(built).cloned() else {
        return Ok(None);
    };
    let is_order = item.get("_type").and_then(Value::as_str) == Some("INSTRUCTION");
    let Some(members) = item.as_object_mut().filter(|_| is_order) else {
        return Ok(None);
    };
    let kept = before
        .and_then(|before| before.get("uid"))
        .filter(|uid| !uid.is_null());
    let uid = kept.cloned().unwrap_or_else(new_uid);
    members.insert(String::from("uid"), uid);
    Ok(entry.replaced(built, item))
}

impl Ingest<'_> {
    /// Returns what became of the order `revision` changes, as it reads once
    /// the change is committed.
    ///
    /// The record is asked only for a program that writes a status from it. An
    /// order without a `uid` that ended is answered as ended, and reads as
    /// unknown when the update changes its text: which of the two it will be is
    /// not known before the order is built.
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
        // Beside other content the composition stays the one of who wrote it.
        Ok(Standing {
            own: standing.own || alone(program, &composition, &entry)?,
            later: standing.later,
        })
    }

    /// Returns how `program` writes the entry at `position` of a Bundle: as the
    /// same update does alone, under the root its entry sits at and as the part
    /// of an entry it is ([`writing_under`]), with what became of the order it
    /// changes (`Ingest::order_under`). A create is written as it is.
    ///
    /// A message changes the results of a composition in its own way
    /// ([`super::nodes`]), so for one only the order is read.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the read of the standing composition, and those
    /// of [`writing_under`] and `Ingest::order_under`.
    pub(super) async fn writes_at(
        &self,
        program: &Loaded,
        position: usize,
        provenance: &Provenance,
    ) -> Result<(Loaded, Option<Part>, Standing), Refused> {
        let resource = *provenance == Provenance::EachResource;
        let update = self
            .updates
            .get(&position)
            .filter(|_| resource || request::reads_standing(program.program()));
        let Some(update) = update else {
            return Ok((program.clone(), None, just_written()));
        };
        let binding = &update.binding;
        let ehr_id = binding
            .ehr(&update.id)
            .map_err(|error| stored_identifier(&error))?;
        let container = binding
            .container(&update.id)
            .map_err(|error| stored_identifier(&error))?;
        let (latest, standing) = self.followed((&ehr_id, &container), update).await?;
        let revision = Revision {
            ehr_id: &ehr_id,
            container: &container,
            preceding: &latest,
            standing: &standing,
            entry_path: &binding.entry_path,
            withheld: false,
        };
        let (rooted, part) = if resource {
            writing_under(program, &revision)?
        } else {
            (program.clone(), None)
        };
        let order = self.order_under(&rooted, &revision).await?;
        Ok((rooted, part, order))
    }
}
