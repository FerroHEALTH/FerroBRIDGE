// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which numbers of a patient say who they are, and what becomes of the rest.
//!
//! PID-3 repeats, "the list of identifiers (one or more) used by the healthcare
//! facility to uniquely identify a patient" (HL7 v2.5.1 §3.4.2.3). A number in a
//! domain of its source says who the patient is. A number whose system is not
//! known is taken out of the Bundle before anybody is asked who the patient is,
//! so it can decide nothing, and its sender is told.
//!
//! A number can also name no assigning authority (CX.4 empty).
//! HL7 v2 makes the authority optional, and an analyser sends the bare
//! number a person typed or scanned. The source says which identifier system
//! such a number belongs to, and the identity source alone says whether it
//! knows it: the bridge judges no number. No specification governs the
//! setting: our own design. No refusal holds the number.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::map::Outcome;
use ferrobridge_hl7v2::map::terminology::Contradicted;
use ferrobridge_hl7v2::parse::authority::Authority;
use ferrobridge_hl7v2::parse::{Component, Field, Location, Message, Repetition};
use fhir_types::codec::Value;

use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::origin;
use crate::identity_source::domains::Domains;

/// Why the patient number of a message was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The message carries a result and names no patient.
    Missing,
    /// The number names no authority and the source no system for it.
    NoSystem,
}

/// The refusal of a patient number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// The segment and the field.
    pub at: (&'static str, usize),
    /// Why.
    pub why: Why,
}

/// What the sender is told of a number whose system is not known.
pub(super) const ASIDE: &str = "this patient number is not stored, and another one says who the patient is: it names no assigning authority, or one that no identifier NamingSystem on the terminology server registers, or more than one. Only when each number of that authority is of one person alone, which a number of an insurer or a family is not, can it be handed on to the patient index: register the authority there and name its identifier system in the patient_domains of the source, after that of the sender's own numbers";

/// What the sender is told of a number of an authority that is not one of its source.
pub(super) const FOREIGN: &str = "this patient number is not handed on to the patient index, and another one says who the patient is: its identifier system is not in the patient_domains of the source. Name it there, after that of the sender's own numbers, only when each number of that authority is of one person alone, which a number of an insurer or a family is not";

/// What the sender is told of a prior number that a merge leaves as it is.
pub(super) const UNMERGED: &str = "this prior patient number is not merged: a merge takes one prior number, of the authority that numbers the patient in PID-3 and is in the patient_domains of the source, and never merges a number into itself. Send a message for each further number of that authority";

/// What the sender is told of an authority whose name says another than its universal id.
pub(super) const CONTRADICTED: &str = "the name of this assigning authority is registered on the terminology server for another identifier system than its universal id names. The universal id says whose number it is, and the name is not used. If both are of one authority, add the universal id to the NamingSystem of the name";

/// What the sender is told of an authority whose universal id is an OID of another type.
pub(super) const UNTYPED: &str = "the universal id of this assigning authority has the form of an OID and its type is not ISO, so it was not read as one: what the terminology server registers for the name says whose number this is. Send ISO as the type of the universal id";

/// The fields of the PID that number the patient: the list, and the two fields it
/// took the place of.
const OF_PATIENT: [usize; 3] = [3, 2, 4];

/// The fields of the PID whose numbers become identifiers of the patient, the list
/// first.
const NUMBERED: [usize; 4] = [3, 2, 4, 20];

/// What became of the numbers whose system is not known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Beside {
    /// Whether a number in a domain of the source names every patient that had one.
    pub is_known: bool,
    /// The place of each number that was taken out.
    pub at: Vec<Location>,
}

/// Returns what the sender is told of the numbers at `places`, `None` for no place.
pub(super) fn told(places: Vec<Location>, why: &'static str) -> Option<Aside> {
    (!places.is_empty()).then_some((places, why))
}

