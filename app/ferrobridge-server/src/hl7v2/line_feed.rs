// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A line feed after the carriage return of a segment, as a system that builds its messages as
//! text files writes one.
//!
//! HL7 v2.5.1 §2.5.4 ends a segment in a carriage return alone, and no implementer may change
//! that. So such a message is refused with the reason, unless the source of its sender says
//! that its segments end so ([`Mllp::line_feed_after_segment`]). Then the line feed is left out
//! before the message is read. A line feed anywhere else is a part of its field and stays.
//! Taking the second form for one source is our own design.
//!
//! [`Mllp::line_feed_after_segment`]: crate::sources::document::Mllp::line_feed_after_segment

use std::borrow::Cow;

use ferrobridge_hl7v2::ack::{self, Code, Error, Header, Severity, Stamp};
use ferrobridge_hl7v2::decode;
use ferrobridge_hl7v2::inbound::{self, Received};
use ferrobridge_hl7v2::parse::ErrorCode;
use ferrobridge_hl7v2::parse::structure::structure_for;

use crate::hl7v2::Routed;
use crate::hl7v2::exchange::charset_of;

/// What the sender of such a message is told when its source does not say that it writes one.
const REFUSED: &str = "a line feed follows the carriage return that ends a segment, and a segment ends in the carriage return alone (HL7 v2.5.1 2.5.4): sent again as it is, the message is refused again. Have the sender leave the line feed out, or set `line_feed_after_segment` in its source";

/// The end of a segment with the line feed after it.
const END: &[u8] = b"\r\n";

/// Whether a line feed follows the end of a segment of `message`.
pub(super) fn is_followed(message: &[u8]) -> bool {
    message.windows(END.len()).any(|pair| pair == END)
}

/// Returns `message` without the line feed after each carriage return.
fn without(message: &[u8]) -> Vec<u8> {
    let mut before = None;
    let mut kept = Vec::with_capacity(message.len());
    for byte in message {
        if !(*byte == b'\n' && before == Some(b'\r')) {
            kept.push(*byte);
        }
        before = Some(*byte);
    }
    kept
}

/// Returns the bytes of `message`, a message or a batch file `routed` so, as they are read:
/// without the line feed after each segment when its source says that its segments end so.
pub(super) fn read<'m>(message: &'m [u8], routed: &Result<Option<Routed>, ()>) -> Cow<'m, [u8]> {
    match routed {
        Ok(Some(routed)) if routed.mllp().line_feed_after_segment && is_followed(message) => {
            Cow::Owned(without(message))
        }
        _ => Cow::Borrowed(message),
    }
}

/// Receives the bytes of one `message` that is `routed` so, in the character set of its source
/// ([`inbound::receive`]).
///
/// One with a line feed after a segment, from a source that does not say so, is answered `AR`
/// with that reason.
pub(super) fn receive(
    message: &[u8],
    routed: &Result<Option<Routed>, ()>,
    stamp: Stamp<'_>,
) -> Received {
    let says_so = matches!(routed, Ok(Some(routed)) if routed.mllp().line_feed_after_segment);
    if !says_so && is_followed(message) {
        let errors = vec![Error {
            severity: Severity::Error,
            locations: Vec::new(),
            code: ErrorCode::Application,
            text: String::from(REFUSED),
        }];
        // The header can hold a letter that only its character set reads.
        let reply = match decode::decode(message, charset_of(routed)) {
            Ok(decoded) => Header::from_text(&decoded.text).and_then(|header| {
                ack::encoded(&header, Code::Reject, &errors, stamp, decoded.charset).ok()
            }),
            Err(_) => ack::reject_frame(message, REFUSED, stamp),
        };
        if let Some(reply) = reply {
            return Received::Answered {
                code: Code::Reject,
                errors,
                reply,
            };
        }
    }
    inbound::receive(
        &read(message, routed),
        charset_of(routed),
        structure_for,
        stamp,
    )
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::inbound::Received;

    use super::{is_followed, receive, without};
    use crate::hl7v2::stamped::Stamped;

    #[test]
    fn a_header_outside_ascii_is_told_of_the_line_feed_too() {
        let message = "MSH|^~\\&|LAB|Z\u{dc}RICH|EHR|CLINIC|20260925143000+0200||ORU^R01^ORU_R01|MSG-1|P|2.5.1||||||UNICODE UTF-8\r\nPID|1\r\n";
        let stamped = Stamped::now();
        let received = receive(message.as_bytes(), &Ok(None), stamped.stamp());
        let Received::Answered { reply, .. } = received else {
            panic!("the message is refused");
        };
        let reply = String::from_utf8(reply).expect("the answer is UTF-8");
        assert!(reply.contains("\rMSA|AR|MSG-1"), "{reply}");
        assert!(reply.contains("line_feed_after_segment"), "{reply}");
    }

    #[test]
    fn a_line_feed_after_a_segment_is_left_out_and_one_inside_a_field_stays() {
        let message = b"MSH|^~\\&|LAB\r\nNTE|1||one\ntwo\r\nNTE|2||\nthree\r";
        assert!(is_followed(message));
        assert_eq!(
            b"MSH|^~\\&|LAB\rNTE|1||one\ntwo\rNTE|2||\nthree\r".as_slice(),
            without(message).as_slice()
        );
    }

    #[test]
    fn one_line_feed_is_left_out_and_a_second_one_stays() {
        assert_eq!(
            b"MSH|a\r\nPID|1\r".as_slice(),
            without(b"MSH|a\r\n\nPID|1\r").as_slice(),
            "an empty line is no end of a segment"
        );
    }

    #[test]
    fn a_line_feed_inside_a_field_is_no_end_of_a_segment() {
        assert!(!is_followed(b"MSH|a\rNTE|1||one\ntwo\r"));
    }
}
