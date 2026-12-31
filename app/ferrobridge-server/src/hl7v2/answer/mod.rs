// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The acknowledgment a mapped message's outcome owes.
//!
//! Original mode answers `AA` when the receiver processed the message, `AE`
//! with "an error response, providing error information", and `AR` when it
//! failed to process the message "for reasons unrelated to content" (HL7
//! v2.5.1 chapter 2 §2.9.2.2; the codes are HL7 table 0008). A message the
//! ingest committed, or one whose every entry an earlier delivery committed,
//! is `AA`. A refusal of the message's content (no program, a second subject,
//! an entry that does not map, a condition that stops the mapper) is `AE`
//! with one `ERR` per refused entry. A refusal that says nothing about the
//! content (the CDR or the terminology server unreachable, refusing the
//! bridge's credentials, or failing) is `AR`, so the sender resends it later.

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::map::encapsulated::EncapsulatedError;
use ferrobridge_hl7v2::map::terminology::Contradicted;
use ferrobridge_hl7v2::map::{MapError, Outcome};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};

use crate::facade::ingest::whose::{BEFORE_THEIRS, DECIDED_THERE, TWO_PATIENTS};
use crate::facade::ingest::{Cause, Ingested, Refused};
use crate::facade::outcome::Issue;
use crate::facade::status::is_no_answer;
use crate::failures::same_patient::DECIDED_IN_THE_INDEX;
use crate::hl7v2::answer::authority::Unsettled;
use crate::hl7v2::correction::disputed::Disputed;
use crate::hl7v2::holder::{ANOTHER_PERSON, IN_DOUBT};
use crate::hl7v2::intake::PID_30;
use crate::hl7v2::number::{self, Why};
use crate::hl7v2::origin::OtherSpecimen;
use crate::hl7v2::visit::stored;
use crate::hl7v2::{correction, document, file, known, status, times, vaccination};

pub mod authority;
mod receiver;
pub mod tally;
pub(super) mod unnamed;
pub(super) mod vaccinations;
pub(super) mod visits;

/// How one parsed message settled.
#[derive(Debug)]
pub enum Settled {
    /// The ingest committed the message, or found it committed.
    Ingested(Box<Ingested>),
    /// The record holds every result, document and vaccination of the message
    /// already, so nothing is committed.
    Repeated,
    /// A document or a vaccination of the message is refused, for the one that
    /// stands in the record.
    Known(Box<known::Refusal>),
    /// The results of the message are refused, for what stands in the record.
    Results(correction::refusal::Refusal),
    /// The results of the message are refused for what the message alone shows of one, and
    /// others of them dispute what stands.
    Disputing(Box<Self>, Box<Disputed>),
    /// The ingest refused the message's Bundle.
    Refused(Refused),
    /// The inbound intake stored the patient of the message, and no mapping
    /// takes another entry of it.
    Registered {
        /// The entries nothing took.
        untaken: usize,
    },
    /// A patient trigger reached a face with no inbound intake, and no mapping
    /// takes an entry of it.
    NoIntake,
    /// A discharge states a death, or takes one back, and the face has no
    /// inbound intake to hand it on through.
    NoDeath,
    /// The v2-to-FHIR run refused the message.
    Unmapped(MapError),
    /// MSH-11 names no processing id, or this one that is not `P`.
    Processing(Option<String>),
    /// A specimen has a role other than a patient's.
    Specimen(OtherSpecimen),
    /// An RXA changes or deletes a vaccination sent before.
    Vaccination(vaccination::Changed),
    /// MSH-10 is empty or holds a control character, so the message cannot key
    /// the identity map.
    Unkeyed,
    /// The face is switched off in the `general` register.
    SwitchedOff,
    /// The source of the sender is paused, and the connection proves its route.
    Paused,
    /// The terminology server has not said which HL7 table maps it holds, or
    /// holds none.
    TableMaps,
    /// The sender's source names no `patient_domains`, so no patient of it
    /// can be taken.
    Undomained,
    /// MSH-4 names a sending facility the face does not accept.
    Sender,
    /// The connection's client certificate does not name the sender MSH-4
    /// names.
    Certificate,
    /// The message names a health care facility outside the senders' list.
    Facility(Box<crate::hl7v2::origin::Facility>),
    /// A letter or an order with an OBX names no clinician, and its sender is no
    /// device.
    NoClinician,
    /// The message's import record could not be stored, so its commit is not
    /// acknowledged.
    Unrecorded,
    /// On the plain listener, the route of the sender holds no network the
    /// connection's peer address lies in.
    Address,
    /// The routes could not be read, so the message may be sent again.
    Routes,
    /// PID-3 names an assigning authority whose identifier system the
    /// terminology server's registry does not settle, so the patient carries
    /// an identifier with no system.
    Unregistered(Vec<Unsettled>),
    /// A patient number names an authority by a name the registry holds for a domain of
    /// the source, and by a universal id the registry does not hold for it.
    Contradicted(Vec<(Location, Contradicted)>),
    /// The patient numbers at these places name an authority by a name of one system, and
    /// by a universal id that is a domain of the source and has another type.
    Misnamed(Vec<Location>),
    /// A document message has this event (MSH-9.2), which brings no new
    /// document with its content.
    DocumentEvent(String),
    /// Results of two groups that could be taken for one another's, the first at
    /// this place.
    Grouped(Location),
    /// The results are refused for their status (OBX-11).
    Status(status::Fault),
    /// The value of each result named reached no value of the Bundle, so an
    /// accepted message would lose it.
    Lost(Vec<Location>),
    /// The files at these places cannot be read, for this reason.
    File(EncapsulatedError, Vec<Location>),
    /// The document of the message has no text and no file, at the field named.
    Empty(Location),
    /// The patient number of the message is missing, or is one its source does
    /// not take.
    PatientNumber(number::Refusal),
    /// A time of the message names no zone or is none, or a result is from after it.
    Time(times::Fault),
    /// The patient is unknown and their registration is still on its way, so
    /// the message may be sent again.
    Registering,
    /// The patient is unknown and their registration failed for good, for this
    /// reason of the inbound intake.
    RegistrationParked(String),
    /// The visit of the message is not stored.
    Visit(stored::Fault),
    /// The patient event could not be stored in the inbound intake, or the state
    /// of what was stored before could not be read, so the message may be sent again.
    Unstored,
    /// Another message about the same patient is still being stored, so this one may be
    /// sent again.
    PatientBusy,
    /// A patient trigger names no identifier its event can be keyed by.
    Unidentified(crate::hl7v2::intake::Unidentified),
}

