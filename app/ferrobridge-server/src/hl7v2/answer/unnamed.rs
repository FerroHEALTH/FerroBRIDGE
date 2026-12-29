// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender is told of results, allergies and vaccinations that name no clinician, and of a message the CDR
//! refuses while it names none.

use ferrobridge_hl7v2::ack::{Error, Severity};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};
use http::StatusCode;

use super::Settled;
use super::tally::Tally;

/// What the sender is told of results that are stored and name no clinician.
const UNNAMED: &str = "no clinician is named for these results (OBR-32, OBX-16, ORC-12, OBR-16 or EVN-5). A new report, and one that gets a new value from them, has the system that sent it (MSH-3) in the place of its author and shows no author. The version before keeps its author";

/// What the sender is told of new and changed allergies that are stored and name no clinician.
const UNNAMED_ALLERGY: &str = "nobody is named who recorded the allergies of this message (EVN-5). Each new one, and each that this message changes, has the system that sent it (MSH-3) in the place of its author and shows no author. The version before a change keeps its author";

/// What the sender is told of vaccinations that are stored and name no clinician.
const UNNAMED_VACCINATION: &str = "no clinician is named for this vaccination (RXA-10, ORC-12 or EVN-5). A new record of it has the system that sent it (MSH-3) in the place of its author and shows no author";

/// What the sender is told of a report whose stated author gives way to who ordered the test.
pub(super) const GIVES_WAY: &str = "this message brings a new value and names who ordered the test, and no interpreter (OBR-32) or observer (OBX-16). So who ordered it fills the place of the earlier author in the new version of this report, and is no stated author. The version before keeps its author";

/// What the sender of such results is told when the CDR refuses them, before [`REMEDY`].
const REFUSED: &str = "no clinician is named for these results, and the clinical data repository did not take the message. It can ask for one: send the responsible observer (OBX-16) or the ordering provider (OBR-16) with a number and the authority that gave it";

/// What the sender of such vaccinations is told when the CDR refuses them, before [`REMEDY`].
const REFUSED_VACCINATION: &str = "no clinician is named for these vaccinations, and the clinical data repository did not take the message. It can ask for one: send who gave it (RXA-10) with a number and the authority that gave it";

/// What a site does so that the CDR takes a message that names no clinician.
pub(super) const REMEDY: &str = "or let the sending system stand as the author. That needs two settings together: the right to store what a system registers in the repository (in FerroEHR a `commit_composition` grant with the origin `device`), and after it `device_identifier_issuer` in the source of this sender, with the issuer of that grant. Until then the same message is refused again. What the repository answered follows";

/// Whether the CDR refused the message of `settled` as one that names no clinician can be: for
/// its content, or since the bridge may not store it (`403`).
// NOTE: no specification governs this: our own design; FerroEHR answers `403` to a composition
// that is no act of a device when the client has no grant to relay the acts of persons.
pub(super) fn can_lack_an_author(settled: &Settled) -> bool {
    let Settled::Refused(refused) = settled else {
        return false;
    };
    let lacking = [
        StatusCode::BAD_REQUEST,
        StatusCode::UNPROCESSABLE_ENTITY,
        StatusCode::FORBIDDEN,
    ];
    (refused.upstream()).is_some_and(|status| lacking.contains(&status))
}

/// Returns the reason a message that names no clinician and was refused for it enters the
/// failures queue with, `None` for any other.
pub(in crate::hl7v2) fn reason(
    settled: &Settled,
    tally: &Tally,
) -> Option<(&'static str, &'static str)> {
    let names_nobody =
        tally.is_unattended || !tally.unnamed.is_empty() || !tally.unnamed_vaccinations.is_empty();
    (names_nobody && can_lack_an_author(settled)).then_some((
        "clinician-not-named",
        "the message names no clinician and the clinical data repository did not take it: let the sender name one, or let the sending system stand as the author, with the grant for it in the repository and `device_identifier_issuer` in the source. Then send the message again",
    ))
}

