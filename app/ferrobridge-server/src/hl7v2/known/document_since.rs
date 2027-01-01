// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What became of a document since a message last set it.
//!
//! The row of a document knows what its sender said last, and a client of the facade or of the
//! CDR can have changed it since. The sender is the authority on its own document, so the next
//! version it sends takes the place of what the other one wrote, and the sender and a person are
//! told. The version before still holds that. No specification governs this: our own design.

use std::sync::Arc;

use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::ehr::client::VersionedCompositionRevisionHistoryOutcome;

use super::Unsettled;
use crate::cdr::held::Stored;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::refusal::cdr_refusal;
use crate::facade::ingest::{Ingest, Update};
use crate::hl7v2::correction::overwritten::content;
use crate::identity::document::Document;
use crate::misfiled::carry::moved_from;

/// What became of a document since a message last set it.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Since {
    /// It stands as the message set it.
    Same,
    /// Somebody else changed it, up to this version.
    Changed(String),
    /// Nobody can tell whether somebody else wrote this version.
    Unclear(String),
}

/// Returns what became of `held`, the document `update` is about and the message cancels when
/// `is_cancel`, and has `update` follow the
/// version that was read, so that a later one is met when the message is stored.
///
/// # Errors
///
/// Returns the refusal of a CDR that does not answer.
pub(super) async fn since(
    facade: &Facade,
    ingest: &Ingest<'_>,
    held: &Document,
    (update, is_cancel): (&mut Update, bool),
) -> Result<Since, Unsettled> {
    let ehr = update.binding.ehr(&update.id)?;
    let container = update.binding.container(&update.id)?;
    let read = ingest.held_at(&ehr, (&container, None)).await;
    let Some(stands) = read.map_err(Unsettled::Upstream)? else {
        // What is deleted is refused where the message is stored. A cancel finds it done, by a
        // delivery of it whose answer was lost or by a person.
        return if is_cancel {
            before_it_went(facade, ingest, held, (&ehr, &container)).await
        } else {
            Ok(Since::Same)
        };
    };
    let stands = Arc::new(stands);
    update.standing = Some(Arc::clone(&stands));
    until((facade, ingest), held, (&ehr, &stands)).await
}

/// Returns what had become of `held` before the version `made`, which an earlier delivery of the
/// message in hand made of it.
///
/// # Errors
///
/// Returns the refusal of a CDR that does not answer.
pub(super) async fn since_before(
    facade: &Facade,
    ingest: &Ingest<'_>,
    held: &Document,
    (ehr, made): (&EhrId, &ObjectVersionId),
) -> Result<Since, Unsettled> {
    let number = made.version_tree_id().value().parse::<u64>();
    // NOTE: no specification governs this: our own design; a version on a branch is none the
    // bridge makes, so it legitimately has no number here.
    let Some(before) = (number.ok())
        .and_then(|number| number.checked_sub(1).filter(|number| *number > 0))
        .and_then(|number| numbered(made, number))
    else {
        return Ok(Since::Same);
    };
    let container = before.versioned_object_id();
    let read = ingest.held_at(ehr, (&container, Some(&before))).await;
    match read.map_err(Unsettled::Upstream)? {
        Some(stood) => until((facade, ingest), held, (ehr, &stood)).await,
        None => Ok(Since::Same),
    }
}

/// Returns what had become of `held` before its composition `container` was deleted.
///
/// # Errors
///
/// Returns the refusal of a CDR that does not answer.
async fn before_it_went(
    facade: &Facade,
    ingest: &Ingest<'_>,
    held: &Document,
    (ehr, container): (&EhrId, &HierObjectId),
) -> Result<Since, Unsettled> {
    let answered = facade.client().revision_history(ehr, container).await;
    let answered = answered.map_err(|error| Unsettled::Upstream(cdr_refusal(&error)))?;
    // NOTE: a composition without a history legitimately says nothing of a change.
    let VersionedCompositionRevisionHistoryOutcome::Ok { body, .. } = answered.outcome else {
        return Ok(Since::Same);
    };
    let number = |version: &ObjectVersionId| version.version_tree_id().value().parse::<u64>().ok();
    let versions = body.items.iter().map(|item| &item.version_id);
    match versions.max_by_key(|version| number(version)) {
        Some(last) => since_before(facade, ingest, held, (ehr, last)).await,
        None => Ok(Since::Same),
    }
}