/// Returns where each result is whose value a run carried into no value, and
/// each code without a translation that is needed, from its `outcomes`.
#[must_use]
pub fn lost(outcomes: &[Outcome]) -> Vec<Location> {
    outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            Outcome::ValueLost { at } | Outcome::CodeNeeded { at, .. } => Some(at.clone()),
            // A result of which a part is dropped says something else.
            Outcome::ComponentsDropped { at, .. } if at.segment == "OBX" && at.field == Some(5) => {
                Some(at.clone())
            }
            _ => None,
        })
        .collect()
}

/// What the sender is told of results whose time nobody states.
pub(super) const UNTIMED: &str = "no time says when these results were measured (OBX-14, OBR-7, SPM-17): they are stored as measured at a time that is not stated";

/// What the sender is told of a further responsible observer of one result.
pub(super) const ANOTHER_OBSERVER: &str = "this is a further responsible observer (OBX-16) of one result, and the record holds the first one of each: this name is not stored";

/// What the sender is told of a performing organisation that a report does not name.
pub(super) const ANOTHER_LABORATORY: &str = "this performing organisation (OBX-23) is another one than the one the report is stored under, which is the first its results name: this one is not stored. Send the results of each in an order of its own (OBR)";

/// What the sender is told of the time of an analysis that is none.
pub(super) const UNREAD_ANALYSIS: &str = "the time of this analysis (OBX-19) is no date or time that exists: the result is stored without it";

/// Returns the acknowledgment code and the `ERR` segments `settled` owes.
#[must_use]
pub fn acknowledgment(settled: &Settled) -> (Code, Vec<Error>) {
    match settled {
        Settled::Ingested(_) | Settled::Repeated | Settled::Registered { .. } => {
            (Code::Accept, Vec::new())
        }
        Settled::Results(refusal) => correction::answer::of_results(refusal),
        Settled::Disputing(first, disputed) => disputed.told_after(acknowledgment(first)),
        Settled::Known(refusal) => known::answer::of_refusal(refusal),
        Settled::NoIntake => without_intake(None, NO_INTAKE),
        Settled::NoDeath => without_intake(Some(("PID", PID_30)), NO_DEATH),
        Settled::Refused(refused) => of_refusal(refused),
        Settled::Unmapped(error) => of_map_error(error),
        Settled::Facility(facility) => of_facility(facility),
        Settled::NoClinician => one(
            Code::Error,
            Some(("OBX", 16)),
            ErrorCode::RequiredFieldMissing,
            String::from(
                "the message names no clinician (TXA-9, OBX-16, TXA-5, ORC-12, OBR-16 or EVN-5) to be the composer of its letter or its order; for a sender that is a device, set `origin` to `device` and `device_identifier_issuer` in its source",
            ),
        ),
        Settled::Certificate => one(
            Code::Reject,
            Some(("MSH", 4)),
            ErrorCode::Application,
            String::from(
                "the connection's client certificate does not name the subject the route of MSH-3 and MSH-4 is bound to",
            ),
        ),
        Settled::Address => one(
            Code::Reject,
            Some(("MSH", 4)),
            ErrorCode::Application,
            String::from(
                "the route of MSH-3 and MSH-4 holds no network this connection's address belongs to",
            ),
        ),
        Settled::Sender => one(
            Code::Reject,
            Some(("MSH", 4)),
            ErrorCode::Application,
            String::from("MSH-3 and MSH-4 name a sender no enabled route of this receiver takes"),
        ),
        Settled::Routes
        | Settled::SwitchedOff
        | Settled::Paused
        | Settled::TableMaps
        | Settled::Unrecorded
        | Settled::Unstored
        | Settled::PatientBusy => receiver::of_receiver(settled),
        Settled::Unregistered(unsettled) => authority::of_unregistered(unsettled),
        Settled::Contradicted(contradicted) => authority::of_contradicted(contradicted),
        Settled::Misnamed(places) => authority::of_misnamed(places),
        Settled::DocumentEvent(event) => other_event(event),
        Settled::Grouped(at) => (Code::Error, vec![grouped(at)]),
        Settled::Status(fault) => fault.answer(),
        Settled::Lost(results) => (Code::Error, results.iter().map(value_lost).collect()),
        Settled::File(why, places) => file::answer(*why, places),
        Settled::Empty(at) => (
            Code::Error,
            vec![Error {
                severity: Severity::Error,
                locations: vec![at.clone()],
                code: ErrorCode::RequiredFieldMissing,
                text: String::from(NO_CONTENT),
            }],
        ),
        Settled::PatientNumber(refusal) => refused_number(refusal),
        Settled::Time(fault) => fault.answer(),
        Settled::Registering => of_registration(None),
        Settled::RegistrationParked(reason) => of_registration(Some(reason)),
        Settled::Visit(fault) => visits::of_visit(fault),
        Settled::Unidentified(unidentified) => one(
            Code::Error,
            Some((unidentified.segment, unidentified.field)),
            ErrorCode::RequiredFieldMissing,
            unidentified.to_string(),
        ),
        Settled::Undomained => undomained(),
        Settled::Processing(id) => of_processing(id.as_deref()),
        Settled::Specimen(specimen) => of_specimen(specimen),
        Settled::Vaccination(changed) => vaccinations::of_vaccination(*changed),
        Settled::Unkeyed => one(
            Code::Error,
            Some(("MSH", 10)),
            ErrorCode::RequiredFieldMissing,
            String::from(
                "MSH-10 is empty or holds a control character, so the message cannot be recognised when resent",
            ),
        ),
    }
}

