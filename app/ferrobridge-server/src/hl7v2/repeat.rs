// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The key a received message is recognised by when it is sent again.
//!
//! No specification governs how a receiver recognises a repeat: our own
//! design.

use ferrobridge_hl7v2::parse::Message;

use crate::identity::IdError;
use crate::identity::message::{MessageKey, MessageSender};
use crate::identity::store::Store;
use crate::sources::document::Route;

use super::origin;

/// What the digest of a message's content is taken for, so it meets no other
/// digest under the same key.
const CONTENT: &str = "hl7v2-message";

/// The MSH fields a sender may write anew when it sends one message again:
/// its date and time (MSH-7) and its sequence number (MSH-13).
const RESTAMPED: [usize; 2] = [7, 13];

/// Returns the key of `message`, of `message_type` and numbered `control`,
/// which arrived on `route`.
///
/// The route names one sender of one source. The device is the first one an
/// OBX-18 names, whatever the source's origin.
///
/// # Errors
///
/// Returns [`IdError`] when a part of the key carries a control character.
pub(super) fn key_of(
    message: &Message,
    (message_type, control): (&str, &str),
    route: &Route,
    store: &dyn Store,
) -> Result<MessageKey, IdError> {
    MessageKey::new(
        message_type,
        MessageSender {
            application: &route.sending_application,
            facility: &route.sending_facility,
            device: origin::equipment(message),
        },
        control,
        &store.digest(CONTENT, &content(message)),
    )
}

/// Returns the content of `message` as its sender wrote it, without the
/// fields [`RESTAMPED`] names.
fn content(message: &Message) -> String {
    let mut text = String::new();
    for segment in message.segments() {
        text.push_str(segment.id());
        for (position, field) in (1_usize..).zip(segment.fields()) {
            text.push('\u{1f}');
            if segment.id() != "MSH" || !RESTAMPED.contains(&position) {
                text.push_str(field.written());
            }
        }
        text.push('\r');
    }
    text
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::content;

    /// Returns the content of a message with `time` in MSH-7 and `value` in
    /// OBX-5.
    fn of(time: &str, value: &str) -> String {
        let text =
            format!("MSH|^~\\&|LAB|NORTHLAB|||{time}||ORU^R01|1|P|2.4\rOBX|1|ST|Chol||{value}\r");
        content(
            &lex(&text, Charset::Ascii)
                .expect("the message lexes")
                .message,
        )
    }

    #[test]
    fn a_message_stamped_anew_has_the_same_content() {
        assert_eq!(of("20260925143000", "5.4"), of("20260925150000", "5.4"));
    }

    #[test]
    fn another_result_is_other_content() {
        assert_ne!(of("20260925143000", "5.4"), of("20260925143000", "5.5"));
    }
}
