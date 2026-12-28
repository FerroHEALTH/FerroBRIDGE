// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answers to a message whose patient numbers are of an assigning authority the
//! terminology server does not settle.

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::map::Outcome;
use ferrobridge_hl7v2::map::terminology::Contradicted;
use ferrobridge_hl7v2::parse::{ErrorCode, Location};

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
/// asked by, so a patient with no other one refuses the message before the ingest.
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

impl Unsettled {
    /// Returns the `ERR` of the authority, at PID-3.
    fn error(&self) -> Error {
        Error {
            severity: Severity::Error,
            locations: vec![Location::segment("PID", 1).with_field(3)],
            code: ErrorCode::Application,
            text: self.text(),
        }
    }

    /// Returns what PID-3 lacks, for an `ERR` text.
    fn text(&self) -> String {
        if self.systems.is_empty() {
            return format!(
                "PID-3 names the assigning authority {}, which no identifier NamingSystem on the terminology server registers, so the patient identifier has no system, and no other number of PID-3 is in the patient_domains of the source: register the authority, and name its identifier system in patient_domains if the numbers of this sender are of it",
                self.authority
            );
        }
        format!(
            "PID-3 names the assigning authority {}, which the terminology server registers, by its name or its universal id, for more than one identifier NamingSystem ({}), so the patient identifier has no system",
            self.authority,
            self.systems.join(", ")
        )
    }
}

/// Returns the answer to a message of whose patient no number is of a known
/// authority, and that names each of `unsettled`.
pub(super) fn of_unregistered(unsettled: &[Unsettled]) -> (Code, Vec<Error>) {
    (
        Code::Error,
        unsettled.iter().map(Unsettled::error).collect(),
    )
}

/// What a sender has to do about an authority whose universal id is a domain of its
/// source, and not by the type it is sent with.
pub(super) const MISNAMED: &str = "the universal id of this assigning authority is in the patient_domains of the source, but it is not written as an OID with the type ISO or a UUID with the type UUID, and the name beside it is registered for another system, so nothing says whose patient this is: send ISO as the type of an OID, or UUID as that of a UUID, and the id without urn:oid: or urn:uuid:, then send the message again";

/// Returns the answer to a message with such patient numbers at `places`.
pub(super) fn of_misnamed(places: &[Location]) -> (Code, Vec<Error>) {
    let error = Error {
        severity: Severity::Error,
        locations: places.to_vec(),
        code: ErrorCode::Application,
        text: String::from(MISNAMED),
    };
    (Code::Error, vec![error])
}

/// What a person has to do about an authority whose name is registered without its
/// universal id.
pub(super) const WITHOUT_ID: &str = "the assigning authority of the patient number has a name that the terminology server registers and a universal id that it does not hold with it: add the universal id to the NamingSystem of the name, as the answer to the sender says, and not to the patient_domains of the source";

/// Returns the answer to a message with patient numbers at the places of
/// `contradicted`, whose name is of a domain of the source while nobody registered
/// the universal id beside it.
// NOTE: HL7 v2.5.1 §2.9.2.2: an entry on the terminology server is missing, not the message's
// content, so AR, and the sender keeps the message and sends it again.
pub(super) fn of_contradicted(contradicted: &[(Location, Contradicted)]) -> (Code, Vec<Error>) {
    let mut errors: Vec<Error> = Vec::new();
    for (at, names) in contradicted {
        let text = without_id(names);
        match errors.iter_mut().find(|error| error.text == text) {
            Some(error) => error.locations.push(at.clone()),
            None => errors.push(Error {
                severity: Severity::Error,
                locations: vec![at.clone()],
                code: ErrorCode::Application,
                text,
            }),
        }
    }
    (Code::Reject, errors)
}