/// Writes `system` into each patient identifier of `bundle` that PID-3 of
/// `message` gives without an authority.
///
/// A PID that also has a number of that system with its authority keeps the bare one
/// without: the sender says whose the other is.
///
/// A number that names an authority is left as the maps wrote it. Trailing
/// blanks are no part of a bare one, since `CX.1` is an `ST`, "left justified
/// with trailing blanks optional" (HL7 v2.5.1 §2.A.1.74); the rest goes on
/// as it came. `origins` says which PID wrote each patient, by its `fullUrl`.
///
/// # Errors
///
/// Returns [`Refusal`] for a PID-3 or MRG-1 of numbers without an authority alone
/// when `system` is `None`, and for a message that carries a result and names
/// no patient.
pub fn identify(
    bundle: &mut Value,
    message: &Message,
    system: Option<&str>,
    origins: &BTreeMap<String, Location>,
) -> Result<(), Refusal> {
    for at in [("PID", 3), ("MRG", 1)] {
        let segments = message.segments().iter();
        for segment in segments.filter(|segment| segment.id() == at.0) {
            let numbers = segment.field(at.1).map_or_default(Field::repetitions);
            if let Some(why) = refused(numbers, system) {
                return Err(Refusal { at, why });
            }
        }
    }
    let mut named = false;
    for patient in patients(bundle, message, origins) {
        named |= !patient.identifiers.is_empty();
        let (Some(system), Some(pid)) = (system, patient.pid) else {
            continue;
        };
        let mut numbers = patient.identifiers.iter().filter_map(number_of);
        if numbers.any(|(of, _)| of == system) {
            continue;
        }
        let bare: Vec<&str> = repetitions(message, pid, 3)
            .iter()
            .filter(|number| number.is_valued() && !is_assigned(number))
            .filter_map(Repetition::text)
            .collect();
        for identifier in patient.identifiers {
            let Value::Object(members) = identifier else {
                continue;
            };
            if members.contains_key("system") {
                continue;
            }
            let number = members
                .get("value")
                .and_then(Value::as_str)
                .filter(|value| bare.contains(value))
                .map(|value| value.trim_end_matches(' ').to_owned());
            if let Some(number) = number.filter(|number| !number.is_empty()) {
                members.insert(String::from("system"), Value::String(system.to_owned()));
                members.insert(String::from("value"), Value::String(number));
            }
        }
    }
    if !named && origin::carries_results(message) {
        return Err(Refusal {
            at: ("PID", 3),
            why: Why::Missing,
        });
    }
    Ok(())
}

/// Returns the place of each number of a PID in `outcomes` whose assigning
/// authority the identifier registry left unsettled.
pub(super) fn unsettled_at(outcomes: &[Outcome]) -> Vec<Location> {
    let places = outcomes.iter().filter_map(|outcome| match outcome {
        Outcome::Unregistered { at, .. } | Outcome::RegistryAmbiguous { at, .. } => Some(at),
        _ => None,
    });
    let mut found = Vec::new();
    for at in places {
        let Some(field) = at.field.filter(|field| NUMBERED.contains(field)) else {
            continue;
        };
        let place = place_of(at.sequence, field, at.repetition.unwrap_or(1));
        if at.segment == "PID" && !found.contains(&place) {
            found.push(place);
        }
    }
    found
}

/// Returns the place and the authority of each number of `outcomes` whose authority has
/// a name that is registered for another system than its universal id names.
pub(super) fn contradicted(outcomes: &[Outcome]) -> Vec<(Location, Contradicted)> {
    let mut found: Vec<(Location, Contradicted)> = Vec::new();
    for outcome in outcomes {
        if let Outcome::AuthorityContradicted { at, names } = outcome
            && !found.iter().any(|(held, _)| held == at)
        {
            found.push((at.clone(), names.clone()));
        }
    }
    found
}

/// Returns those of `contradicted` that number a patient in one of `domains` by the
/// name, while the registry says of no other authority that it has the universal id.
/// An entry that holds the id alone, under its own URI, names no other authority.
///
/// Such a number can be of the source itself, so no other number of the message says
/// who the patient is before a person has settled whose it is: the patient index can
/// know nobody by that other one, and a second record would begin.
pub(super) fn without_id(
    contradicted: &[(Location, Contradicted)],
    domains: &Domains,
) -> Vec<(Location, Contradicted)> {
    let is_open = |(at, names): &&(Location, Contradicted)| {
        let is_number = at.segment == "PID" && at.field.is_some_and(|at| OF_PATIENT.contains(&at));
        let is_elsewhere = names.systems.iter().any(|system| *system != names.uri)
            && !names.systems.contains(&names.registered);
        is_number && !is_elsewhere && domains.holds(&names.registered) && !domains.holds(&names.uri)
    };
    contradicted.iter().filter(is_open).cloned().collect()
}

