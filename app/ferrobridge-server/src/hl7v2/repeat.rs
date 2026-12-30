// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The key a received message is recognised by when it is sent again.
//!
//! No specification governs how a receiver recognises a repeat: our own
//! design.

use ferrobridge_hl7v2::parse::{Field, Message};

use crate::identity::IdError;
use crate::identity::message::{MessageKey, MessageSender};
use crate::identity::store::Store;
use crate::sources::document::Route;

/// What the digest of a message's content is taken for, so it meets no other
/// digest under the same key.
const CONTENT: &str = "hl7v2-message";

/// What the digest of a message as it arrived is taken for.
const ARRIVED: &str = "hl7v2-arrived";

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
            device: device(message),
        },
        control,
        &store.digest(CONTENT, &content(message)),
    )
}

/// Returns the device the first result that names one came from, its OBX-18 as
/// written: IHE's analyser profile gives the model in its first repetition and
/// the serial number in a later one (`PaLM` TF-2b §B.2).
fn device(message: &Message) -> Option<&str> {
    message
        .segments()
        .iter()
        .filter(|segment| segment.id() == "OBX")
        .filter_map(|segment| segment.field(18))
        .find(|field| field.is_valued())
        .map(Field::written)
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

/// Returns the digest of the message `bytes` as it arrived, without the fields
/// [`RESTAMPED`] names, in hexadecimal: also for a message that does not parse.
pub(super) fn digest_of(store: &dyn Store, bytes: &[u8]) -> String {
    written(&store.digest(ARRIVED, &unstamped(&String::from_utf8_lossy(bytes))))
}

/// Returns `digest` in hexadecimal.
pub(super) fn written(digest: &[u8]) -> String {
    digest
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect()
}

/// Returns `text` without the fields [`RESTAMPED`] names of its header.
fn unstamped(text: &str) -> String {
    let (header, rest) = text.split_once('\r').unwrap_or((text, ""));
    let Some(separator) = header.strip_prefix("MSH").and_then(|it| it.chars().next()) else {
        return text.to_owned();
    };
    // The separator is MSH-1 itself, so the piece at 1 is MSH-2.
    let fields: Vec<&str> = (1_usize..)
        .zip(header.split(separator))
        .map(|(position, field)| {
            if RESTAMPED.contains(&position) {
                ""
            } else {
                field
            }
        })
        .collect();
    format!("{}\r{rest}", fields.join(&separator.to_string()))
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{content, unstamped};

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
    fn a_message_as_it_arrived_differs_by_its_content_and_not_by_its_stamp() {
        let text = |time: &str, sequence: &str, value: &str| {
            format!(
                "MSH|^~\\&|LAB|NORTHLAB|||{time}||ORU^R01|1|P|2.4|{sequence}\rOBX|1|ST|Chol||{value}\r"
            )
        };
        let first = unstamped(&text("20260925143000", "7", "5.4"));
        assert_eq!(first, unstamped(&text("20260925150000", "8", "5.4")));
        assert_ne!(first, unstamped(&text("20260925143000", "7", "5.5")));
        assert!(
            first.contains("|ORU^R01|1|P|2.4|"),
            "the rest stays: {first}"
        );
        assert_eq!("PID|1", unstamped("PID|1"));
    }

    #[test]
    fn another_result_is_other_content() {
        assert_ne!(of("20260925143000", "5.4"), of("20260925143000", "5.5"));
    }
}