/// Returns the answer to a message whose patient is unknown: their
/// registration is on its way, or was `parked` for a reason.
fn of_registration(parked: Option<&str>) -> (Code, Vec<Error>) {
    // NOTE: HL7 v2.5.1 §2.9.2.2: a registration that is not applied yet is a reason unrelated
    // to the content, so AR, and the sender sends the message again. One that failed for good
    // is an AE: until a person settles it, a sender that repeats would hold up its other messages.
    let (code, text) = match parked {
        None => (Code::Reject, String::from(REGISTERING)),
        Some(reason) => (Code::Error, format!("{PARKED} ({reason})")),
    };
    one(
        code,
        Some(("PID", 3)),
        ErrorCode::UnknownKeyIdentifier,
        text,
    )
}

/// Returns the answer to a message that names `facility`, which no listed
/// sender does.
fn of_facility(facility: &crate::hl7v2::origin::Facility) -> (Code, Vec<Error>) {
    let error = Error {
        severity: Severity::Error,
        locations: vec![facility.at.clone()],
        code: ErrorCode::Application,
        text: format!(
            "{} is not a facility of a sender this receiver accepts",
            facility.display()
        ),
    };
    (Code::Error, vec![error])
}

/// Returns the reason code and the reason a refusal enters the failures queue
/// with, `None` for one its acknowledgment code alone names.
#[must_use]
pub fn reason(settled: &Settled) -> Option<(&'static str, &'static str)> {
    match settled {
        Settled::Processing(None) => Some((
            "processing-id-missing",
            "MSH-11 is empty, so nothing says that this is a production message",
        )),
        Settled::Processing(Some(_)) => Some((
            "not-production",
            "MSH-11 is not P: a training, debugging or quality control message is no result of a patient",
        )),
        Settled::Specimen(_) => Some((
            "not-a-patient-specimen",
            "the specimen role is not P: a result of a control, a calibrator or a pool is no result of one patient",
        )),
        Settled::Undomained => Some((
            "patient-domains-missing",
            "the source names no patient_domains, so no patient of its sender can be taken",
        )),
        Settled::Contradicted(_) => Some(("authority-without-universal-id", authority::WITHOUT_ID)),
        Settled::Misnamed(_) => Some(("authority-id-of-wrong-type", authority::MISNAMED)),
        Settled::PatientNumber(refusal) => Some((
            match refusal.why {
                Why::Missing => "patient-number-missing",
                Why::NoSystem => "patient-number-without-domain",
            },
            of_number(refusal.why).1,
        )),
        Settled::Time(fault) => Some(fault.reason()),
        Settled::Paused => Some(("source-paused", receiver::PAUSED)),
        Settled::NoIntake => Some(("patient-not-registered", NO_INTAKE)),
        Settled::Registering => Some(("patient-being-registered", REGISTERING)),
        Settled::RegistrationParked(_) => Some(("registration-parked", PARKED)),
        Settled::NoDeath => Some(("death-not-registered", NO_DEATH)),
        Settled::DocumentEvent(_) => Some((
            "document-event-not-taken",
            "the message changes, replaces, cancels or announces a document, and this receiver stores a new document alone (MDM^T02): bring the record up to date by hand",
        )),
        Settled::Grouped(_) => Some(("result-group-unstored", GROUPED)),
        Settled::Visit(fault) => visits::reason_of_visit(fault),
        Settled::Status(fault) => Some(fault.reason()),
        Settled::File(why, _) => Some(file::reason(*why)),
        Settled::Empty(_) => Some(("document-empty", NO_CONTENT)),
        Settled::Lost(_) => Some((
            "value-lost",
            "the message holds a value or a code this receiver cannot store, so none of it is in the record. The patient index may hold what it says of the patient",
        )),
        Settled::Vaccination(changed) => Some(match changed.change {
            vaccination::Change::Update => {
                ("vaccination-changed", vaccinations::VACCINATION_CHANGED)
            }
            vaccination::Change::Delete => {
                ("vaccination-deleted", vaccinations::VACCINATION_DELETED)
            }
        }),
        Settled::Refused(refused) => reason_of_refusal(refused),
        Settled::Results(refusal) => Some(correction::answer::of_result(refusal.why)),
        Settled::Disputing(first, _) => reason(first),
        Settled::Known(refusal) => Some(known::answer::of_known(refusal.why)),
        _ => None,
    }
}

