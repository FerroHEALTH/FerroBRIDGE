// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a person or a sender has to do about a message of which nothing is stored for what
//! stands in the record.

/// What has to happen before a composition that stands in the record of another
/// person changes.
pub(super) const AWAITS_DECISION: &str = "two patients were separated again, and what this message changes stands in the record of the other one or holds content of both: the bridge lists it within the hour and a person decides about it in its failures queue, then send the message again";

/// What has to happen before anything is stored for a survivor without a
/// record, where the bridge makes none.
pub(super) const MERGED_WITHOUT_RECORD: &str = "the patient was merged and has no record under the current number yet, so nothing of the message is stored: create the EHR in the CDR, then send the message again";

/// What a sender has to do about a message that changes both records of a
/// merged patient.
pub(super) const TWO_RECORDS: &str = "the patient was merged and has two records, and the message changes something in each, so nothing of it is stored: send each order in a message of its own, or correct the records by hand";
/// What a person has to do about a change of a composition somebody is still
/// writing.
///
/// The answer is an `AE`, although nothing is wrong with the message: a draft can stay
/// open for days, and a sender that repeats would hold up its other messages.
pub(super) const DRAFT_OPEN: &str = "somebody has a draft of this composition open in the record, and the message would store it as finished: finish the draft, or store the last finished version again as complete, then send the message again. Deleting the draft takes the whole composition away";

/// What a person has to do about a change of a composition that somebody marked as no longer
/// valid for use.
///
/// A result that the message corrects or takes back stays below the mark, so the entry says what to
/// do before it is closed.
pub(super) const MARKED_INACTIVE: &str = "nothing of the message is stored: somebody marked this composition as no longer valid for use in the record (inactive), and the message would store a new complete version, which makes it current again. When the composition holds after all, store its content as complete and send the message again. Else, before you close this entry, put right in the record what the message corrects or takes back, or delete the composition in the CDR: what stands there is given out again when somebody makes the composition complete";

/// What a person has to know of a message whose withdrawal another writer was ahead of.
pub(super) const CHANGED_MEANWHILE: &str = "nothing of the message is stored and nothing is withdrawn: somebody else changed the composition it withdraws while it was read: look at what stands there, and let the sender send the message again or correct the record by hand";

/// What the sender and a person have to know of a change that each time came too late.
pub(super) const CHANGED_WHILE_STORED: &str = "nothing of the message is stored: somebody else changed what it changes in the record while it was being stored: look at what stands there, and let the sender send the message again";

/// What a person has to know of the same after the message withdrew something else.
pub(super) const CHANGED_AFTER_A_PART: &str = "a part of what the message takes back may be withdrawn already, and the rest is not stored: somebody else changed another composition of it while it was read: look at what stands there, and let the sender send the message again or correct the record by hand";
