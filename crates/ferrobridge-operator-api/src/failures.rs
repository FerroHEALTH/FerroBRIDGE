// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue: `GET /operator/failures`, one failure of it, and the
//! bodies and answers of its retry, assignment, dismissal and note.
//!
//! A failure is one record a lane of the bridge could not map or deliver,
//! once per lane and record: an OMOP ETL refusal of a composition, a parked
//! change-feed event, a parked inbound work item. It names the record by id
//! alone and says why in the lane's words; it never carries a clinical
//! value. No specification governs these documents: our own design.

use serde::{Deserialize, Serialize};

/// The lane a failure happened in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lane {
    /// The OMOP ETL refused a composition.
    OmopEtl,
    /// The FHIR facade refused a write.
    FhirFacade,
    /// The HL7 v2 face refused a message.
    Hl7v2,
    /// A change-feed consumer parked an event.
    ChangeFeed,
    /// The inbound engine parked a work item.
    Inbound,
    /// A composition the bridge wrote stands in the record of another person.
    PatientRecord,
}

/// Where a failure stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// The lane refuses the record the same way until a mapping changes.
    NeedsMappingChange,
    /// A retry is asked for and its lane has not run it yet.
    WaitingToRetry,
    /// The lane gave up after its bound of attempts.
    Parked,
    /// A person has to say what happens to the record; nothing runs by itself.
    NeedsDecision,
    /// A later run of its lane took the record.
    Resolved,
    /// An operator settled it without running it again.
    Dismissed,
}

/// What `GET /operator/failures` answers with: one page of the failures the
/// filters select: the open ones that say a withdrawn result still stands, then the others,
/// the newest seen first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// The page.
    pub failures: Vec<FailureSummary>,
    /// How many failures the filters select over every page.
    pub total: u64,
    /// How many failures each group of states holds, over every lane.
    pub counts: Counts,
    /// The mappings that hold a failure in the selected states, lane and reason,
    /// in name order.
    pub mappings: Vec<String>,
}

/// How many failures each group of states holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    /// Needs a mapping change or a decision, waiting to retry or parked.
    pub open: u64,
    /// Resolved.
    pub resolved: u64,
    /// Dismissed.
    pub dismissed: u64,
}

/// One failure as the listing names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FailureSummary {
    /// The failure's number.
    pub id: u64,
    /// The lane.
    pub lane: Lane,
    /// The record by id alone, as its lane names it.
    pub record: String,
    /// The mapping that refused it, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping: Option<String>,
    /// A fixed code of the kind of failure, which names no value.
    pub reason_code: String,
    /// Why, in the lane's words.
    pub reason: String,
    /// When the lane first failed the record, RFC 3339 UTC.
    pub first_seen: String,
    /// When the lane last failed the record, RFC 3339 UTC.
    pub last_seen: String,
    /// How often the lane failed the record.
    pub tries: u32,
    /// Where it stands.
    pub state: State,
    /// Who it is assigned to, the subject of an operator's token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// How a resolved or dismissed failure was settled: the newest
    /// `resolved` or `dismissed` step of its history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled: Option<Entry>,
    /// The `not-seen` step of an open failure whose record the last run did not
    /// read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_seen: Option<Entry>,
}

/// What `GET /operator/failures/{id}` answers with: one failure whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    /// What the listing names.
    #[serde(flatten)]
    pub summary: FailureSummary,
    /// Where it failed, as far as its lane knows.
    pub place: Place,
    /// The composition version, when the record is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<String>,
    /// The ETL run that refused it last, when the lane is the OMOP ETL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// What happened to it, oldest first.
    pub history: Vec<Entry>,
    /// The other open failures of its lane with the same reason.
    pub similar: Vec<u64>,
    /// The compositions it asks a person about one by one, when it is on allergies whose
    /// allergen came in words: at most 50 without an answer, and then at most 50 with one,
    /// the newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<Asked>,
    /// How many compositions wait for an answer, also those `asks` has no place for.
    #[serde(default)]
    pub waiting: u64,
    /// The merge it is about, which a retry applies, `None` when it is about none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<Merge>,
    /// What the sender said later of the same patient number, which waits until this failure is
    /// settled, `None` when nothing does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<Behind>,
    /// When the bridge sends it again by itself, RFC 3339 UTC, when the patient index keeps it for a
    /// data steward. `None` when nothing is sent again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_again_at: Option<String>,
    /// Whether it was dismissed while it asked whose its number is, and nobody said since that the
    /// number has one patient: what does not name that patient surely is held under it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub holds_results: bool,
}