/// Returns the reason a person reads for the ingest's refusal `refused`, `None`
/// for one that has no cause of its own.
fn reason_of_refusal(refused: &Refused) -> Option<(&'static str, &'static str)> {
    match refused.cause()? {
        Cause::NumberReused => Some((
            "message-number-reused",
            "the sender used the MSH-10 of a committed message for another one, which is not stored",
        )),
        Cause::PatientUnknown => Some(("patient-unknown", UNKNOWN)),
        Cause::DomainUnknown => Some(("patient-domain-unknown", DOMAIN_UNKNOWN)),
        Cause::AnotherPerson => Some(("number-of-another-person", ANOTHER_PERSON)),
        Cause::DecidedInTheIndex => Some((DECIDED_IN_THE_INDEX, DECIDED_THERE)),
        Cause::NumberInDoubt => Some(("number-of-another-person", IN_DOUBT)),
        Cause::TwoPatients => Some(("number-of-two-patients", TWO_PATIENTS)),
        Cause::BeforeTheirs => Some(("number-of-another-person", BEFORE_THEIRS)),
        Cause::AwaitsDecision => Some(("awaits-a-decision", AWAITS_DECISION)),
        Cause::MergedWithoutRecord => {
            Some(("patient-merged-without-record", MERGED_WITHOUT_RECORD))
        }
        Cause::TwoRecords => Some(("patient-with-two-records", TWO_RECORDS)),
        Cause::AnotherRecord => Some(known::allergy_words::ANOTHER_RECORD),
        Cause::ResultUnclear => Some(("correction-unclear", correction::answer::RESULT_UNCLEAR)),
        Cause::OrganismUnclear => Some(("organism-unclear", correction::answer::ORGANISM_UNCLEAR)),
        Cause::WrittenSince => Some(("withdrawal-changed-since", CHANGED_MEANWHILE)),
        Cause::WrittenSinceInPart => Some(("withdrawal-changed-since", CHANGED_AFTER_A_PART)),
        Cause::ChangedSince => Some(("changed-while-stored", CHANGED_WHILE_STORED)),
        Cause::BeingWritten => Some(("draft-open", DRAFT_OPEN)),
        Cause::NothingMapped
        | Cause::ConsumedInPart
        | Cause::TemplateHeld
        | Cause::InFlight
        | Cause::TakenOver
        | Cause::NoAcceptedIdentifier
        | Cause::SeveralValues
        | Cause::NoForm
        | Cause::DeathUnclear
        | Cause::PartyUnreadable
        | Cause::PartyWithheld
        | Cause::Unanswered => None,
    }
}

/// Returns the answer to a message whose source names no `patient_domains`.
// NOTE: HL7 v2.5.1 §2.9.2.2: the setting is missing, not the message's content, so AR, and
// the sender keeps the message and sends it again.
fn undomained() -> (Code, Vec<Error>) {
    one(
        Code::Reject,
        None,
        ErrorCode::Application,
        String::from(
            "the source of this sender names no patient_domains yet; send the message again later",
        ),
    )
}

/// Returns the answer to a message whose patient number is refused.
fn refused_number(refusal: &number::Refusal) -> (Code, Vec<Error>) {
    let (error, text) = of_number(refusal.why);
    one(Code::Error, Some(refusal.at), error, String::from(text))
}

/// Returns the error code and the words of a patient number refused for `why`.
const fn of_number(why: Why) -> (ErrorCode, &'static str) {
    match why {
        Why::Missing => (
            ErrorCode::RequiredFieldMissing,
            "the message carries a result and names no patient",
        ),
        Why::NoSystem => (
            ErrorCode::Application,
            "the patient number names no assigning authority, and the source of this sender names no domain for it",
        ),
    }
}

/// What a person has to do about a patient event nothing takes.
const NO_INTAKE: &str = "the message registers a patient, and this receiver registers none: turn its inbound intake on ([inbound])";

/// What a person has to do about a death the face cannot hand on.
const NO_DEATH: &str = "the message says whether the patient died, and this receiver hands no death on: turn its inbound intake on ([inbound])";

/// Returns the answer to a message that needs the inbound intake a face lacks,
/// `at` naming the field it is about.
fn without_intake(at: Option<(&str, usize)>, text: &str) -> (Code, Vec<Error>) {
    one(Code::Error, at, ErrorCode::Application, String::from(text))
}