/// Returns what had become of `held` when `stands` was its version.
///
/// # Errors
///
/// Returns the refusal of a CDR that does not answer.
async fn until(
    (facade, ingest): (&Facade, &Ingest<'_>),
    held: &Document,
    (ehr, stands): (&EhrId, &Stored),
) -> Result<Since, Unsettled> {
    let version = stands.uid.value().to_owned();
    let Some(set) = held.version.as_ref() else {
        let original = original_of(facade, ehr, &stands.uid).await?;
        return Ok(match original {
            Some(original) if is_the_last_of(held, &original) => Since::Same,
            _ => Since::Unclear(version),
        });
    };
    if *set == version {
        return Ok(Since::Same);
    }
    // NOTE: no specification governs this: our own design; a row whose version is no version id
    // says nothing of who changed the document, so it legitimately has none.
    let set = ObjectVersionId::new(set.as_str()).ok();
    let of_this = |set: &ObjectVersionId| {
        set.versioned_object_id().value() == stands.uid.versioned_object_id().value()
    };
    if !set.as_ref().is_some_and(of_this) {
        let copied = moved_from(facade.client(), ehr, &stands.uid).await;
        let copied = copied.map_err(|error| Unsettled::Upstream(cdr_refusal(&error)))?;
        let is_copy = copied.is_some_and(|copied| held.version.as_deref() == Some(copied.value()));
        return Ok(if is_copy {
            Since::Same
        } else {
            Since::Unclear(version)
        });
    }
    let said =
        |stored: &Stored| content(&openehr_its::json::to_canonical_value(&stored.composition));
    let container = stands.uid.versioned_object_id();
    let before = ingest.held_at(ehr, (&container, set.as_ref())).await;
    Ok(match before.map_err(Unsettled::Upstream)? {
        Some(before) if said(&before) == said(stands) => Since::Same,
        Some(_) => Since::Changed(version),
        None => Since::Unclear(version),
    })
}

/// Returns the version whose number says how often the document `stands` was written: that
/// version itself, or the one it is the copy of when it was moved. It is `None` for a later
/// version of a copy, whose number counts from the move.
///
/// # Errors
///
/// Returns the refusal of a CDR that does not answer.
async fn original_of(
    facade: &Facade,
    ehr: &EhrId,
    stands: &ObjectVersionId,
) -> Result<Option<ObjectVersionId>, Unsettled> {
    // NOTE: no specification governs this: our own design; who wrote a version with an id that
    // names no first one is for a person, so it legitimately has no original.
    let Some(first) = numbered(stands, 1) else {
        return Ok(None);
    };
    let copied = moved_from(facade.client(), ehr, &first).await;
    Ok(
        match copied.map_err(|error| Unsettled::Upstream(cdr_refusal(&error)))? {
            None => Some(stands.clone()),
            copied => copied.filter(|_| first.value() == stands.value()),
        },
    )
}

/// Returns the version `number` of the composition of `version`.
fn numbered(version: &ObjectVersionId, number: u64) -> Option<ObjectVersionId> {
    let (of, _) = version.value().rsplit_once("::")?;
    ObjectVersionId::new(format!("{of}::{number}")).ok()
}

/// Whether `version` is the one the last message about `held` set, for a row of an earlier
/// release, which names none: it holds what each message that made a version said.
fn is_the_last_of(held: &Document, version: &ObjectVersionId) -> bool {
    let count = held.before.len().saturating_add(1).to_string();
    version.version_tree_id().value() == count
}

#[cfg(test)]
mod tests {
    use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

    use super::is_the_last_of;
    use crate::identity::document::Document;
    use crate::identity::placed::Digest;

    #[test]
    fn a_row_of_an_earlier_release_knows_its_last_version_by_their_number() {
        let version = |number: u8| {
            let uid = format!("8849182c-82ad-4088-a07f-48ead4180515::cdr.example::{number}");
            ObjectVersionId::new(uid.as_str()).expect("the version uid is valid")
        };
        let held = Document {
            reference: String::from("document-1"),
            version: None,
            content: Digest::of(b"signed"),
            completion: None,
            availability: None,
            at: None,
            before: vec![Digest::of(b"dictated")],
        };
        assert!(is_the_last_of(&held, &version(2)));
        for other in [1, 3] {
            assert!(!is_the_last_of(&held, &version(other)), "{other}");
        }
    }
}
