// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which document messages the face takes.
//!
//! Eleven events carry a document or say what became of one (HL7 v2.5.1 §9.5),
//! and several share one structure: a replacement (T10) looks like a new document
//! (T02). Stored as one, it would stand beside the document it replaces, so an
//! event the face cannot carry out refuses the message.

use ferrobridge_hl7v2::parse::Message;

/// The event of a new document with its content (HL7 v2.5.1 §9.5.2).
const NEW: &str = "T02";

/// Returns the event of a document `message` that is no new document with its
/// content: MSH-9.2, empty when it names none.
#[must_use]
pub fn other_event(message: &Message) -> Option<&str> {
    if message.message_type(1) != Some("MDM") {
        return None;
    }
    let event = message.message_type(2).unwrap_or_default();
    (event != NEW).then_some(event)
}

/// Returns what `event` says of a document, for a person who has to act on it.
///
/// The words are those of HL7 table 0003.
#[must_use]
pub fn meaning(event: &str) -> &'static str {
    match event {
        "T01" => "it announces a document without its content",
        "T03" => "it changes the status of a document",
        "T04" => "it changes the status of a document and carries its content",
        "T05" => "it announces an addendum without its content",
        "T06" => "it carries an addendum to a document",
        "T07" => "it announces an edited document without its content",
        "T08" => "it carries an edited document",
        "T09" => "it announces a replacement without its content",
        "T10" => "it carries the replacement of a document",
        "T11" => "it cancels a document",
        _ => "its event is none this receiver knows",
    }
}
