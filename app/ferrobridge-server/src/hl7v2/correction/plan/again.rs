// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result that says the value that stands once more, and what it says beside it.

use super::status::Status;
use super::{Plan, Refusal, Said};
use crate::identity::result::{Finality, Stored};

/// Returns what `said` does to the final result `stored` of the same value.
/// `adds` holds when it says something that `stored` does not, and `older` when
/// its message was made first.
///
/// What a reader judges the value by changes with a correction alone, and is
/// taken in where there was none. Anything else is taken in unless something a
/// reader judges by would go with it.
// NOTE: no specification governs which fields these are: our own design.
pub(super) fn beside_the_value(
    stored: &Stored,
    said: &Said,
    adds: bool,
    older: bool,
) -> Result<Plan, Refusal> {
    if !adds {
        return Ok(Plan::Same);
    }
    if said.status.finality().is_open() {
        return Ok(Plan::Kept);
    }
    let new = !said.mark.read.is_subset(&stored.mark.read);
    let gone = !stored.mark.read.is_subset(&said.mark.read);
    match (new, gone) {
        (true, true) if said.status == Status::Absent => Err(Refusal::AbsentReadsOtherwise),
        (true, true) => Err(Refusal::ReadsOtherwise),
        (false, true) => Ok(Plan::Kept),
        (false, false) if older => Ok(Plan::Kept),
        (_, false) => Ok(Plan::Replace { corrects: false }),
    }
}

/// Whether `said` is the final result `stored` once more: both are final, have
/// the same value, or the same number with a unit in one of them alone, and do not
/// name two devices.
#[must_use]
pub fn is_sent_again(stored: &Stored, said: &Said) -> bool {
    let is_same = said.wording().is_one_value(stored.wording());
    let value = stored.value.is_some() && is_same;
    let last = stored.finality == Finality::Final && said.status == Status::Final;
    value && last && !stored.mark.is_of_another_device(&said.mark)
}

#[cfg(test)]
mod tests {
    use crate::hl7v2::correction::plan::tests::{CORRECTS, REPLACES, commented, said, stored};
    use crate::hl7v2::correction::plan::{Plan, Refusal, Said, decide};
    use crate::identity::placed::Digest;

    #[test]
    fn a_correction_of_a_comment_alone_is_one() {
        let commented = commented("C", ("5.4", &["haemolytic"]), 20);
        assert_eq!(CORRECTS, decide(&stored(&said("F", "5.4", 10)), &commented));
    }

    #[test]
    fn a_comment_is_taken_in_and_never_lost_without_a_correction() {
        let plain = |status, minute| said(status, "5.4", minute);
        let warned = |status, minute| commented(status, ("5.4", &["haemolytic"]), minute);
        assert_eq!(REPLACES, decide(&stored(&plain("F", 10)), &warned("F", 20)));
        assert_eq!(
            Ok(Plan::Same),
            decide(&stored(&warned("F", 10)), &plain("F", 20)),
            "a system that strips the comment takes nothing away"
        );
        let other = commented("F", ("5.4", &["checked"]), 20);
        assert_eq!(
            Err(Refusal::ReadsOtherwise),
            decide(&stored(&warned("F", 10)), &other),
            "one comment for another would lose one of them"
        );
        assert_eq!(
            CORRECTS,
            decide(&stored(&warned("F", 10)), &plain("C", 20)),
            "a correction may take it away"
        );
    }

    /// `said` naming `observer` beside its value.
    fn observed(said: Said, observer: &str) -> Said {
        let mut content = said.content.clone();
        content.insert(Digest::of(observer.as_bytes()));
        Said { content, ..said }
    }

    #[test]
    fn what_no_reader_judges_by_is_taken_in_and_takes_no_comment_away() {
        let final_one = |observer| observed(said("F", "5.4", 10), observer);
        let later = observed(said("F", "5.4", 20), "observer 2");
        assert_eq!(
            REPLACES,
            decide(&stored(&final_one("observer 1")), &later),
            "the version before keeps the first observer"
        );
        let warned = stored(&commented("F", ("5.4", &["haemolytic"]), 10));
        assert_eq!(
            Ok(Plan::Kept),
            decide(&warned, &later),
            "the comment would go with it"
        );
        let open = observed(said("P", "5.4", 20), "observer 2");
        assert_eq!(
            Ok(Plan::Kept),
            decide(&stored(&final_one("observer 1")), &open),
            "a preliminary result changes no final one"
        );
    }
}
