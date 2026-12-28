// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a searchset tells beside its matches: the parameters it ignored and
//! the matching entries that are not in it.

use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;

/// Returns the warning issues naming the parameters lenient handling ignored.
pub(super) fn ignored_issues(ignored: &[String]) -> Vec<Issue> {
    ignored
        .iter()
        .map(|name| {
            Issue::warning(IssueType::NotSupported)
                .diagnosing(format!(
                    "{name} is not supported here and was ignored, as Prefer: handling=lenient asks"
                ))
                .at(name.clone())
        })
        .collect()
}

/// Returns the issue that `count` entries that match are not in the page,
/// since the condition of the context admits none of them; nothing for none.
///
/// A directive recorded as absent is no `Consent`, and the client is told that
/// the record holds one (no specification governs this: our own design).
pub(super) fn not_admitted_issue(resource_type: &str, count: usize) -> Option<Issue> {
    (count > 0).then(|| {
        Issue::information(IssueType::Suppressed).diagnosing(format!(
            "{count} matching entries are not given as {resource_type}: what the record states in them is no such resource, by the condition of the mapping"
        ))
    })
}

/// Returns the warning that `count` laboratory results that match belong to
/// another result, such as an antibiotic to its organism, and do not say to which;
/// nothing for none.
///
/// The report gives them beside that result (no specification governs this: our
/// own design).
pub(super) fn of_a_group_issue(count: usize) -> Option<Issue> {
    (count > 0).then(|| {
        Issue::warning(IssueType::Suppressed).diagnosing(format!(
            "the record holds {count} matching laboratory results that belong together with another result, such as an antibiotic with the organism it was tested on, and alone they do not say with which: they are not given here. Read them in their DiagnosticReport, where each group is one Observation with its results in hasMember"
        ))
    })
}

/// Returns the warning that `count` entries that match stand at a step of their
/// activity that is no resource of the type, such as a completed course of a
/// medicine or a dose that is put off; nothing for none.
///
/// The reader of "none found" has to know that the record holds more (no
/// specification governs this: our own design).
pub(super) fn another_step_issue(resource_type: &str, count: usize) -> Option<Issue> {
    (count > 0).then(|| {
        Issue::warning(IssueType::Suppressed).diagnosing(format!(
            "the record holds {count} matching entries at another step of their activity (openEHR ISM_TRANSITION.careflow_step), such as a course that was started or completed, or a dose that was deferred or suspended, or at none: they are not given as {resource_type}"
        ))
    })
}

/// Returns the issue that `left_out` entries that match are not in the
/// page, since each is about somebody else than the patient; nothing for none.
///
/// The searchset carries it as "an `OperationOutcome` that provides additional
/// information about the processing of a search" (R4 valueset-search-entry-mode,
/// `outcome`).
pub(super) fn left_out_issue(resource_type: &str, left_out: usize) -> Option<Issue> {
    (left_out > 0).then(|| {
        Issue::information(IssueType::Suppressed).diagnosing(format!(
            "{left_out} matching entries are not given as {resource_type}: the record says them of somebody else than the patient (openEHR ENTRY.subject)"
        ))
    })
}

/// Returns the issue that `count` resources of the page do not carry all the
/// record holds of them, each with the tag of
/// [`subset`](crate::facade::handlers::subset); nothing for none.
pub(super) fn subsetted_issue(count: usize) -> Option<Issue> {
    (count > 0).then(|| {
        Issue::information(IssueType::Incomplete).diagnosing(format!(
            "the record holds more than {count} of the resources of this page carry: the tag SUBSETTED of each names what, by its openEHR path"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::subsetted_issue;

    #[test]
    fn a_page_of_whole_resources_says_nothing_of_them() {
        assert!(subsetted_issue(0).is_none());
        assert!(subsetted_issue(2).is_some());
    }
}