/// What a person has to do about a patient nobody knows.
const UNKNOWN: &str = "the identity source knows no patient by this number: correct the number at the sender or register the patient, then send the message again; or its last day (CX-8) is over in the patient index: correct that day, or send this under the number the patient has now";

/// What a sender has to do about a patient whose registration is on its way.
const REGISTERING: &str = "the patient is being registered; send the message again";

/// What a person has to do about a patient whose registration failed.
const PARKED: &str = "the registration of this patient failed and is parked in the inbound intake: settle it there, then send the message again";

/// What a person has to do about a domain the identity source does not know.
const DOMAIN_UNKNOWN: &str = "the identity source does not know the domain of this patient number: correct the domains of the source or add the domain there, then send the message again";

/// What has to happen before a composition that stands in the record of another
/// person changes.
const AWAITS_DECISION: &str = "two patients were separated again, and what this message changes stands in the record of the other one or holds content of both: the bridge lists it within the hour and a person decides about it in its failures queue, then send the message again";

/// What has to happen before anything is stored for a survivor without a
/// record, where the bridge makes none.
const MERGED_WITHOUT_RECORD: &str = "the patient was merged and has no record under the current number yet, so nothing of the message is stored: create the EHR in the CDR, then send the message again";

/// What a sender has to do about a message that changes both records of a
/// merged patient.
const TWO_RECORDS: &str = "the patient was merged and has two records, and the message changes something in each, so nothing of it is stored: send each order in a message of its own, or correct the records by hand";
/// What a person has to do about a change of a composition somebody is still
/// writing.
///
/// The answer is an `AE`, although nothing is wrong with the message: a draft can stay
/// open for days, and a sender that repeats would hold up its other messages.
const DRAFT_OPEN: &str = "somebody has a draft of this composition open in the record, and the message would store it as finished: finish the draft, or store the last finished version again as complete, then send the message again. Deleting the draft takes the whole composition away";

/// What a person has to know of a message whose withdrawal another writer was ahead of.
const CHANGED_MEANWHILE: &str = "nothing of the message is stored and nothing is withdrawn: somebody else changed the composition it withdraws while it was read: look at what stands there, and let the sender send the message again or correct the record by hand";

/// What the sender and a person have to know of a change that each time came too late.
const CHANGED_WHILE_STORED: &str = "nothing of the message is stored: somebody else changed what it changes in the record while it was being stored: look at what stands there, and let the sender send the message again";

/// What a person has to know of the same after the message withdrew something else.
const CHANGED_AFTER_A_PART: &str = "a part of what the message takes back may be withdrawn already, and the rest is not stored: somebody else changed another composition of it while it was read: look at what stands there, and let the sender send the message again or correct the record by hand";

/// What a person has to know of a report whose groups would be lost.
const GROUPED: &str = "the report has one test in two groups, such as an antibiotic for two organisms, and the record cannot say yet which result belongs to which, so nothing of the message is stored: read this report at the sender";

/// Returns the `ERR` of a report whose results at `at` could be taken for those
/// of another group.
fn grouped(at: &Location) -> Error {
    Error {
        severity: Severity::Error,
        locations: vec![at.clone()],
        code: ErrorCode::Application,
        text: String::from(GROUPED),
    }
}

/// Returns the answer to a document message of `event`, which the face does not
/// carry out.
fn other_event(event: &str) -> (Code, Vec<Error>) {
    // NOTE: HL7 v2.5.1 §2.9.2.2: a value in MSH-9 the receiving application does not take is an AR.
    one(
        Code::Reject,
        Some(("MSH", 9)),
        ErrorCode::UnsupportedEventCode,
        format!(
            "this receiver stores a new document with its content (T02) alone, and this message is MDM^{event}: {}",
            document::meaning(event)
        ),
    )
}

/// What is said of a document without content.
const NO_CONTENT: &str = "the document of this message has no text and no file, so it cannot be stored, and one stored before is unchanged";

/// Returns the `ERR` of what the run lost at `at`: the value of a result
/// (OBX-5), or a code its content means something else without.
fn value_lost(at: &Location) -> Error {
    let (code, text) = if at.segment == "OBX" && at.field == Some(5) {
        (
            ErrorCode::Application,
            "the value of this result cannot be stored, so none of the message is in the record. The patient index may hold what it says of the patient",
        )
    } else {
        (
            ErrorCode::TableValue,
            "this value cannot be stored whole, or the terminology server has no translation for its code, and the content means something else without it, so none of the message is in the record. The patient index may hold what it says of the patient",
        )
    };
    Error {
        severity: Severity::Error,
        locations: vec![at.clone()],
        code,
        text: String::from(text),
    }
}

/// Returns the answer to a message whose MSH-11 is empty or names `id`.
fn of_processing(id: Option<&str>) -> (Code, Vec<Error>) {
    // NOTE: HL7 v2.4 §2.13.1.2.1: a message whose MSH-11 is not appropriate for the
    // receiver fails its validation, which "rejects the message", an AR.
    let (error, text) = match id {
        None => (
            ErrorCode::RequiredFieldMissing,
            String::from("MSH-11 is empty, so nothing says that this is a production message"),
        ),
        Some(id) => (
            ErrorCode::UnsupportedProcessingId,
            format!("this receiver takes production messages (P) alone, and MSH-11 names {id}"),
        ),
    };
    one(Code::Reject, Some(("MSH", 11)), error, text)
}