/// Returns what is said beside an `AA` of what `tally` holds that names no clinician, each once
/// for the message and with its places: its results, its allergies and its vaccinations.
pub(in crate::hl7v2) fn told(tally: &Tally) -> Vec<(Vec<Location>, &'static str)> {
    let results = (!tally.unnamed.is_empty()).then(|| (tally.unnamed.clone(), UNNAMED));
    let recorder = || vec![Location::segment("EVN", 1).with_field(5)];
    let allergies = (tally.are_allergies_unnamed).then(|| (recorder(), UNNAMED_ALLERGY));
    let vaccinations = &tally.unnamed_vaccinations;
    let vaccinations =
        (!vaccinations.is_empty()).then(|| (vaccinations.clone(), UNNAMED_VACCINATION));
    let told = results.into_iter().chain(allergies);
    told.chain(vaccinations).collect()
}

/// Returns the error of a message with such results or vaccinations that the CDR refused
/// ([`can_lack_an_author`]), `None` for any other.
pub(in crate::hl7v2) fn refused(settled: &Settled, tally: &Tally) -> Option<Error> {
    let (locations, refused) = if tally.unnamed.is_empty() {
        (&tally.unnamed_vaccinations, REFUSED_VACCINATION)
    } else {
        (&tally.unnamed, REFUSED)
    };
    (!locations.is_empty() && can_lack_an_author(settled)).then(|| Error {
        severity: Severity::Error,
        locations: locations.clone(),
        code: ErrorCode::RequiredFieldMissing,
        text: format!("{refused}, {REMEDY}"),
    })
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::ack::Severity;
    use ferrobridge_hl7v2::parse::Location;
    use http::StatusCode;

    use super::{reason, told};
    use crate::facade::ingest::Refused;
    use crate::facade::outcome::{Issue, IssueType};
    use crate::hl7v2::answer::Settled;
    use crate::hl7v2::answer::tally::Tally;

    /// A message the CDR refused with `status`.
    fn answered(status: StatusCode) -> Settled {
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
    fn results_the_cdr_refuses_name_the_clinician_they_lack_and_both_settings() {
        for status in [
            StatusCode::BAD_REQUEST,
            StatusCode::UNPROCESSABLE_ENTITY,
            StatusCode::FORBIDDEN,
        ] {
            let settled = answered(status);
            let error = super::refused(&settled, &unnamed()).expect("an error");
            assert_eq!(Severity::Error, error.severity);
            let places: Vec<String> = error.locations.iter().map(|at| at.erl('^')).collect();
            assert_eq!(vec!["OBR^2^16"], places);
            for named in ["`device_identifier_issuer`", "`commit_composition`"] {
                assert!(error.text.contains(named), "{status}: {}", error.text);
            }
            let (code, _) = reason(&settled, &unnamed()).expect("a reason");
            assert_eq!("clinician-not-named", code);
        }
    }

    #[test]
    fn a_vaccination_the_cdr_refuses_is_told_at_who_gave_it() {
        let tally = Tally {
            unnamed_vaccinations: vec![Location::segment("RXA", 1).with_field(10)],
            ..Tally::default()
        };
        let settled = answered(StatusCode::FORBIDDEN);
        let error = super::refused(&settled, &tally).expect("an error");
        let places: Vec<String> = error.locations.iter().map(|at| at.erl('^')).collect();
        assert_eq!(vec!["RXA^1^10"], places);
        assert!(
            error.text.contains("`device_identifier_issuer`"),
            "{}",
            error.text
        );
        assert!(reason(&settled, &tally).is_some());
        assert_eq!(1, told(&tally).len(), "and one warning when it is stored");
    }

    #[test]
    fn a_cdr_that_is_down_asks_for_no_clinician() {
        for status in [StatusCode::SERVICE_UNAVAILABLE, StatusCode::UNAUTHORIZED] {
            let settled = answered(status);
            assert!(super::refused(&settled, &unnamed()).is_none(), "{status}");
            assert!(reason(&settled, &unnamed()).is_none(), "{status}");
        }
    }

    #[test]
    fn results_that_all_name_somebody_are_told_nothing() {
        assert_eq!(0, told(&Tally::default()).len());
        let settled = answered(StatusCode::FORBIDDEN);
        assert!(super::refused(&settled, &Tally::default()).is_none());
        assert!(reason(&settled, &Tally::default()).is_none());
    }
}