/// Returns the place of each number of a patient that `bundle` holds in the system of
/// the name of its authority, while the universal id beside the name is one of `domains`
/// itself and only its type does not say so.
///
/// The source lists that id for another authority than the name, so the name would put
/// the number of one hospital in the record of a patient of the other.
pub(super) fn misnamed(
    bundle: &mut Value,
    message: &Message,
    (origins, domains): (&BTreeMap<String, Location>, &Domains),
) -> Vec<Location> {
    let mut found = Vec::new();
    for (pid, numbers) in numbered(bundle, message, origins) {
        for field in OF_PATIENT {
            for (place, number) in (1_usize..).zip(repetitions(message, pid, field)) {
                let Some(domain) = domain_of_id(number, domains) else {
                    continue;
                };
                let mut held = numbers.iter();
                if held.any(|(system, value)| *system != domain && number.text() == Some(*value)) {
                    found.push(place_of(pid, field, place));
                }
            }
        }
    }
    found
}

/// Returns the one of `domains` that the universal id beside the name of an authority is
/// as an OID or a UUID, when its type gives it no URI.
fn domain_of_id<'d>(number: &Repetition, domains: &'d Domains) -> Option<&'d str> {
    let hd = number.component(4)?;
    hd.subcomponent(1)?;
    let id = hd.subcomponent(2)?;
    if Authority::of(|part| hd.subcomponent(part))?.uri().is_some() {
        return None;
    }
    let mut accepted = domains.accepted().iter().map(String::as_str);
    accepted.find(|domain| {
        let of_id = domain.strip_prefix("urn:oid:");
        of_id.or_else(|| domain.strip_prefix("urn:uuid:")) == Some(id)
    })
}

/// Returns the place of each number of a patient in `message` whose authority has a
/// name, and beside it an OID that its type does not say to be one.
pub(super) fn untyped(message: &Message) -> Vec<Location> {
    let pids = message.segments().iter().filter(|one| one.id() == "PID");
    let mut found = Vec::new();
    for (sequence, _) in (1_usize..).zip(pids) {
        for field in OF_PATIENT {
            for (place, number) in (1_usize..).zip(repetitions(message, sequence, field)) {
                let hd = number
                    .component(4)
                    .filter(|hd| hd.subcomponent(1).is_some());
                let authority = hd.and_then(|hd| Authority::of(|part| hd.subcomponent(part)));
                if number.text().is_some() && authority.is_some_and(|one| one.is_untyped_oid()) {
                    found.push(place_of(sequence, field, place));
                }
            }
        }
    }
    found
}

/// Takes the numbers without a system out of each patient of `bundle` that has one
/// in `domains`, and returns the place of each in `message`.
///
/// A patient without a number in `domains` is left as it is, so nobody is taken for
/// somebody by what is left. `unsettled` are the places the registry did not settle.
pub fn set_aside(
    bundle: &mut Value,
    message: &Message,
    (origins, domains): (&BTreeMap<String, Location>, &Domains),
    unsettled: &[Location],
) -> Beside {
    let mut at: Vec<Location> = Vec::new();
    let mut found = false;
    let mut unknown = false;
    for patient in patients(bundle, message, origins) {
        let is_loose = |identifier: &Value| identifier.get("system").is_none();
        let mut numbers = patient.identifiers.iter().filter_map(number_of);
        let is_known = numbers.any(|(system, _)| domains.holds(system));
        found |= is_known;
        if !patient.identifiers.iter().any(is_loose) {
            continue;
        }
        if !is_known {
            unknown = true;
            continue;
        }
        let mut taken = Vec::new();
        patient.identifiers.retain(|identifier| {
            let is_kept = !is_loose(identifier);
            let value = identifier.get("value").and_then(Value::as_str);
            taken.extend(value.filter(|_| !is_kept).map(str::to_owned));
            is_kept
        });
        let Some(pid) = patient.pid else {
            at.push(Location::segment("PID", 1).with_field(3));
            continue;
        };
        at.extend(
            unsettled
                .iter()
                .filter(|place| place.sequence == pid && text_at(message, place).is_some())
                .cloned(),
        );
        for value in taken {
            let is_told = at
                .iter()
                .any(|place| place.sequence == pid && text_at(message, place) == Some(&*value));
            if !is_told {
                at.extend(places(message, pid, &value).into_iter().next());
            }
        }
    }
    Beside {
        is_known: found && !unknown,
        at,
    }
}

