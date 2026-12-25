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

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::map::{MapError, Outcome};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};
use http::StatusCode;

use crate::facade::ingest::{Cause, Ingested, Refused};
use crate::facade::outcome::Issue;
use crate::hl7v2::document;
use crate::hl7v2::intake::PID_30;
use crate::hl7v2::number::{self, Why};
use crate::hl7v2::origin::OtherSpecimen;
use crate::hl7v2::times;
use crate::hl7v2::vaccination;
use crate::hl7v2::visit::plan::Refusal;
use crate::hl7v2::visit::read::Unreadable;
use crate::hl7v2::visit::stored;

/// How one parsed message settled.
#[derive(Debug)]
pub enum Settled {
    /// The ingest committed the message, or found it committed.
    Ingested(Box<Ingested>),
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
    /// A message carrying results names no clinician, and its sender is no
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
    /// A result withdraws one stored before (OBX-11 `D` or `W`), by its place
    /// among the OBX segments.
    Withdrawn(usize),
    /// A document message has this event (MSH-9.2), which brings no new
    /// document with its content.
    DocumentEvent(String),
    /// The value of each result named reached no value of the Bundle, so an
    /// accepted message would lose it.
    Lost(Vec<Location>),
    /// The patient number of the message is missing, or is one its source does
    /// not take.
    PatientNumber(number::Refusal),
    /// A time of the message names no zone, or a result is from after it.
    Time(times::Fault),
    /// The patient is unknown and their registration is still on its way, so
    /// the message may be sent again.
    Registering,
    /// The patient is unknown and their registration failed for good, for this
    /// reason of the inbound intake.
    RegistrationParked(String),
    /// The visit of the message is not stored.
    Visit(stored::Fault),
    /// The patient event could not be stored in the inbound intake, so the
    /// message may be sent again.
    Unstored,
    /// A patient trigger names no identifier its event can be keyed by.
    Unidentified(crate::hl7v2::intake::Unidentified),
}

/// A PID-3 assigning authority the identifier registry did not settle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsettled {
    /// The assigning authority searched.
    pub authority: String,
    /// The `uri` of each registration: none, or more than one.
    pub systems: Vec<String>,
}

