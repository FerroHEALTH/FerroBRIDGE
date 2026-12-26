// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answers to a message whose vaccination is not taken.

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};

use crate::hl7v2::vaccination;

/// What a person has to do about a changed vaccination.
pub(super) const VACCINATION_CHANGED: &str = "the sender changes a vaccination it sent before, and the record still holds it as it was: correct the record by hand";

/// What a person has to do about a deleted vaccination.
pub(super) const VACCINATION_DELETED: &str = "the sender deletes a vaccination it sent before, and the record still holds it: correct the record by hand";

/// Returns the answer to a message with `changed`, an RXA that changes or
/// deletes a vaccination sent before.
pub(super) fn of_vaccination(changed: vaccination::Changed) -> (Code, Vec<Error>) {
    let (segment, sequence, field) = changed.at();
    let text = match changed.change {
        vaccination::Change::Update => VACCINATION_CHANGED,
        vaccination::Change::Delete => VACCINATION_DELETED,
    };
    let location = Location::segment(segment, sequence).with_field(field);
    (
        Code::Error,
        vec![Error {
            severity: Severity::Error,
            locations: vec![location],
            code: ErrorCode::Application,
            text: String::from(text),
        }],
    )
}

/// Returns what the sender is told of the parts of a vaccination at `beside`,
/// each with the place of its RXA, which are stored where no query finds them by
/// their meaning.
pub(in crate::hl7v2) fn kept_as_text(beside: &[(usize, Location)]) -> Vec<Error> {
    beside
        .iter()
        .map(|(_, at)| Error {
            severity: Severity::Information,
            locations: vec![at.clone()],
            code: ErrorCode::Accepted,
            text: String::from(
                "this is kept as text with the vaccination, and cannot be searched by its meaning",
            ),
        })
        .collect()
}
