// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answers around a message that is kept until its patient is registered.

use std::time::Duration;

use ferrobridge_hl7v2::ack::{Code, Error};
use ferrobridge_hl7v2::parse::ErrorCode;

use super::one;

/// How a message settles that is kept, or that is about a kept one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Waits {
    /// The index does not know the patient, so the message is kept, this long.
    Kept(Duration),
    /// As much is kept as the site keeps, or as one sender may take of it.
    Full,
    /// The state store did not answer.
    Store,
    /// It is kept already, and a person decides about it.
    Held,
    /// It was kept, and a person or the end of its time took it out.
    Ended,
    /// It is about a kept message, and a person decides about both.
    About,
    /// The kept message it is about is being stored at this moment.
    Busy,
    /// The patient of this kept message differs from the one the index holds, in
    /// these fields of PID, or one of the two leaves them out.
    Unlike(Vec<usize>),
    /// The patient of this kept message could not be compared.
    Uncompared,
}

/// The reason code of a kept message whose patient is not surely the one the
/// index holds by the number.
pub(crate) const UNLIKE: &str = "patient-differs";

/// Why a person decides about such a message. The fields follow it.
const UNLIKE_WHY: &str = "the number was unknown when the message came, and the patient the index holds by it now is not surely the one of the message: these fields differ, or the message or the index leaves them out, or the index cannot be asked for them ([identity_source] pdqm). Compare the message at its sender with the patient. Retry stores it for this patient, dismiss deletes it";

/// Why a kept message is looked at again later.
const UNCOMPARED: &str =
    "the patient index did not answer who has the number now: the bridge asks again";

/// What is said of a message that is kept and comes again.
const HELD: &str = "the receiver keeps this message already: it is in no record, and a person decides whether it is stored";

/// What is said of a message that was taken out and comes again.
const ENDED: &str = "the receiver kept this message and took it out, since a person dismissed it, its patient was erased, or nobody decided about it in time: it is not stored. If it is right, send it as a new message with a number (MSH-10) of its own";

/// What is said of a message about a kept one.
const ABOUT: &str = "a message about the same order, document or vaccination is kept, since its patient was unknown: it is in no record, and neither is this one. A person decides whether the kept one is stored: send this one again after that";

/// Why a message is not kept.
const FULL: &str = "the receiver knows no patient by this number yet and keeps no more messages, in all or of this sender ([hl7v2.waiting]): this one is not kept, send it again later";

/// Why nothing is done with a message.
const NO_STORE: &str = "the receiver could not reach the messages it keeps for patients who are not registered yet, so nothing of this one is stored: send it again later";

/// Why a message about a kept one is to come again.
const BUSY: &str = "the message this one is about waited for its patient and is being stored at this moment: send this one again in a minute";

impl Waits {
    /// Returns the reason code and the reason the failures queue gets, `None` for a
    /// kept message, whose entry is written with it.
    pub(super) const fn reason(&self) -> Option<(&'static str, &'static str)> {
        Some(match self {
            Self::Kept(_) => return None,
            Self::Full => ("waiting-full", FULL),
            Self::Store => ("waiting-unstored", NO_STORE),
            Self::Held => ("waiting-for-a-person", HELD),
            Self::Ended => ("waiting-ended", ENDED),
            Self::About => ("about-a-kept-message", ABOUT),
            Self::Busy => ("waiting-busy", BUSY),
            Self::Unlike(_) => (UNLIKE, UNLIKE_WHY),
            Self::Uncompared => ("patient-not-compared", UNCOMPARED),
        })
    }

    /// Returns the acknowledgment code and the errors it owes.
    // NOTE: HL7 v2.5.1 §2.9.2.2: AA is for a message processed "successfully", so a kept one is
    // AE (safe storage alone is CA, §2.9.3.2); AR is for a reason unrelated to the content.
    pub(super) fn answer(&self) -> (Code, Vec<Error>) {
        let number = ("PID", 3);
        let message = ("MSH", 10);
        let (code, at, error) = match self {
            Self::Kept(_) => (Code::Error, number, ErrorCode::UnknownKeyIdentifier),
            Self::Full => (Code::Reject, number, ErrorCode::UnknownKeyIdentifier),
            Self::Uncompared => (Code::Reject, number, ErrorCode::Application),
            Self::Store | Self::Busy => (Code::Reject, message, ErrorCode::Application),
            Self::Held | Self::Ended | Self::About => {
                (Code::Error, message, ErrorCode::Application)
            }
            Self::Unlike(fields) => {
                let of = |field: &usize| {
                    let (at, why) = (Some(("PID", *field)), UNLIKE_WHY.to_owned());
                    one(Code::Error, at, ErrorCode::Application, why).1
                };
                return (Code::Error, fields.iter().flat_map(of).collect());
            }
        };
        let text = match self {
            Self::Kept(retention) => format!(
                "the receiver does not know yet that the patient of this number is the one of the message: the message is not in the record. The receiver keeps it for {} hours from its first delivery, and stores it once a patient with the same name and birth date is found by the number",
                retention.as_secs().div_ceil(3_600)
            ),
            _ => self.reason().map_or("", |(_, why)| why).to_owned(),
        };
        one(code, Some(at), error, text)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ferrobridge_hl7v2::ack::{Code, Severity};

    use super::Waits;

    #[test]
    fn a_message_that_is_in_no_record_is_never_accepted() {
        let kept = Waits::Kept(Duration::from_hours(168));
        for waits in [kept, Waits::Held, Waits::Ended, Waits::About] {
            let (code, errors) = waits.answer();
            assert_eq!(Code::Error, code, "AA would say that it is stored");
            assert_eq!(1, errors.len());
            assert!(
                errors
                    .iter()
                    .all(|error| error.severity == Severity::Error && error.text.is_ascii())
            );
        }
    }

    #[test]
    fn a_message_that_is_not_kept_is_asked_for_again() {
        for why in [Waits::Full, Waits::Store, Waits::Busy] {
            let (code, errors) = why.answer();
            assert_eq!(Code::Reject, code);
            assert!(errors.iter().all(|error| error.text.contains("again")));
        }
    }
}