/// Returns what the registry lacks to know whose number one of the authority `names`
/// is, and the entry to add.
fn without_id(names: &Contradicted) -> String {
    let Contradicted {
        name,
        registered,
        id,
        uri,
        systems,
    } = names;
    let kind = if uri.starts_with("urn:uuid:") {
        "uuid"
    } else {
        "oid"
    };
    // An entry that holds the id alone, under its own URI, does not say whose it is.
    let todo = if systems.iter().all(|system| system == uri) {
        let moved = if systems.is_empty() {
            ""
        } else {
            ", and take the id out of the one that holds it alone"
        };
        format!(
            "The terminology server registers {name} for {registered} without that id. If both are of one authority, add a uniqueId of the type {kind} with the value {id} to that NamingSystem{moved}. If they are of two, register the id in a NamingSystem of its own, with a uri that is not {uri}"
        )
    } else {
        format!(
            "The terminology server registers {name} for {registered}, and that id for more than one system ({}). Leave the id in the one NamingSystem of its authority",
            systems.join(", ")
        )
    };
    format!(
        "this patient number names the assigning authority {name} with the universal id {id}. {todo}. Do not add {uri} to the patient_domains of the source: every patient would be registered a second time. Then send the message again"
    )
}

#[cfg(test)]
mod tests {
    use super::{Contradicted, Location, of_contradicted};
    use crate::hl7v2::answer::{Settled, reason};

    fn contradicted(id: &str, uri: &str, systems: &[&str]) -> Contradicted {
        Contradicted {
            name: String::from("HOSP"),
            registered: String::from("https://h.example/mrn"),
            id: id.to_owned(),
            uri: uri.to_owned(),
            systems: systems.iter().map(|system| (*system).to_owned()).collect(),
        }
    }

    #[test]
    fn the_answer_names_the_entry_by_its_type_and_each_place_once() {
        let id = "0b6a3f9e-0000-4000-8000-000000000001";
        let uuid = contradicted(id, &format!("urn:uuid:{id}"), &[]);
        let at = |field| Location::segment("PID", 1).with_field(field);
        let (_, errors) = of_contradicted(&[(at(2), uuid.clone()), (at(3), uuid)]);
        let [error] = errors.as_slice() else {
            panic!("one ERR for one authority: {errors:?}");
        };
        assert_eq!(vec![at(2), at(3)], error.locations);
        let entry = format!("a uniqueId of the type uuid with the value {id}");
        assert!(error.text.contains(&entry), "{}", error.text);
    }

    #[test]
    fn an_id_that_an_entry_holds_alone_is_moved_to_the_one_of_the_name() {
        let uri = "urn:oid:2.999.1.1";
        let at = Location::segment("PID", 1).with_field(3);
        for (systems, is_moved) in [([].as_slice(), false), (&[uri], true)] {
            let names = contradicted("2.999.1.1", uri, systems);
            let (_, errors) = of_contradicted(&[(at.clone(), names)]);
            let text = errors.first().map(|error| error.text.as_str());
            let text = text.expect("one error");
            assert!(text.contains("add a uniqueId of the type oid"), "{text}");
            assert!(
                text.contains("with a uri that is not urn:oid:2.999.1.1"),
                "{text}"
            );
            assert_eq!(is_moved, text.contains("holds it alone"), "{text}");
        }
    }

    #[test]
    fn an_id_that_two_registrations_hold_is_left_in_one() {
        let both = ["https://h.example/mrn", "https://other.example/mrn"];
        let twice = contradicted("2.999.1.1", "urn:oid:2.999.1.1", &both);
        let at = Location::segment("PID", 1).with_field(3);
        let (_, errors) = of_contradicted(&[(at, twice)]);
        let text = errors.first().map(|error| error.text.as_str());
        let text = text.expect("one error");
        assert!(text.contains("more than one system"), "{text}");
        assert!(!text.contains("add a uniqueId"), "{text}");
    }

    #[test]
    fn the_failures_queue_has_a_reason_of_its_own() {
        let code = reason(&Settled::Contradicted(Vec::new())).map(|(code, _)| code);
        assert_eq!(Some("authority-without-universal-id"), code);
    }
}