/// Returns the answer to a message with `specimen`, which is not a patient's.
fn of_specimen(specimen: &OtherSpecimen) -> (Code, Vec<Error>) {
    let (segment, sequence, field) = &specimen.at;
    let location = Location::segment(segment, *sequence).with_field(*field);
    (
        Code::Error,
        vec![Error {
            severity: Severity::Error,
            locations: vec![location],
            code: ErrorCode::Application,
            text: format!(
                "the specimen has the role {}, and this receiver takes results of a patient's own specimen (P) alone",
                specimen.role
            ),
        }],
    )
}

/// Returns the acknowledgment `code` with one `ERR` of `error` and `text`, at
/// the field `(segment, field)` of the segment's first occurrence when one is
/// named.
fn one(
    code: Code,
    at: Option<(&str, usize)>,
    error: ErrorCode,
    text: String,
) -> (Code, Vec<Error>) {
    (
        code,
        vec![Error {
            severity: Severity::Error,
            locations: at
                .map(|(segment, field)| Location::segment(segment, 1).with_field(field))
                .into_iter()
                .collect(),
            code: error,
            text,
        }],
    )
}

/// Returns the answer to a refusal of the ingest.
///
/// The status judged is the CDR's own when the CDR answered, since the status table may render a
/// CDR's refusal of the content (`400`, `422`) as a gateway or server status of the facade. A status
/// no content change can clear is `AR`: a `5xx` (the CDR failed or could not be reached), a `401`,
/// `403` or `407` (the CDR refused the bridge's own credentials), a `408` and a `429`. Every other
/// refusal is about the message and is `AE`, so a sender never resends a message the CDR refuses for
/// its content (MSA-1, HL7 table 0008, original mode, HL7 v2.5.1 §2.9.2.2; the split is our own
/// design over its two definitions).
fn of_refusal(refused: &Refused) -> (Code, Vec<Error>) {
    let unknown = match refused.cause() {
        Some(Cause::PatientUnknown) => Some(UNKNOWN),
        Some(Cause::DomainUnknown) => Some(DOMAIN_UNKNOWN),
        Some(Cause::AnotherPerson) => Some(ANOTHER_PERSON),
        Some(Cause::DecidedInTheIndex) => Some(DECIDED_THERE),
        Some(Cause::AnotherRecord) => Some(known::allergy_words::ANOTHER_RECORD.1),
        Some(Cause::NumberInDoubt) => Some(IN_DOUBT),
        Some(Cause::TwoPatients) => Some(TWO_PATIENTS),
        Some(Cause::BeforeTheirs) => Some(BEFORE_THEIRS),
        _ => None,
    };
    if let Some(text) = unknown {
        return one(
            Code::Error,
            Some(("PID", 3)),
            ErrorCode::UnknownKeyIdentifier,
            String::from(text),
        );
    }
    // NOTE: HL7 v2.5.1 §2.9.2.2: nothing is wrong with the message, so AR, and the sender keeps
    // it and sends it again.
    let waits = match refused.cause() {
        Some(Cause::AwaitsDecision) => Some(AWAITS_DECISION),
        Some(Cause::MergedWithoutRecord) => Some(MERGED_WITHOUT_RECORD),
        _ => None,
    };
    if let Some(text) = waits {
        return one(Code::Reject, None, ErrorCode::Application, text.to_owned());
    }
    let named = match refused.cause() {
        Some(Cause::OrganismUnclear) => Some(correction::answer::ORGANISM_UNCLEAR),
        Some(Cause::ChangedSince) => Some(CHANGED_WHILE_STORED),
        _ => None,
    };
    if let Some(text) = named {
        return one(Code::Error, None, ErrorCode::Application, text.to_owned());
    }
    if refused.number_reused() {
        let text = refused
            .issues()
            .iter()
            .find_map(Issue::diagnostics)
            .unwrap_or_default();
        return one(
            Code::Error,
            Some(("MSH", 10)),
            ErrorCode::DuplicateKeyIdentifier,
            text.to_owned(),
        );
    }
    // Nothing is wrong with a message another delivery of which is being stored.
    if refused.cause() == Some(Cause::InFlight) {
        let errors = refused.issues().iter().map(error_of).collect();
        return (Code::Reject, errors);
    }
    let status = refused.upstream().unwrap_or(refused.status());
    let code = if is_no_answer(status) {
        Code::Reject
    } else {
        Code::Error
    };
    let errors = refused.issues().iter().map(error_of).collect();
    (code, errors)
}

/// Returns one `ERR` for one issue of a refusal: table 0357 `207`, with the
/// entry it names and its diagnostics as the text.
fn error_of(issue: &Issue) -> Error {
    let detail = issue.diagnostics().unwrap_or(issue.code().as_str());
    let text = match issue.locations() {
        [] => String::from(detail),
        places => format!("{}: {detail}", places.join(", ")),
    };
    Error {
        severity: Severity::Error,
        locations: Vec::new(),
        code: ErrorCode::Application,
        text,
    }
}