/// A merge of two patients that waits, by their numbers. Its `Debug` names neither.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Merge {
    /// The number that ends.
    pub from: String,
    /// The number that goes on.
    pub into: String,
    /// Whether something about the number that goes on was applied after the merge was sent, so
    /// that it can be somebody else's by now.
    #[serde(default)]
    pub into_applied_since: bool,
    /// Whether the bridge compares nobody before it applies the merge, since its message names whom
    /// it goes into by no given name and birth date, or the patient index offers no search. A retry
    /// then has to state the merge as [`Retry::confirmed`].
    #[serde(default)]
    pub needs_confirmation: bool,
    /// How often something about the number that goes on was applied, or sent to the patient index
    /// for a patient who differs. A confirmation holds for the count it was given for.
    #[serde(default)]
    pub changes: u64,
}

impl std::fmt::Debug for Merge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Merge(..)")
    }
}

/// The messages that wait behind an open failure, and the deaths that waited too long.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Behind {
    /// How many messages.
    pub messages: u64,
    /// How many of them say that the patient died, which is then in no record yet.
    pub deaths: u64,
    /// How many messages said that the patient died and waited for so long that the bridge cleared
    /// them. That death is in no record yet, and the source has to send the message again.
    pub deaths_gone: u64,
    /// How many of them merge the patient into another one.
    pub merges: u64,
}

/// A composition with an allergy whose allergen came in words. The words themselves are
/// read in the application that shows the record, and stand in no document here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    /// The composition, by id.
    pub composition: String,
    /// The EHR it stands in.
    pub ehr: String,
    /// What a person answered, `None` while it waits for that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub says: Option<Says>,
}

/// What a person says of the words of an allergy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Says {
    /// They name an allergen, also when the same allergy stands in the record under a code.
    NamesAnAllergen,
    /// They say that there is no allergy, and the allergy was deleted from the record.
    SaysThereIsNone,
}

/// The body of `POST /operator/failures/{id}/answer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// The composition it is about, as [`Asked`] names it.
    pub composition: String,
    /// What its words say.
    pub says: Says,
    /// Why, in the operator's words, which name no value of the record.
    pub reason: String,
}

/// What an answer that was taken became.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answered {
    /// Whether the failure is closed.
    pub is_closed: bool,
    /// Whether the allergy stands in the record. One whose words name an allergen and that
    /// does not has to be entered there by hand.
    pub is_in_record: bool,
}

/// Where a record failed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// The CDM table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    /// The CDM column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// The openEHR element, as an RM path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
}

/// One step of a failure's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// When, RFC 3339 UTC.
    pub at: String,
    /// What happened.
    pub kind: EntryKind,
    /// Who did it, when an operator did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The reason, the note or the assignee the step names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// What one step of a failure's history did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntryKind {
    /// The lane failed the record.
    Refused,
    /// An operator asked for a retry.
    RetryRequested,
    /// A later run of the lane took the record.
    Resolved,
    /// An operator assigned it.
    Assigned,
    /// An operator dismissed it.
    Dismissed,
    /// An operator wrote a note.
    Noted,
    /// A later run that would have read the record did not, so nobody knows whether
    /// it maps.
    NotSeen,
    /// An operator said that the words of an allergy name an allergen.
    NamesAnAllergen,
    /// An operator said that the words of an allergy say that there is none.
    SaysThereIsNone,
    /// An operator said that a number which names another person is of one patient.
    SamePatient,
    /// An operator said, after the question about a number was dismissed, that it has one patient.
    HasOnePatient,
}

/// The body of `POST /operator/failures/retry` and `/same-patient`: the failures an operator
/// selected and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retry {
    /// The selected failures.
    pub ids: Vec<u64>,
    /// Why, in the operator's words.
    pub reason: String,
    /// The [`Merge`] of the one selected failure as it was read, which says that the operator
    /// compared its two numbers. One that needs a confirmation is not applied without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<Merge>,
}

/// The body of `POST /operator/failures/dismiss`: the failures an operator selected and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settle {
    /// The selected failures.
    pub ids: Vec<u64>,
    /// Why, in the operator's words.
    pub reason: String,
}

/// The body of `POST /operator/failures/one-patient-now`: why each selected failure, dismissed while
/// it asked whose a number is, leaves one patient under that number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HasOnePatient {
    /// The selected failures.
    pub ids: Vec<u64>,
    /// Which of the two it is.
    pub because: Because,
    /// Why, in the operator's words.
    pub reason: String,
}