/// Returns the place in PID-3 of `message` of each number of a patient of `bundle`
/// whose system is not in `domains`.
pub(super) fn foreign(
    bundle: &mut Value,
    message: &Message,
    (origins, domains): (&BTreeMap<String, Location>, &Domains),
) -> Vec<Location> {
    let mut found = Vec::new();
    for (pid, numbers) in numbered(bundle, message, origins) {
        for (_, value) in numbers
            .into_iter()
            .filter(|(system, _)| !domains.holds(system))
        {
            let mut listed = places(message, pid, value);
            listed.retain(|at| at.field == Some(3));
            let at = match listed.as_slice() {
                [] => continue,
                [one] => one.clone(),
                // Two authorities gave the same number, so the field is named alone.
                _ => Location::segment("PID", pid).with_field(3),
            };
            if !found.contains(&at) {
                found.push(at);
            }
        }
    }
    found
}

/// Returns why a field that holds `numbers` is refused, `None` when one of them names
/// its assigning authority or each has the `system` of its source.
fn refused(numbers: &[Repetition], system: Option<&str>) -> Option<Why> {
    let mut valued = numbers.iter().filter(|number| number.is_valued());
    if valued.clone().any(is_assigned) {
        return None;
    }
    valued.find_map(|number| {
        let text = number.text().unwrap_or_default();
        if text.trim_end_matches(' ').is_empty() {
            Some(Why::Missing)
        } else {
            system.is_none().then_some(Why::NoSystem)
        }
    })
}

/// Whether `number` names an assigning authority (CX.4).
fn is_assigned(number: &Repetition) -> bool {
    number.component(4).is_some_and(Component::is_valued)
}

/// Returns the system and the value of `identifier`, when it has both.
fn number_of(identifier: &Value) -> Option<(&str, &str)> {
    let member = |name| {
        let text = identifier.get(name).and_then(Value::as_str);
        text.filter(|text| !text.is_empty())
    };
    Some((member("system")?, member("value")?))
}

/// Returns the place of a repetition of `field` of the PID `sequence`.
fn place_of(sequence: usize, field: usize, repetition: usize) -> Location {
    let mut at = Location::segment("PID", sequence).with_field(field);
    at.repetition = Some(repetition);
    at
}

/// Returns the repetitions of `field` of the PID `sequence` of `message`.
fn repetitions(message: &Message, sequence: usize, field: usize) -> &[Repetition] {
    let mut pids = message.segments().iter().filter(|one| one.id() == "PID");
    pids.nth(sequence.saturating_sub(1))
        .and_then(|pid| pid.field(field))
        .map_or_default(Field::repetitions)
}

/// Returns the number at `place`, `None` when it holds none.
fn text_at<'m>(message: &'m Message, place: &Location) -> Option<&'m str> {
    let numbers = repetitions(message, place.sequence, place.field?);
    numbers.get(place.repetition?.checked_sub(1)?)?.text()
}

/// Returns each place of the PID `sequence` that holds the number `value`, those of
/// PID-3 first.
fn places(message: &Message, sequence: usize, value: &str) -> Vec<Location> {
    let mut found = Vec::new();
    for field in NUMBERED {
        for (place, number) in (1_usize..).zip(repetitions(message, sequence, field)) {
            if number.text() == Some(value) {
                found.push(place_of(sequence, field, place));
            }
        }
    }
    found
}