/// Returns the answer to a refusal of the v2-to-FHIR run.
///
/// A structure the guide maps no message of is an unsupported message type
/// (table 0357 `200`), and a translation the terminology server refused or
/// never answered says nothing about the message, so both are `AR`. A
/// condition that stops the mapper and a message that yields no
/// `MessageHeader` are about its content, so both are `AE`.
fn of_map_error(error: &MapError) -> (Code, Vec<Error>) {
    let (code, error_code, at) = match error {
        MapError::NoMessageMap { .. } => (Code::Reject, ErrorCode::UnsupportedMessageType, None),
        MapError::Terminology { .. } | MapError::Registry { .. } => {
            (Code::Reject, ErrorCode::Application, None)
        }
        MapError::Stopped { at, .. } => (
            Code::Error,
            ErrorCode::RequiredFieldMissing,
            Some(at.as_ref().clone()),
        ),
        MapError::NoMessageHeader { .. } => (Code::Error, ErrorCode::Application, None),
    };
    let text = match error {
        // A sender takes an `AR` for a request to send again, which changes nothing here.
        MapError::NoMessageMap { .. } => {
            format!("{error}: this receiver does not take this message, so do not send it again")
        }
        _ => error.to_string(),
    };
    (
        code,
        vec![Error {
            severity: Severity::Error,
            locations: at.into_iter().collect(),
            code: error_code,
            text,
        }],
    )
}

/// Returns what the sender is told when its message took `names` out of the record.
fn taken_out(names: &str) -> String {
    format!(
        "the record held {names}, which another application can have written, with what this message replaces or takes out: it is no longer in the record, and the version before still holds it. Record it again if it is still true"
    )
}

/// Returns the warning beside an `AA` that the parts of the message at `at` were
/// left aside, and `why`.
pub(super) fn left_aside(at: Vec<Location>, why: &str) -> Error {
    Error {
        severity: Severity::Warning,
        locations: at,
        code: ErrorCode::Application,
        text: String::from(why),
    }
}

#[cfg(test)]
mod tests {
    use super::correction::answer::ORGANISM_UNCLEAR;
    use super::tally::Tally;
    use super::{Settled, acknowledgment, reason};
    use crate::facade::ingest::refusal::ehr_refusal;
    use crate::facade::ingest::{Cause, Refused};
    use crate::facade::outcome::{Issue, IssueType};
    use crate::identity::ehr::EhrError;
    use ferrobridge_hl7v2::ack::Code;
    use ferrobridge_hl7v2::map::MapError;
    use ferrobridge_hl7v2::parse::ErrorCode;
    use http::StatusCode;

    fn refused(status: StatusCode) -> Settled {
        Settled::Refused(Refused::of(
            status,
            vec![
                Issue::error(IssueType::Required)
                    .diagnosing("the Bundle carries no entry this server maps"),
                Issue::error(IssueType::NotSupported)
                    .diagnosing("no loaded mapping answers for Observation")
                    .at("urn:uuid:0000-observation"),
            ],
        ))
    }

    #[test]
    fn a_refusal_of_the_content_is_ae_with_one_err_per_issue() {
        let (code, errors) = acknowledgment(&refused(StatusCode::UNPROCESSABLE_ENTITY));
        assert_eq!(Code::Error, code);
        let texts: Vec<&str> = errors.iter().map(|error| error.text.as_str()).collect();
        assert_eq!(
            vec![
                "the Bundle carries no entry this server maps",
                "urn:uuid:0000-observation: no loaded mapping answers for Observation",
            ],
            texts
        );
        assert!(
            errors
                .iter()
                .all(|error| error.code == ErrorCode::Application && error.locations.is_empty())
        );
    }

    #[test]
    fn an_antibiotic_that_would_read_as_one_of_two_says_what_the_laboratory_does() {
        let refused = Refused::of(StatusCode::CONFLICT, Vec::new());
        let settled = Settled::Refused(refused.with_cause(Cause::OrganismUnclear));
        let (code, errors) = acknowledgment(&settled);
        assert_eq!(Code::Error, code);
        let told: Vec<&str> = errors.iter().map(|error| error.text.as_str()).collect();
        assert_eq!(vec![ORGANISM_UNCLEAR], told);
    }

    #[test]
    fn such_a_refusal_shows_its_order() {
        let refused = Refused::of(StatusCode::CONFLICT, Vec::new());
        let refused = refused.with_cause(Cause::OrganismUnclear);
        let refused = refused.with_standing("urn:uuid:report", "culture::cdr::2");
        let settled = Settled::Refused(refused);
        let (_, errors) = crate::hl7v2::exchange::answered(&settled, &Tally::default());
        let places: Vec<String> = (errors.iter())
            .flat_map(|error| error.locations.iter().map(|at| at.erl('^')))
            .collect();
        assert_eq!(vec!["OBR^1"], places);
    }