/// Why a number that was in question has one patient.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Because {
    /// The two were one patient all the time.
    WasOnePatient,
    /// The other person has a number of their own now.
    OtherHasOwnNumber,
}

/// The body of `POST /operator/failures/assign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assign {
    /// The selected failures.
    pub ids: Vec<u64>,
    /// Who they go to, the subject of an operator's token; `None` takes the
    /// assignment away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
}

/// The body of `POST /operator/failures/{id}/notes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    /// The note.
    pub text: String,
}

/// What a retry, an assignment or a dismissal answers with: what became of
/// each selected failure.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settled {
    /// One outcome per selected failure, in the order of the selection.
    pub outcomes: Vec<Outcome>,
    /// The ETL run a retry started, when it retried an OMOP ETL failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

/// What became of one selected failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    /// The failure's number.
    pub id: u64,
    /// What became of it.
    pub outcome: OutcomeKind,
}

/// What became of one selected failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutcomeKind {
    /// The action is recorded.
    Done,
    /// No failure has the number.
    Unknown,
    /// The failure is resolved or dismissed already.
    Closed,
    /// The lane keeps no copy of the record, so only its sender can send it
    /// again; nothing changes.
    SenderResends,
    /// No run can read the record again, since nothing names it or it was in a file
    /// a load was given; nothing changes.
    NotReadable,
    /// A result is in dispute and the store or the CDR did not take the change of its
    /// report, which still says so; the failure stays open, and asking again goes on.
    ReportNotReached,
    /// Somebody else changed the report that says that a result is in dispute, so the bridge
    /// does not: the failure stays open until the report is corrected by hand.
    ReportChanged,
    /// A person has to decide it by a move or a dismissal, so there is nothing to
    /// retry, or its move stopped half way, which a move alone ends, or it asks about
    /// words, which an answer alone closes; nothing changes.
    NeedsDecision,
    /// A merge of two patients waits for a decision of its own, and the failure stays open: the
    /// message before it is dropped, or it was retried or answered together with other failures.
    MergeStays,
    /// The merge it is about needs a confirmation, and none was given or it was given before
    /// something else came about the number it goes into; nothing changes.
    NotConfirmed,
    /// Whose the number is, is answered in the patient index and not here; nothing changes.
    AnsweredInTheIndex,
}

/// The body of `POST /operator/failures/{id}/move`: why the composition goes
/// to the record of the person it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    /// Why, in the operator's words. The CDR keeps it in both audits.
    pub reason: String,
}

/// What a finished move answers with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Moved {
    /// The version that was moved, now followed by a deleted one.
    pub from: String,
    /// The version the composition has in the right record.
    pub to: String,
}

/// What `POST /operator/failures/patient-records/check` answers with: what
/// the patient index says of the records whose compositions came in under
/// more than one patient number.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checked {
    /// The records looked at.
    pub records: u64,
    /// The compositions that belong to another person.
    pub misfiled: u64,
    /// The compositions whose versions came in under the numbers of two
    /// persons.
    pub mixed: u64,
    /// The compositions whose patient number is another patient's now, while nothing says that the
    /// two were one when it was stored.
    pub passed_on: u64,
    /// The compositions the patient index gives no answer about that decides
    /// it.
    pub undecided: u64,
}

/// The body of `POST /operator/failures/patient-records/check`: patient
/// numbers the check asks the patient index about beside the ones it knows.
///
/// A person who never had a result under their own number is proven by it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Check {
    /// The numbers.
    pub numbers: Vec<PatientNumber>,
}

impl core::fmt::Debug for Check {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Check")
            .field("numbers", &self.numbers.len())
            .finish()
    }
}

/// One patient number with the authority that issued it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatientNumber {
    /// The assigning authority, as an `Identifier.system`.
    pub system: String,
    /// The number.
    pub value: String,
}

impl core::fmt::Debug for PatientNumber {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PatientNumber")
            .field("system", &self.system)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::{Answer, Says};

    #[test]
    fn only_the_two_answers_are_read() {
        for (word, says) in [
            ("names-an-allergen", Some(Says::NamesAnAllergen)),
            ("says-there-is-none", Some(Says::SaysThereIsNone)),
            ("dismissed", None),
            ("", None),
        ] {
            let body = format!(r#"{{"composition":"c-1","says":"{word}","reason":"seen"}}"#);
            let read = serde_json::from_str::<Answer>(&body);
            assert_eq!(says, read.ok().map(|answer| answer.says), "{word}");
        }
    }
}
