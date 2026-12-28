// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The universal id of an assigning authority that is a domain of the source, in
//! whatever spelling the message has it.
//!
//! The maps read a universal id as an OID or a UUID by its type (HL7 v2.5.1 §2.A.33,
//! `HD.3`). A sender can also write the whole URI, leave the type out or give another
//! one, and the maps then go by the name beside the id. When the id is a domain of the
//! source, the name would put a number of one hospital in the record of a patient of
//! another one. No specification governs such a spelling: our own design.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::map::Outcome;
use ferrobridge_hl7v2::map::terminology::Contradicted;
use ferrobridge_hl7v2::parse::authority::Authority;
use ferrobridge_hl7v2::parse::{Location, Message, Repetition};
use fhir_types::codec::Value;

use crate::hl7v2::number::{OF_PATIENT, number_of, patients, place_of, repetitions, value_of};
use crate::identity_source::domains::Domains;

/// How a universal id spells a domain of the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spelling {
    /// The id alone, with no type or one of another kind.
    Untyped,
    /// The whole URI of the domain, under any type.
    Whole,
    /// The id under its own type, in letters of another case or with blanks around it.
    Typed,
}

/// Returns the systems the registry holds for the authority of each number of a patient
/// in `outcomes` that it did not settle, or whose name it holds for another system than
/// the universal id names.
pub(super) fn named(outcomes: &[Outcome]) -> Vec<(Location, Vec<String>)> {
    let systems = outcomes.iter().filter_map(|outcome| match outcome {
        Outcome::AuthorityContradicted { at, names } => Some((at, vec![names.registered.clone()])),
        Outcome::RegistryAmbiguous { at, systems, .. } => Some((at, systems.clone())),
        _ => None,
    });
    systems
        .filter_map(|(at, systems)| Some((of_patient(at)?, systems)))
        .collect()
}

/// Returns the repetition of a PID that `at` stands in, `None` when it numbers no
/// patient.
fn of_patient(at: &Location) -> Option<Location> {
    let field = at.field.filter(|field| OF_PATIENT.contains(field))?;
    (at.segment == "PID").then(|| place_of(at.sequence, field, at.repetition.unwrap_or(1)))
}

/// Writes into `bundle` the domain of the source that the universal id of each patient
/// number of `message` spells, and returns the place of each with that domain.
///
/// `named` is what the registry holds for the names ([`named`]).
///
/// # Errors
///
/// Returns the place of each number whose name is registered for another system than the
/// domain its universal id spells, without the type that would say so.
pub(super) fn read(
    bundle: &mut Value,
    message: &Message,
    (origins, domains): (&BTreeMap<String, Location>, &Domains),
    named: &[(Location, Vec<String>)],
) -> Result<Vec<(Location, String)>, Vec<Location>> {
    let mut found = Vec::new();
    let mut refused = Vec::new();
    for patient in patients(bundle, message, origins) {
        let Some(pid) = patient.pid else {
            continue;
        };
        let fields = OF_PATIENT.into_iter();
        let written = fields.flat_map(|field| {
            let numbers = (1_usize..).zip(repetitions(message, pid, field));
            numbers.map(move |(place, number)| (place_of(pid, field, place), number))
        });
        for (at, number) in written {
            let spelled = spelled(number, domains).zip(value_of(number));
            let Some(((domain, spelling), text)) = spelled else {
                continue;
            };
            let hd = number.component(4);
            let uri = hd
                .and_then(|hd| Authority::of(|part| hd.subcomponent(part)))
                .and_then(|authority| authority.uri());
            let has_name = hd.is_some_and(|hd| hd.subcomponent(1).is_some());
            if spelling != Spelling::Typed && has_name {
                let mut held = patient.identifiers.iter().filter_map(number_of);
                let is_held = held.any(|(system, value)| {
                    value == text && system != domain && Some(system) != uri.as_deref()
                });
                let mut of_name = named.iter().filter(|(place, _)| *place == at);
                let is_named =
                    of_name.any(|(_, systems)| systems.iter().any(|system| system != domain));
                if is_held || is_named {
                    refused.push(at);
                    continue;
                }
            }
            if spelling == Spelling::Untyped {
                continue;
            }
            let mut held = patient.identifiers.iter().filter_map(number_of);
            // The name is registered for the domain the id spells.
            let is_read = held.any(|(system, value)| system == domain && value == text);
            let identifier = patient.identifiers.iter_mut().find(|identifier| {
                let system = identifier.get("system").and_then(Value::as_str);
                let value = identifier.get("value").and_then(Value::as_str);
                value == Some(text) && (system.is_none() || system == uri.as_deref())
            });
            if let Some(Value::Object(members)) = identifier {
                members.insert(String::from("system"), Value::String(domain.to_owned()));
                found.push((at, domain.to_owned()));
            } else if is_read {
                found.push((at, domain.to_owned()));
            }
        }
    }
    if refused.is_empty() {
        Ok(found)
    } else {
        Err(refused)
    }
}

/// Returns the one of `domains` that the universal id of `number` spells, and how, when
/// the maps do not read it as that domain by themselves.
// NOTE: RFC 9562 §4: a UUID is written in lower case and read in either; RFC 8141 §3.1: so are
// the `urn` scheme and the namespace id of a URN. HL7 v2.5.1 §2.A.1.74: blanks behind an `ST` are optional.
fn spelled<'d>(number: &Repetition, domains: &'d Domains) -> Option<(&'d str, Spelling)> {
    let hd = number.component(4)?;
    let id = hd.subcomponent(2)?.trim_matches(' ');
    let uri = Authority::of(|part| hd.subcomponent(part))?.uri();
    let mut accepted = domains.accepted().iter().map(String::as_str);
    accepted.find_map(|domain| {
        let of_id = domain
            .strip_prefix("urn:oid:")
            .or_else(|| domain.strip_prefix("urn:uuid:"));
        if id == domain || (of_id.is_some() && id.eq_ignore_ascii_case(domain)) {
            return Some((domain, Spelling::Whole));
        }
        if !of_id?.eq_ignore_ascii_case(id) {
            return None;
        }
        match &uri {
            Some(uri) if uri == domain => None,
            Some(uri) if uri.replace(' ', "").eq_ignore_ascii_case(domain) => {
                Some((domain, Spelling::Typed))
            }
            _ => Some((domain, Spelling::Untyped)),
        }
    })
}

/// Takes the numbers `read` found a domain for out of `unsettled`, and lets each of
/// `contradicted` name that domain, so what the registry said of the other spelling is
/// told of none of them.
pub(super) fn settle(
    read: &[(Location, String)],
    unsettled: &mut Vec<Location>,
    contradicted: &mut Vec<(Location, Contradicted)>,
) {
    unsettled.retain(|place| !read.iter().any(|(at, _)| at == place));
    for (at, names) in contradicted.iter_mut() {
        let place = of_patient(at);
        let domain = read.iter().find(|(at, _)| Some(at) == place.as_ref());
        if let Some((_, domain)) = domain {
            names.uri.clone_from(domain);
        }
    }
    contradicted.retain(|(_, names)| names.registered != names.uri);
}