/// Returns each PID-3 assigning authority the registry left unsettled in a
/// run's `outcomes`, each once.
///
/// The patient's identifier is the source identifier the identity source is
/// asked by, so one with no system refuses the message before the ingest.
#[must_use]
pub fn unsettled(outcomes: &[Outcome]) -> Vec<Unsettled> {
    let mut found: Vec<Unsettled> = Vec::new();
    for outcome in outcomes {
        let (at, authority, systems) = match outcome {
            Outcome::Unregistered { at, authority, .. } => (at, authority, Vec::new()),
            Outcome::RegistryAmbiguous {
                at,
                authority,
                systems,
                ..
            } => (at, authority, systems.clone()),
            _ => continue,
        };
        let unsettled = Unsettled {
            authority: authority.clone(),
            systems,
        };
        if at.segment == "PID" && at.field == Some(3) && !found.contains(&unsettled) {
            found.push(unsettled);
        }
    }
    found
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

impl Unsettled {
    /// Returns the `ERR` of the authority, at PID-3.
    fn error(&self) -> Error {
        Error {
            severity: Severity::Error,
            location: Some(Location::segment("PID", 1).with_field(3)),
            code: ErrorCode::Application,
            text: self.text(),
        }
    }

    /// Returns what PID-3 lacks, for an `ERR` text.
    fn text(&self) -> String {
        if self.systems.is_empty() {
            return format!(
                "PID-3 names the assigning authority {}, which no identifier NamingSystem on the terminology server registers, so the patient identifier has no system",
                self.authority
            );
        }
        format!(
            "PID-3 names the assigning authority {}, which more than one identifier NamingSystem on the terminology server registers ({}), so the patient identifier has no system",
            self.authority,
            self.systems.join(", ")
        )
    }
}

/// What one settled message produced, for the log.
#[derive(Debug, Default)]
pub struct Tally {
    /// The run's counted outcomes by kind, when the run completed.
    pub outcomes: BTreeMap<&'static str, usize>,
    /// The entries the ingest committed.
    pub committed: usize,
    /// The entries the ingest skipped.
    pub skipped: usize,
    /// The places of the observations that are kept as text beside a
    /// vaccination.
    pub beside: BTreeSet<usize>,
    /// Why the visit the message tells of is not kept, when it is not.
    pub visit_unkept: Option<&'static str>,
}

impl Tally {
    /// Counts what `ingested` stored. A visit a mapping of the site's own took is
    /// kept as well.
    pub(super) fn stored(&mut self, ingested: &Ingested) {
        self.committed = ingested.committed().count();
        self.skipped = ingested.skipped().count();
        if ingested
            .committed()
            .any(|stored| stored.resource_type == "Encounter")
        {
            self.visit_unkept = None;
        }
    }
}

/// Returns the acknowledgment code and the `ERR` segments `settled` owes.
#[must_use]
pub fn acknowledgment(settled: &Settled) -> (Code, Vec<Error>) {
    match settled {
        Settled::Ingested(_) | Settled::Registered { .. } => (Code::Accept, Vec::new()),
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
                "the message names no clinician (EVN-5, OBX-16, ORC-12, OBR-16 or RXA-10) to be the composer of its results",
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
        | Settled::TableMaps
        | Settled::Unrecorded
        | Settled::Unstored => of_receiver(settled),
        Settled::Unregistered(unsettled) => (
            Code::Error,
            unsettled.iter().map(Unsettled::error).collect(),
        ),
        Settled::Withdrawn(sequence) => withdrawn(*sequence),
        Settled::DocumentEvent(event) => other_event(event),
        Settled::Lost(results) => (Code::Error, results.iter().map(value_lost).collect()),
        Settled::PatientNumber(refusal) => refused_number(refusal),
        Settled::Time(fault) => of_times(fault),
        Settled::Registering => of_registration(None),
        Settled::RegistrationParked(reason) => of_registration(Some(reason)),
        Settled::Visit(fault) => of_visit(fault),
        Settled::Unidentified(unidentified) => one(
            Code::Error,
            Some((unidentified.segment, unidentified.field)),
            ErrorCode::RequiredFieldMissing,
            unidentified.to_string(),
        ),
        Settled::Undomained => undomained(),
        Settled::Processing(id) => of_processing(id.as_deref()),
        Settled::Specimen(specimen) => of_specimen(specimen),
        Settled::Vaccination(changed) => of_vaccination(*changed),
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

/// Returns what the sender is told of the observations at the places `beside`,
/// which are stored where no query finds them by their meaning.
pub(super) fn kept_as_text(beside: &BTreeSet<usize>) -> Vec<Error> {
    beside
        .iter()
        .map(|place| Error {
            severity: Severity::Information,
            location: Some(Location::segment("OBX", *place)),
            code: ErrorCode::Accepted,
            text: String::from(
                "this observation is kept as text with the vaccination, and cannot be searched by its meaning",
            ),
        })
        .collect()
}

/// Returns the answer to a message that `settled` for a reason of the receiver's
/// own, which says nothing about its content.
fn of_receiver(settled: &Settled) -> (Code, Vec<Error>) {
    let (code, text) = match settled {
        Settled::Routes => (
            Code::Error,
            "the receiver's routes could not be read; send the message again",
        ),
        // NOTE: HL7 v2.5.1 §2.9.2.2: a face switched off fails the message for a reason
        // unrelated to its content, so AR, and the sender resends it once it is on.
        Settled::SwitchedOff => (
            Code::Reject,
            "the receiver is switched off; send the message again later",
        ),
        // NOTE: HL7 v2.5.1 §2.9.2.2: no message can be read without the maps, a reason
        // unrelated to its content, so AR, and the sender resends it once they are there.
        Settled::TableMaps => (
            Code::Reject,
            "the receiver cannot translate codes yet; send the message again later",
        ),
        Settled::Unrecorded => (
            Code::Reject,
            "the message could not be recorded in the audit trail",
        ),
        _ => (
            Code::Error,
            "the patient event could not be stored in the inbound intake; send the message again",
        ),
    };
    one(code, None, ErrorCode::Application, String::from(text))
}

/// Returns the answer to a message whose patient is unknown: their
/// registration is on its way, or was `parked` for a reason.
fn of_registration(parked: Option<&str>) -> (Code, Vec<Error>) {
    // NOTE: HL7 v2.5.1 §2.9.2.2: a registration that is not applied yet is a reason unrelated
    // to the content, so AR, and the sender sends the message again.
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
    one(
        Code::Error,
        Some(facility.field),
        ErrorCode::Application,
        format!(
            "{} is not a facility of a sender this receiver accepts",
            facility.display()
        ),
    )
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
        Settled::PatientNumber(refusal) => Some((
            match refusal.why {
                Why::Missing => "patient-number-missing",
                Why::NoSystem => "patient-number-without-domain",
            },
            of_number(refusal.why).1,
        )),
        Settled::Time(times::Fault::NoZone(_)) => Some(("time-zone-missing", NO_TIME_ZONE)),
        Settled::Time(times::Fault::Ahead(_)) => Some(("result-time-after-message", RESULT_AHEAD)),
        Settled::NoIntake => Some(("patient-not-registered", NO_INTAKE)),
        Settled::Registering => Some(("patient-being-registered", REGISTERING)),
        Settled::RegistrationParked(_) => Some(("registration-parked", PARKED)),
        Settled::NoDeath => Some(("death-not-registered", NO_DEATH)),
        Settled::Withdrawn(_) => Some(("result-withdrawn", WITHDRAWN)),
        Settled::DocumentEvent(_) => Some((
            "document-event-not-taken",
            "the message changes, replaces, cancels or announces a document, and this receiver stores a new document alone (MDM^T02): bring the record up to date by hand",
        )),
        Settled::Visit(fault) => reason_of_visit(fault),
        Settled::Lost(_) => Some((
            "value-lost",
            "the message holds a value or a code this receiver cannot store, so nothing of it is stored",
        )),
        Settled::Vaccination(changed) => Some(match changed.change {
            vaccination::Change::Update => ("vaccination-changed", VACCINATION_CHANGED),
            vaccination::Change::Delete => ("vaccination-deleted", VACCINATION_DELETED),
        }),
        Settled::Refused(refused) => match refused.cause()? {
            Cause::NumberReused => Some((
                "message-number-reused",
                "the sender used the MSH-10 of a committed message for another one, which is not stored",
            )),
            Cause::PatientUnknown => Some(("patient-unknown", UNKNOWN)),
            Cause::DomainUnknown => Some(("patient-domain-unknown", DOMAIN_UNKNOWN)),
            Cause::AwaitsDecision => Some(("awaits-a-decision", AWAITS_DECISION)),
            Cause::NothingMapped => None,
        },
        _ => None,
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

/// What a person has to do about a time without a zone.
const NO_TIME_ZONE: &str = "a time of the message names no time zone, and the source of this sender names none either: set its time_zone, such as Europe/Amsterdam, then send the message again";

/// What a person has to do about a result from after its own message.
const RESULT_AHEAD: &str = "a result is dated after the message that brings it: correct the clock of the device or the time_zone of the source, then send the message again";

/// Returns the answer to a message whose times refuse it.
// NOTE: HL7 v2.5.1 §2.9.2.2: without a zone the setting is missing and not the message's
// content, so AR, and the sender keeps the message and sends it again.
fn of_times(fault: &times::Fault) -> (Code, Vec<Error>) {
    let (code, at, text) = match fault {
        times::Fault::NoZone(at) => (Code::Reject, at, NO_TIME_ZONE),
        times::Fault::Ahead(at) => (Code::Error, at, RESULT_AHEAD),
    };
    let error = Error {
        severity: Severity::Error,
        location: Some(at.clone()),
        code: ErrorCode::Application,
        text: String::from(text),
    };
    (code, vec![error])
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
const UNKNOWN: &str = "the identity source knows no patient by this number: correct the number at the sender or register the patient, then send the message again";

/// What a sender has to do about a patient whose registration is on its way.
const REGISTERING: &str = "the patient is being registered; send the message again";

/// What a person has to do about a patient whose registration failed.
const PARKED: &str = "the registration of this patient failed and is parked in the inbound intake: settle it there, then send the message again";

/// What a person has to do about a domain the identity source does not know.
const DOMAIN_UNKNOWN: &str = "the identity source does not know the domain of this patient number: correct the domains of the source or add the domain there, then send the message again";

/// What has to happen before a composition that stands in the record of another
/// person changes.
const AWAITS_DECISION: &str = "two patients were separated again and this result stands in the record of the other one: a person decides about it in the failures queue of the bridge, then send the message again";

/// What a person has to do about a withdrawn result.
const WITHDRAWN: &str = "the sender withdraws a result it sent before as deleted or wrong, and the record still holds it: correct the record by hand";

/// Returns the answer to a message whose OBX at `sequence` withdraws a result.
fn withdrawn(sequence: usize) -> (Code, Vec<Error>) {
    let error = Error {
        severity: Severity::Error,
        location: Some(Location::segment("OBX", sequence).with_field(11)),
        code: ErrorCode::Application,
        text: String::from(WITHDRAWN),
    };
    (Code::Error, vec![error])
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

/// Returns the `ERR` of what the run lost at `at`: the value of a result
/// (OBX-5), or a code its content means something else without.
fn value_lost(at: &Location) -> Error {
    let (code, text) = if at.segment == "OBX" && at.field == Some(5) {
        (
            ErrorCode::Application,
            "the value of this result cannot be stored, so nothing of the message is",
        )
    } else {
        (
            ErrorCode::TableValue,
            "this value cannot be stored whole, or the terminology server has no translation for its code, and the content means something else without it, so nothing of the message is stored",
        )
    };
    Error {
        severity: Severity::Error,
        location: Some(at.clone()),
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
            location: Some(location),
            code: ErrorCode::Application,
            text: format!(
                "the specimen has the role {}, and this receiver takes results of a patient's own specimen (P) alone",
                specimen.role
            ),
        }],
    )
}

/// What a person has to do about a changed vaccination.
const VACCINATION_CHANGED: &str = "the sender changes a vaccination it sent before, and the record still holds it as it was: correct the record by hand";

/// What a person has to do about a deleted vaccination.
const VACCINATION_DELETED: &str = "the sender deletes a vaccination it sent before, and the record still holds it: correct the record by hand";

/// Returns the answer to a message with `changed`, an RXA that changes or
/// deletes a vaccination sent before.
fn of_vaccination(changed: vaccination::Changed) -> (Code, Vec<Error>) {
    let (segment, sequence, field) = changed.at();
    let text = match changed.change {
        vaccination::Change::Update => VACCINATION_CHANGED,
        vaccination::Change::Delete => VACCINATION_DELETED,
    };
    let location = Location::segment(segment, sequence).with_field(field);
    (
        Code::Error,
        vec![Error {
            severity: Severity::Error,
            location: Some(location),
            code: ErrorCode::Application,
            text: String::from(text),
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
            location: at.map(|(segment, field)| Location::segment(segment, 1).with_field(field)),
            code: error,
            text,
        }],
    )
}

/// Returns the answer to a refusal of the ingest.
///
/// The status judged is the CDR's own when the CDR answered, since the status
/// table may render a CDR's refusal of the content (`400`, `422`) as a
/// gateway or server status of the facade. A status no content change can
/// clear is `AR`: a `5xx` (the CDR failed or could not be reached), a `401`,
/// `403` or `407` (the CDR refused the bridge's own credentials), a `408`
/// and a `429`. Every other refusal is about the message and is `AE`, so a
/// sender never resends a message the CDR refuses for its content (MSA-1,
/// HL7 table 0008, original mode, HL7 v2.5.1 §2.9.2.2; the split is our own
/// design over its two definitions).
fn of_refusal(refused: &Refused) -> (Code, Vec<Error>) {
    let unknown = match refused.cause() {
        Some(Cause::PatientUnknown) => Some(UNKNOWN),
        Some(Cause::DomainUnknown) => Some(DOMAIN_UNKNOWN),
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
    if refused.cause() == Some(Cause::AwaitsDecision) {
        // NOTE: HL7 v2.5.1 §2.9.2.2: nothing is wrong with the message, so AR, and the sender keeps
        // it and sends it again.
        return one(
            Code::Reject,
            None,
            ErrorCode::Application,
            String::from(AWAITS_DECISION),
        );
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
    let status = refused.upstream().unwrap_or(refused.status());
    let unrelated = status.is_server_error()
        || [
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::PROXY_AUTHENTICATION_REQUIRED,
            StatusCode::REQUEST_TIMEOUT,
            StatusCode::TOO_MANY_REQUESTS,
        ]
        .contains(&status);
    let code = if unrelated { Code::Reject } else { Code::Error };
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
        location: None,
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
    let (code, error_code, location) = match error {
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
    (
        code,
        vec![Error {
            severity: Severity::Error,
            location,
            code: error_code,
            text: error.to_string(),
        }],
    )
}

/// Returns the warning beside an `AA` that the part of the message at `at` was
/// left aside, and `why`.
pub(super) fn left_aside(at: Location, why: &str) -> Error {
    Error {
        severity: Severity::Warning,
        location: Some(at),
        code: ErrorCode::Application,
        text: String::from(why),
    }
}

/// Returns the answer to a message whose visit is not stored: `AR` when it is
/// to be sent again as it is, and else `AE` at the field at fault.
fn of_visit(fault: &stored::Fault) -> (Code, Vec<Error>) {
    let (code, at) = match fault {
        stored::Fault::Contended | stored::Fault::State(_) => (Code::Reject, None),
        stored::Fault::Record(refused) => return of_refusal(refused),
        stored::Fault::Unreadable(Unreadable::Unordered) => (Code::Error, Some(("EVN", 2))),
        stored::Fault::Unreadable(Unreadable::Time { segment, field }) => {
            (Code::Error, Some((*segment, *field)))
        }
        stored::Fault::Refused(Refusal::Unknown | Refusal::Unstarted) => {
            (Code::Error, Some(("PV1", 44)))
        }
        stored::Fault::Refused(Refusal::Cancelled | Refusal::ChangedSince)
        | stored::Fault::Gone
        | stored::Fault::OtherPatient => (Code::Error, Some(("PV1", 19))),
    };
    one(code, at, ErrorCode::Application, fault.to_string())
}

/// Returns the reason a message whose visit is not stored enters the failures
/// queue with.
fn reason_of_visit(fault: &stored::Fault) -> Option<(&'static str, &'static str)> {
    match fault {
        stored::Fault::Unreadable(_) | stored::Fault::Refused(Refusal::Unstarted) => Some((
            "visit-time-missing",
            "the message does not say when its visit began, ended or changed: complete it at the sender and send it again",
        )),
        stored::Fault::Refused(Refusal::Unknown) => Some((
            "visit-unknown",
            "the bridge holds no visit of this number, and the message does not say when it began: send the admission first",
        )),
        stored::Fault::Refused(Refusal::Cancelled) => Some((
            "visit-cancelled",
            "the visit was cancelled before this message: send the admission again if it did take place",
        )),
        stored::Fault::Refused(Refusal::ChangedSince) => Some((
            "visit-changed-since",
            "the message cancels a visit that a later message changed: check at the sender whether the visit took place",
        )),
        stored::Fault::Gone => Some((
            "visit-not-in-record",
            "the visit was removed from the record after it was stored: enter the change by hand",
        )),
        stored::Fault::OtherPatient => Some((
            "visit-of-another-patient",
            "the visit of this number is stored for another patient: check the patient at the sender",
        )),
        stored::Fault::Contended | stored::Fault::State(_) | stored::Fault::Record(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Settled, acknowledgment, reason};
    use crate::facade::ingest::Refused;
    use crate::facade::outcome::{Issue, IssueType};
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
                .all(|error| error.code == ErrorCode::Application && error.location.is_none())
        );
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
            let location = error.location.as_ref().expect("the field is named");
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
            .and_then(|error| error.location.as_ref())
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
            .and_then(|error| error.location.as_ref())
            .expect("the field is named");
        assert_eq!(
            ("MSH", Some(10)),
            (location.segment.as_ref(), location.field)
        );
    }
}
