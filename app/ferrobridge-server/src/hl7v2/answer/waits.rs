// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answer to a message whose patient is not registered yet.

use std::time::Duration;

use ferrobridge_hl7v2::ack::{Code, Error};
use ferrobridge_hl7v2::parse::ErrorCode;

use super::one;
use crate::hl7v2::waiting::{Unkept, Why};

/// Returns the answer to a message that is kept for `retention` since it waits
/// for `why`.
// NOTE: HL7 v2.5.1 §2.9.2.2: AA is for a message processed "successfully", so a kept one is AE;
// safe storage alone is CA, of the enhanced mode (§2.9.3.2).
pub(super) fn of_kept(why: Why, retention: Duration) -> (Code, Vec<Error>) {
    let code = ErrorCode::UnknownKeyIdentifier;
    one(Code::Error, Some(("PID", 3)), code, why.told(retention))
}

/// Returns the answer to a message that would wait and is not kept, for `why`.
// NOTE: HL7 v2.5.1 §2.9.2.2: what the receiver cannot keep is unrelated to the content, so AR,
// and the sender sends the message again.
pub(super) fn of_unkept(why: Unkept) -> (Code, Vec<Error>) {
    let code = ErrorCode::UnknownKeyIdentifier;
    let text = why.reason().1.to_owned();
    one(Code::Reject, Some(("PID", 3)), code, text)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ferrobridge_hl7v2::ack::{Code, Severity};

    use crate::hl7v2::answer::{Settled, acknowledgment};
    use crate::hl7v2::waiting::{Unkept, Why};

    #[test]
    fn a_kept_message_is_never_accepted() {
        let kept = Settled::Kept(Why::Unknown, Duration::from_secs(7 * 86_400));
        let (code, errors) = acknowledgment(&kept);
        assert_eq!(Code::Error, code, "AA would say that it is stored");
        assert_eq!(1, errors.len());
        assert!(
            errors.iter().all(|error| error.severity == Severity::Error
                && error.text.contains("keeps it for 7 days"))
        );
    }

    #[test]
    fn a_message_that_is_not_kept_is_asked_for_again() {
        for why in [Unkept::Full, Unkept::Store] {
            let (code, errors) = acknowledgment(&Settled::NotKept(why));
            assert_eq!(Code::Reject, code);
            assert!(
                errors
                    .iter()
                    .all(|error| error.text.contains("send it again"))
            );
        }
    }
}
