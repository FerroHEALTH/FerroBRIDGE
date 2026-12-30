// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What became of a document since a message last set it.
//!
//! The row of a document knows what its sender said last, and a client of the facade or of the
//! CDR can have changed it since. The sender is the authority on its own document, so the next
//! version it sends takes the place of what the other one wrote, and the sender and a person are
//! told. The version before still holds that. No specification governs this: our own design.

use std::sync::Arc;

use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::Unsettled;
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

/// Returns what became of `held`, the document `update` is about, and has `update` follow the
/// version that was read, so that a later one is met when the message is stored.
///
/// # Errors
///
/// Returns the refusal of a CDR that does not answer.
pub(super) async fn since(
    facade: &Facade,
    ingest: &Ingest<'_>,
    held: &Document,
    update: &mut Update,
) -> Result<Since, Unsettled> {
    let ehr = update.binding.ehr(&update.id)?;
    let container = update.binding.container(&update.id)?;
    let read = async |version: Option<&ObjectVersionId>| {
        let read = ingest.held_at(&ehr, (&container, version)).await;
        read.map_err(Unsettled::Upstream)
    };
    let Some(stands) = read(None).await? else {
        // What is deleted is refused where the message is stored.
        return Ok(Since::Same);
    };
    let version = stands.uid.value().to_owned();
    let stands = Arc::new(stands);
    update.standing = Some(Arc::clone(&stands));
    let Some(set) = held.version.as_ref() else {
        return Ok(if is_the_last_of(held, &stands.uid) {
            Since::Same
        } else {
            Since::Unclear(version)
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
        let copied = moved_from(facade.client(), &ehr, &stands.uid).await;
        let copied = copied.map_err(|error| Unsettled::Upstream(cdr_refusal(&error)))?;
        let is_copy = copied.is_some_and(|copied| held.version.as_deref() == Some(copied.value()));
        return Ok(if is_copy {
            Since::Same
        } else {
            Since::Unclear(version)
        });
    }
    let said = |stored: &crate::cdr::held::Stored| {
        content(&openehr_its::json::to_canonical_value(&stored.composition))
    };
    Ok(match read(set.as_ref()).await? {
        Some(before) if said(&before) == said(&stands) => Since::Same,
        Some(_) => Since::Changed(version),
        None => Since::Unclear(version),
    })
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
