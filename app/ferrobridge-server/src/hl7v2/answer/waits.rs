// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answers around a message that is kept until its patient is registered.

use std::time::Duration;

use ferrobridge_hl7v2::ack::{Code, Error};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};

use super::{left_aside, one};

/// How a message settles that is kept, or that is about a kept one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Waits {
    /// The index does not know the patient, so the message is kept, this long.
    Kept(Duration),
    /// As much is kept as the site keeps, or as one sender may take of it.
    Full,
    /// The state store did not answer.
    Store,
    /// The kept message it is about is being stored at this moment.
    Busy,
    /// It withdraws a kept message, which is taken out.
    TakenOut,
    /// It is about a kept message that a person decides about.
    Undecided,
    /// The patient of this kept message differs from the one the index holds, in
    /// these fields of PID, or one of the two leaves them out.
    Unlike(Vec<usize>),
    /// The patient of this kept message could not be compared.
    Uncompared,
}

/// The reason code of a kept message whose patient is not surely the one the
/// index holds by the number.
pub(in crate::hl7v2) const UNLIKE: &str = "patient-differs";

/// Why a person decides about such a message. The fields follow it.
const UNLIKE_WHY: &str = "the number was unknown when the message came, and the patient the index holds by it now is not surely the one of the message: these fields differ, or the message or the index leaves them out, or the index cannot be asked for them ([identity_source] pdqm). Compare the message at its sender with the patient. Retry stores it for this patient, dismiss deletes it";

/// Why a kept message is looked at again later.
const UNCOMPARED: &str =
    "the patient index did not answer who has the number now: the bridge asks again";

/// What the sender reads of a kept message that is taken out.
const TAKEN_OUT: &str = "the message this one withdraws was still waiting for its patient: the receiver took it out, and nothing of it is in the record";

/// What the sender reads of a kept message that a person decides about.
const OF_KEPT: &str = "a message this one is about was still waiting for its patient: it is in no record and is no longer stored by itself, and a person decides about it. Of what this one names beside it the record is corrected by hand";

/// Why a message is not kept.
const FULL: &str = "the receiver knows no patient by this number yet and keeps no more messages, in all or of this sender ([hl7v2.waiting]): this one is not kept, send it again later";

/// Why nothing is done with a message.
const NO_STORE: &str = "the receiver could not reach the messages it keeps for patients who are not registered yet, so nothing of this one is stored: send it again later";

/// Why a message about a kept one is to come again.
const BUSY: &str = "the message this one is about waited for its patient and is being stored at this moment: send this one again in a minute";

/// Returns `period` in whole days, or in hours or minutes when it is none.
fn span(period: Duration) -> String {
    let seconds = period.as_secs();
    let (length, unit) = [(86_400, "day"), (3_600, "hour"), (60, "minute")]
        .into_iter()
        .find(|(length, _)| seconds >= *length && seconds.is_multiple_of(*length))
        .unwrap_or((1, "second"));
    let count = seconds.checked_div(length).unwrap_or(seconds);
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

impl Waits {
    /// Returns the reason code and the reason the failures queue gets, `None` for a
    /// kept message, whose entry is written with it, and for one that is accepted.
    pub(super) const fn reason(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Kept(_) | Self::TakenOut => None,
            Self::Full => Some(("waiting-full", FULL)),
            Self::Store => Some(("waiting-unstored", NO_STORE)),
            Self::Busy => Some(("waiting-busy", BUSY)),
            Self::Undecided => Some(("about-a-kept-message", OF_KEPT)),
            Self::Unlike(_) => Some((UNLIKE, UNLIKE_WHY)),
            Self::Uncompared => Some(("patient-not-compared", UNCOMPARED)),
        }
    }

    /// Returns the acknowledgment code and the errors it owes.
    ///
    /// A message that is taken out leaves nothing to do, so the one that withdraws
    /// it is accepted.
    // NOTE: HL7 v2.5.1 §2.9.2.2: AA is for a message processed "successfully", so a kept one is
    // AE (safe storage alone is CA, §2.9.3.2); AR is for a reason unrelated to the content.
    pub(super) fn answer(&self) -> (Code, Vec<Error>) {
        let number = Some(("PID", 3));
        let message = Some(("MSH", 10));
        let unknown = ErrorCode::UnknownKeyIdentifier;
        let application = ErrorCode::Application;
        match self {
            Self::Kept(retention) => {
                let text = format!(
                    "the receiver knows no patient by this number yet: the message is not in the record. The receiver keeps it for {} and stores it by itself once the patient is registered",
                    span(*retention)
                );
                one(Code::Error, number, unknown, text)
            }
            Self::Full => one(Code::Reject, number, unknown, FULL.to_owned()),
            Self::Store => one(Code::Reject, message, application, NO_STORE.to_owned()),
            Self::Busy => one(Code::Reject, message, application, BUSY.to_owned()),
            Self::TakenOut => {
                let at = Location::segment("MSH", 1).with_field(10);
                (Code::Accept, vec![left_aside(vec![at], TAKEN_OUT)])
            }
            Self::Undecided => one(Code::Error, message, application, OF_KEPT.to_owned()),
            Self::Unlike(fields) => {
                let of = |field: &usize| {
                    let at = Some(("PID", *field));
                    one(
                        Code::Error,
                        at,
                        ErrorCode::Application,
                        UNLIKE_WHY.to_owned(),
                    )
                    .1
                };
                (Code::Error, fields.iter().flat_map(of).collect())
            }
            Self::Uncompared => one(Code::Reject, number, application, UNCOMPARED.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ferrobridge_hl7v2::ack::{Code, Severity};

    use super::{Waits, span};

    #[test]
    fn a_period_is_told_in_its_largest_whole_unit() {
        let told = |seconds| span(Duration::from_secs(seconds));
        assert_eq!("7 days", told(7 * 86_400));
        assert_eq!("1 day", told(86_400));
        assert_eq!("36 hours", told(36 * 3_600));
        assert_eq!("90 seconds", told(90));
    }

    #[test]
    fn a_kept_message_is_never_accepted() {
        let (code, errors) = Waits::Kept(Duration::from_hours(168)).answer();
        assert_eq!(Code::Error, code, "AA would say that it is stored");
        assert_eq!(1, errors.len());
        assert!(errors.iter().all(|error| error.severity == Severity::Error
            && error.text.contains("not in the record")
            && error.text.contains("keeps it for 7 days")
            && error.text.is_ascii()));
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