/// A `Patient` of a Bundle.
struct Patient<'b> {
    /// The PID it was written from, from 1; `None` when that is not known.
    pid: Option<usize>,
    /// Its identifiers.
    identifiers: &'b mut Vec<Value>,
}

/// Returns the PID of each patient of `bundle` that was written from a known one, with
/// the system and the value of each number of theirs that has both.
fn numbered<'b>(
    bundle: &'b mut Value,
    message: &Message,
    origins: &BTreeMap<String, Location>,
) -> Vec<(usize, Vec<(&'b str, &'b str)>)> {
    let known = patients(bundle, message, origins).into_iter();
    let known = known.filter_map(|Patient { pid, identifiers }| Some((pid?, identifiers)));
    known
        .map(|(pid, identifiers)| {
            let identifiers: &'b [Value] = identifiers;
            (pid, identifiers.iter().filter_map(number_of).collect())
        })
        .collect()
}

/// Returns each `Patient` of `bundle` that has identifiers, with the PID of
/// `message` it was written from: the only one, or the one `origins` names.
fn patients<'b>(
    bundle: &'b mut Value,
    message: &Message,
    origins: &BTreeMap<String, Location>,
) -> Vec<Patient<'b>> {
    let mut pids = message.segments().iter().filter(|one| one.id() == "PID");
    let is_alone = pids.next().is_some() && pids.next().is_none();
    let Value::Object(document) = bundle else {
        return Vec::new();
    };
    let Some(Value::Array(entries)) = document.get_mut("entry") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries {
        let origin = entry.get("fullUrl").and_then(Value::as_str);
        let origin = origin.and_then(|url| origins.get(url));
        let origin = origin.filter(|at| at.segment == "PID");
        let pid = if is_alone {
            Some(1)
        } else {
            origin.map(|at| at.sequence)
        };
        if let Value::Object(entry) = entry
            && let Some(Value::Object(resource)) = entry.get_mut("resource")
            && resource.get("resourceType").and_then(Value::as_str) == Some("Patient")
            && let Some(Value::Array(identifiers)) = resource.get_mut("identifier")
        {
            found.push(Patient { pid, identifiers });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{
        Contradicted, Domains, Location, Refusal, Value, Why, identify, set_aside, without_id,
    };

    const SYSTEM: &str = "https://example.org/fhir/sid/mrn";

    /// Identifies the patient of a result whose PID-3 is `written`, and
    /// returns the system and the value the Bundle holds then.
    fn identified(
        written: &str,
        system: Option<&str>,
    ) -> Result<(Option<String>, Option<String>), Refusal> {
        let text = format!(
            "MSH|^~\\&|LAB|NORTHLAB|||20260925143000||ORU^R01|1|P|2.4\r\
             PID|1||{written}\r\
             OBX|1|ST|Chol||5.4\r"
        );
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let value = written.split('^').next().unwrap_or_default();
        let identifier = if value.is_empty() {
            String::new()
        } else {
            format!(r#","identifier":[{{"value":"{value}"}}]"#)
        };
        let mut bundle: Value = serde_json::from_str(&format!(
            r#"{{"resourceType":"Bundle","entry":[{{"resource":{{"resourceType":"Patient"{identifier}}}}}]}}"#
        ))
        .expect("a JSON document");
        let origins = BTreeMap::new();
        identify(&mut bundle, &message, system, &origins)?;
        let held = super::patients(&mut bundle, &message, &origins);
        let member = |name| {
            held.first()
                .and_then(|patient| patient.identifiers.first())
                .and_then(|identifier| identifier.get(name))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        Ok((member("system"), member("value")))
    }

    #[test]
    fn a_bare_number_takes_the_system_of_its_source_whatever_it_looks_like() {
        for written in [
            "7",
            "10234",
            "9434765919",
            "1-2345",
            " 10234",
            "Test patient",
        ] {
            assert_eq!(
                identified(written, Some(SYSTEM)),
                Ok((Some(String::from(SYSTEM)), Some(String::from(written)))),
                "{written:?}"
            );
        }
    }

    // NOTE: HL7 v2.5.1 §2.A.1.74: an `ST` has "trailing blanks optional", so they say nothing.
    #[test]
    fn a_trailing_blank_is_no_part_of_a_number() {
        assert_eq!(
            identified("10234  ", Some(SYSTEM)),
            Ok((Some(String::from(SYSTEM)), Some(String::from("10234"))))
        );
    }

    #[test]
    fn a_number_that_names_its_authority_is_left_as_it_is() {
        assert_eq!(
            identified("H-1^^^NORTHLAB^MR", Some(SYSTEM)),
            Ok((None, Some(String::from("H-1"))))
        );
    }

    /// Two patients in one message: the second has only a number of an authority
    /// nobody registered, which reads as the bare number of the first.
    #[test]
    fn a_bare_number_of_one_patient_is_never_given_to_another() {
        let text = "MSH|^~\\&|LAB|NORTHLAB|||20260925143000||ORU^R01|1|P|2.4\r\
                    PID|1||10234\rOBX|1|ST|Chol||5.4\r\
                    PID|2||10234^^^INSURER^HC\rOBX|1|ST|Chol||5.4\r";
        let message = lex(text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let mut bundle: Value = serde_json::from_str(
            r#"{"resourceType":"Bundle","entry":[
                {"fullUrl":"urn:a","resource":{"resourceType":"Patient","identifier":[{"value":"10234"}]}},
                {"fullUrl":"urn:b","resource":{"resourceType":"Patient","identifier":[{"value":"10234"}]}}
            ]}"#,
        )
        .expect("a JSON document");
        let origins = BTreeMap::from([
            (String::from("urn:a"), Location::segment("PID", 1)),
            (String::from("urn:b"), Location::segment("PID", 2)),
        ]);
        identify(&mut bundle, &message, Some(SYSTEM), &origins).expect("a number for each");
        let domains = Domains::new(vec![String::from(SYSTEM)], "the test");
        let unsettled = [super::place_of(2, 3, 1)];
        let beside = set_aside(&mut bundle, &message, (&origins, &domains), &unsettled);
        assert!(!beside.is_known, "nobody knows the second patient");
        let held = super::patients(&mut bundle, &message, &origins);
        let numbers: Vec<_> = held
            .iter()
            .map(|patient| patient.identifiers.first().and_then(super::number_of))
            .collect();
        assert_eq!(vec![Some((SYSTEM, "10234")), None], numbers);
    }

    /// The name is of the domain of the source, and the registry holds the id beside it
    /// for nobody, for itself alone, for the name as well, or for another authority.
    #[test]
    fn only_an_entry_of_another_authority_settles_an_id_beside_the_name_of_the_source() {
        const URI: &str = "urn:oid:2.999.1.1";
        const OTHER: &str = "https://other.example/mrn";
        let domains = Domains::new(vec![String::from(SYSTEM)], "the test");
        for (systems, is_open) in [
            ([].as_slice(), true),
            (&[URI], true),
            (&[SYSTEM, OTHER], true),
            (&[SYSTEM, URI], true),
            (&[OTHER], false),
            (&[URI, OTHER], false),
        ] {
            let names = Contradicted {
                name: String::from("HOSP"),
                registered: String::from(SYSTEM),
                id: String::from("2.999.1.1"),
                uri: String::from(URI),
                systems: systems.iter().map(|system| String::from(*system)).collect(),
            };
            let contradicted = [(super::place_of(1, 3, 1), names)];
            let found = without_id(&contradicted, &domains);
            assert_eq!(is_open, !found.is_empty(), "{systems:?}");
        }
    }

    #[test]
    fn a_number_of_no_domain_and_a_result_of_nobody_are_refused() {
        let why = |written, system| identified(written, system).err().map(|refusal| refusal.why);
        assert_eq!(why("10234", None), Some(Why::NoSystem));
        for written in ["", " ", "   "] {
            assert_eq!(
                why(written, Some(SYSTEM)),
                Some(Why::Missing),
                "{written:?}"
            );
            assert_eq!(why(written, None), Some(Why::Missing), "{written:?}");
        }
    }
}