    #[test]
    fn a_survivor_without_a_record_is_ar_and_asks_for_the_message_again() {
        let refused = ehr_refusal(&EhrError::Merged);
        let settled = Settled::Refused(refused);
        let (code, errors) = acknowledgment(&settled);
        assert_eq!(Code::Reject, code);
        let text = errors.first().map(|error| error.text.as_str());
        let text = text.expect("one error");
        assert!(
            text.contains("was merged") && text.contains("send the message again"),
            "{text}"
        );
        let code = reason(&settled).map(|(code, _)| code);
        assert_eq!(Some("patient-merged-without-record"), code);
    }

    #[test]
    fn a_delivery_another_one_is_ahead_of_is_ar() {
        let refused = Refused::of(StatusCode::CONFLICT, Vec::new()).with_cause(Cause::InFlight);
        let (code, _) = acknowledgment(&Settled::Refused(refused));
        assert_eq!(Code::Reject, code);
    }

    #[test]
    fn a_conflict_with_what_the_map_holds_is_ae() {
        assert_eq!(
            Code::Error,
            acknowledgment(&refused(StatusCode::CONFLICT)).0
        );
    }

    #[test]
    fn an_upstream_that_failed_or_refused_the_bridge_is_ar() {
        for status in [
            StatusCode::BAD_GATEWAY,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::GATEWAY_TIMEOUT,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::TOO_MANY_REQUESTS,
        ] {
            assert_eq!(Code::Reject, acknowledgment(&refused(status)).0, "{status}");
        }
    }

    /// A refusal the status table answers with `rendered` for a CDR that
    /// answered `answered`.
    fn answered(rendered: StatusCode, answered: StatusCode) -> Settled {
        let Settled::Refused(refusal) = refused(rendered) else {
            panic!("refused builds a refusal");
        };
        Settled::Refused(refusal.with_upstream(Some(answered)))
    }

    #[test]
    fn a_cdr_refusal_of_the_content_is_ae_whatever_the_facade_renders() {
        for (rendered, cdr) in [
            (StatusCode::INTERNAL_SERVER_ERROR, StatusCode::BAD_REQUEST),
            (StatusCode::BAD_GATEWAY, StatusCode::UNPROCESSABLE_ENTITY),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
        ] {
            assert_eq!(
                Code::Error,
                acknowledgment(&answered(rendered, cdr)).0,
                "{cdr} rendered as {rendered}"
            );
        }
    }

    #[test]
    fn a_cdr_that_failed_is_ar() {
        for cdr in [
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::REQUEST_TIMEOUT,
        ] {
            assert_eq!(
                Code::Reject,
                acknowledgment(&answered(StatusCode::BAD_GATEWAY, cdr)).0,
                "{cdr}"
            );
        }
    }

    #[test]
    fn a_structure_the_guide_does_not_map_is_ar_unsupported_message_type() {
        let (code, errors) = acknowledgment(&Settled::Unmapped(MapError::NoMessageMap {
            structure: String::from("ZZZ_Z01"),
        }));
        assert_eq!(Code::Reject, code);
        assert_eq!(
            vec![ErrorCode::UnsupportedMessageType],
            errors.iter().map(|error| error.code).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_message_with_no_message_header_is_ae() {
        let (code, _) = acknowledgment(&Settled::Unmapped(MapError::NoMessageHeader {
            dropped: None,
        }));
        assert_eq!(Code::Error, code);
    }

    #[test]
    fn a_message_that_is_no_production_message_is_ar_at_msh_11() {
        for (id, expected) in [
            (None, ErrorCode::RequiredFieldMissing),
            (Some("Q"), ErrorCode::UnsupportedProcessingId),
        ] {
            let settled = Settled::Processing(id.map(String::from));
            let (code, errors) = acknowledgment(&settled);
            let error = errors.first().expect("one error");
            assert_eq!((Code::Reject, expected), (code, error.code));
            let location = error.locations.first().expect("the field is named");
            assert_eq!("MSH^1^11", location.erl('^'));
            assert!(reason(&settled).is_some(), "the operator reads why");
        }
    }

    #[test]
    fn a_sender_not_accepted_is_ar_at_msh_4() {
        let (code, errors) = acknowledgment(&Settled::Sender);
        assert_eq!(Code::Reject, code);
        let location = errors
            .first()
            .and_then(|error| error.locations.first())
            .expect("the field is named");
        assert_eq!("MSH^1^4", location.erl('^'));
    }

    #[test]
    fn a_face_switched_off_is_ar_so_the_sender_resends() {
        let (code, errors) = acknowledgment(&Settled::SwitchedOff);
        assert_eq!(Code::Reject, code);
        assert_eq!(1, errors.len());
    }

    #[test]
    fn a_face_without_the_table_maps_is_ar_so_the_sender_resends() {
        let (code, errors) = acknowledgment(&Settled::TableMaps);
        assert_eq!(Code::Reject, code);
        assert_eq!(1, errors.len());
    }

    #[test]
    fn an_empty_msh_10_is_ae_naming_the_field() {
        let (code, errors) = acknowledgment(&Settled::Unkeyed);
        assert_eq!(Code::Error, code);
        let location = errors
            .first()
            .and_then(|error| error.locations.first())
            .expect("the field is named");
        assert_eq!(
            ("MSH", Some(10)),
            (location.segment.as_ref(), location.field)
        );
    }
}
