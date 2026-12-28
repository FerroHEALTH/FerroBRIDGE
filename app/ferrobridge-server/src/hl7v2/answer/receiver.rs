// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answers to a message that is not taken for a reason of the receiver's own.

use ferrobridge_hl7v2::ack::{Code, Error};
use ferrobridge_hl7v2::parse::ErrorCode;

use super::{Settled, one};

/// What a person has to do about the messages of a paused source.
pub(super) const PAUSED: &str = "the source of this sender is paused at this receiver: send the message again when it is served again";

/// Returns the answer to a message that `settled` for a reason of the receiver's
/// own, which says nothing about its content.
// NOTE: HL7 v2.5.1 §2.9.2.2: a message that fails "for reasons unrelated to its content or format"
// is an AR, since the same message can most likely be accepted later, so the sender keeps it.
pub(super) fn of_receiver(settled: &Settled) -> (Code, Vec<Error>) {
    let text = match settled {
        Settled::Routes => "the receiver's routes could not be read; send the message again",
        Settled::SwitchedOff => "the receiver is switched off; send the message again later",
        Settled::Paused => PAUSED,
        Settled::TableMaps => {
            "the receiver cannot translate codes yet; send the message again later"
        }
        Settled::PatientBusy => {
            "another message about this patient is still being stored; send this message again"
        }
        Settled::Unrecorded => "the message could not be recorded in the audit trail",
        _ => {
            "the receiver could not read or write its own store of patients and results; send the message again"
        }
    };
    one(
        Code::Reject,
        None,
        ErrorCode::Application,
        String::from(text),
    )
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::ack::Code;

    use crate::hl7v2::answer::{Settled, acknowledgment, reason};

    #[test]
    fn a_reason_of_the_receiver_s_own_is_ar() {
        for settled in [
            Settled::Routes,
            Settled::SwitchedOff,
            Settled::Paused,
            Settled::TableMaps,
            Settled::Unrecorded,
            Settled::Unstored,
            Settled::PatientBusy,
        ] {
            let (code, errors) = acknowledgment(&settled);
            assert_eq!((Code::Reject, 1), (code, errors.len()), "{settled:?}");
        }
    }

    #[test]
    fn a_paused_source_has_a_reason_of_its_own() {
        let code = |settled| reason(&settled).map(|(code, _)| code);
        assert_eq!(Some("source-paused"), code(Settled::Paused));
        assert_eq!(None, code(Settled::Sender));
    }
}
