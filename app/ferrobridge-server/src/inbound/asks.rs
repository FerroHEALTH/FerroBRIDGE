// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Why a merge waits for an operator, and what the failures queue says of it: which two numbers
//! it names is in the entry, and a retry puts the two patients together. No specification governs
//! an inbound intake: our own design.

/// What came before it about one of its two patients is still on its way.
pub(super) const AWAITS_REGISTRATION: &str = "merge-awaits-registration";

/// It is older than what its patient applied, and the number it ends can be somebody else's since.
pub(super) const OLDER_THAN_APPLIED: &str = "merge-older-than-applied";

/// What stood before it about one of its two numbers was discarded.
pub(super) const BEHIND_DISCARDED: &str = "merge-behind-discarded";

/// Whose one of its two numbers is waits for a person. The merge waits too, and is listed under this
/// reason only when the message in question is cleared.
pub(super) const NUMBER_IN_QUESTION: &str = "merge-number-in-question";

/// Who has the number it goes into is another person than the one it names.
pub(super) const INTO_ANOTHER_PERSON: &str = "merge-into-another-person";

/// Somebody who differs was registered under the number it goes into after it came, and it does not
/// say in full whom it means.
pub(super) const NUMBER_CHANGED_SINCE: &str = "merge-number-changed-since";

/// Another merge ends the number it goes into and goes into the number it ends, and their source does
/// not say which of them came first.
pub(super) const INTO_EACH_OTHER: &str = "merges-into-each-other";

/// Each reason, with what it asks of a person.
const ASKS: [(&str, &str); 7] = [
    (
        INTO_EACH_OTHER,
        "the source says of each of these two numbers that it goes into the other one, so the bridge does not know which one stays. Both have an entry here. Look in the source system which number the patient keeps. First dismiss the entry of the number that stays, then retry the entry of the number that ends. Dismiss both to leave the two apart",
    ),
    (
        AWAITS_REGISTRATION,
        "this merge waits for the registration of one of its two patients, which did not come through in time. Look whether both patients are registered. Retry this to put the two patients together, or dismiss it to leave them apart",
    ),
    (
        OLDER_THAN_APPLIED,
        "this merge is older than what the bridge applied about the number that ends, which can be somebody else's by now. Look in the source system whether both numbers are of one patient. Retry this to put the two patients together, or dismiss it to leave them apart",
    ),
    (
        BEHIND_DISCARDED,
        "the message before this merge, about one of its two numbers, was dismissed. Look in the source system whether both numbers are of one patient. Retry this to put the two patients together, or dismiss it to leave them apart",
    ),
    (
        NUMBER_IN_QUESTION,
        "one of the two numbers of this merge has an entry of its own in this queue, so it is not certain whose number it is. This merge goes on by itself once a message about that number is applied. When none comes, dismiss that entry first, then retry this to put the two patients together: before that a retry only has it wait again. Dismiss this to leave them apart",
    ),
    (
        NUMBER_CHANGED_SINCE,
        "after this merge came, a patient with another given name or birth date, or a message that leaves one of them out, was sent to the patient index under the number it goes into. The number can be somebody else's by now. Look in the source system whether both numbers are of one patient. Retry this to put the two patients together, or dismiss it to leave them apart",
    ),
    (
        INTO_ANOTHER_PERSON,
        "the patient index has another person under the number this merge goes into than the merge names: the given name and the birth date are both different, or the one of them that the merge names is. Nobody was merged. Correct the number at the source, or the person in the patient index. A retry compares them again, and puts the two patients together only when they fit. Dismiss this to leave them apart",
    ),
];

/// Returns the reason code and what is asked of a person for a merge parked for `reason`, `None`
/// for any other reason.
pub(super) fn of(reason: &str) -> Option<(&'static str, &'static str)> {
    ASKS.into_iter().find(|(code, _)| *code == reason)
}

/// Returns every reason code a merge waits for a person with.
pub(crate) fn codes() -> impl Iterator<Item = &'static str> {
    ASKS.into_iter().map(|(code, _)| code)
}
