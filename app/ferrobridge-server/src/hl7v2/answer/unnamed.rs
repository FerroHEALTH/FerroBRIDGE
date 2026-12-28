// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender of results that name no clinician is told.

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::parse::ErrorCode;
use http::StatusCode;

use super::tally::Tally;
use super::{Settled, left_aside};

/// What the sender is told of results that are stored and name no clinician.
pub(in crate::hl7v2) const UNNAMED: &str = "no clinician is named for these results (OBX-16, ORC-12, OBR-16 or EVN-5): they are stored. A new report has the system that sent it (MSH-3) in the place of its author and shows no author, and a report that stands keeps the author it has";

/// What the sender of such results is told when the CDR refuses them.
const REFUSED: &str = "no clinician is named for these results, and the clinical data repository did not take the message: it can ask for one, so send the responsible observer (OBX-16) or the ordering provider (OBR-16) with a number and the authority that gave it, or have the bridge name the sending system as the author (`device_identifier_issuer` in its source); what it answered follows";

/// Returns what the sender is told of the results in `tally` that name no clinician,
/// once for the message, whose answer has `code`: a warning beside an `AA`, and an error
/// when `settled` says that the CDR refused the message for its content.
pub(in crate::hl7v2) fn told(code: Code, settled: &Settled, tally: &Tally) -> Option<Error> {
    if tally.unnamed.is_empty() {
        return None;
    }
    if code == Code::Accept {
        return Some(left_aside(tally.unnamed.clone(), UNNAMED));
    }
    let Settled::Refused(refused) = settled else {
        return None;
    };
    let of_content = [StatusCode::BAD_REQUEST, StatusCode::UNPROCESSABLE_ENTITY];
    let is_refused = (refused.upstream()).is_some_and(|status| of_content.contains(&status));
    is_refused.then(|| Error {
        severity: Severity::Error,
        locations: tally.unnamed.clone(),
        code: ErrorCode::RequiredFieldMissing,
        text: String::from(REFUSED),
    })
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::ack::{Code, Severity};
    use ferrobridge_hl7v2::parse::Location;
    use http::StatusCode;

    use super::told;
    use crate::facade::ingest::Refused;
    use crate::facade::outcome::{Issue, IssueType};
    use crate::hl7v2::answer::Settled;
    use crate::hl7v2::answer::tally::Tally;

    /// A message the CDR refused with `status`.
    fn refused(status: StatusCode) -> Settled {
        let issues = vec![Issue::error(IssueType::Invalid)];
        Settled::Refused(Refused::of(status, issues).with_upstream(Some(status)))
    }

    /// The tally of a message whose second order names nobody.
    fn unnamed() -> Tally {
        Tally {
            unnamed: vec![Location::segment("OBR", 2).with_field(16)],
            ..Tally::default()
        }
    }

    #[test]
    fn results_the_cdr_refuses_name_the_clinician_they_lack() {
        let of_content = refused(StatusCode::UNPROCESSABLE_ENTITY);
        let error = told(Code::Error, &of_content, &unnamed()).expect("an error");
        assert_eq!(Severity::Error, error.severity);
        let places: Vec<String> = error.locations.iter().map(|at| at.erl('^')).collect();
        assert_eq!(vec!["OBR^2^16"], places);
        assert!(
            error.text.contains("device_identifier_issuer"),
            "it names the setting: {}",
            error.text
        );
    }

    #[test]
    fn a_cdr_that_is_down_asks_for_no_clinician() {
        let down = refused(StatusCode::SERVICE_UNAVAILABLE);
        assert!(told(Code::Reject, &down, &unnamed()).is_none());
    }

    #[test]
    fn results_that_all_name_somebody_are_told_nothing() {
        let settled = Settled::Repeated;
        assert!(told(Code::Accept, &settled, &Tally::default()).is_none());
    }
}
