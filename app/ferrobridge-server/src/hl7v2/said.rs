// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message says of one thing a later message can say again: the number
//! that names it, and a digest of its content.

use ferrobridge_hl7v2::parse::Segment;

use crate::identity::placed::{Digest, Issuer};
use crate::identity::store::Store;

/// Returns the first subcomponent of the component at `position` of the first
/// repetition of the field of `segment` at `field`.
#[must_use]
pub fn component(segment: &Segment, field: usize, position: usize) -> Option<&str> {
    segment
        .field(field)?
        .repetitions()
        .first()?
        .component(position)?
        .subcomponent(1)
}

/// Returns the position of each field of `segment` that holds something, with
/// its name and its written text.
///
/// An empty field is left out, since a sender may write the separators of the
/// fields it does not value or leave them away.
pub fn named(segment: &Segment) -> impl Iterator<Item = (usize, String)> + '_ {
    (1_usize..)
        .zip(segment.fields())
        .filter(|(_, field)| !field.written().is_empty())
        .map(|(position, field)| {
            let text = format!("{}-{position}={}", segment.id(), field.written());
            (position, text)
        })
}

/// Returns the digest of `parts` taken for `purpose`, each framed by its
/// length.
pub fn digest(
    store: &dyn Store,
    purpose: &str,
    parts: impl IntoIterator<Item: AsRef<str>>,
) -> Digest {
    let mut framed = String::new();
    for part in parts {
        let part = part.as_ref();
        framed.push_str(&part.len().to_string());
        framed.push(':');
        framed.push_str(part);
    }
    Digest::of(&store.digest(purpose, &framed))
}

/// Returns the entity identifier (`EI`) in the field of `segment` at
/// `position` with who gave it: its universal id, its namespace, or the sender.
#[must_use]
pub fn number<'a>(
    segment: &'a Segment,
    position: usize,
    (application, facility): (&'a str, &'a str),
) -> Option<(Issuer<'a>, &'a str)> {
    let part = |place| component(segment, position, place);
    let id = part(1)?;
    let issuer = match (part(2), part(3)) {
        (_, Some(universal)) => Issuer::Universal {
            id: universal,
            kind: part(4).unwrap_or_default(),
        },
        (Some(namespace), None) => Issuer::Namespace {
            id: namespace,
            facility,
        },
        (None, None) => Issuer::Sender {
            application,
            facility,
        },
    };
    Some((issuer, id))
}

/// Returns the field of `segment` at `position` as written, `None` for an empty one.
pub(super) fn valued(segment: &Segment, position: usize) -> Option<&str> {
    let field = segment.field(position).filter(|field| field.is_valued())?;
    Some(field.written())
}
