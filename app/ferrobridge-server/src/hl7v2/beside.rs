// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The observations beside a vaccination, kept word for word with it.
//!
//! An OBX in the ORDER group of a vaccination (HL7 v2.5.1 §4.17.6, `VXU_V04`)
//! says who paid for it, which leaflet the patient got or how an earlier dose
//! went. Which one it is stands only in its code, and no published archetype
//! holds every kind. The Reference Model keeps the "original content
//! corresponding to the openEHR content at this node" in the `FEEDER_AUDIT`
//! (RM Common IM, `FEEDER_AUDIT.original_content`), so the segments stand
//! there as the sender wrote them. No specification governs this use: our own
//! design.
//!
//! A note that stands beside the source of a vaccination told from history
//! (RXA-9 repeats) goes the same way, since the action has one comment.
//!
//! A result of a laboratory never goes this way, since nobody would find it.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Location, Message, Segment};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::OriginalContent;

/// The formalism the kept segments are written in: HL7's own media type of
/// a v2 message in its vertical bar encoding.
pub const FORMALISM: &str = "x-application/hl7-v2+er7";

/// The notes of an administration, RXA-9.
const NOTES: usize = 9;

/// The table whose codes say who tells of a vaccination (HL7 table NIP001).
const SOURCES: &str = "NIP001";

/// Its code for a vaccination given by the one who tells of it.
const NEW_RECORD: &str = "00";

/// The observations of a message that are kept as text.
#[derive(Default, Clone, PartialEq, Eq)]
pub struct Beside {
    /// The segments of each vaccination that has any, by the place of its
    /// `Immunization` among the entries of the Bundle.
    pub texts: BTreeMap<usize, String>,
    /// The place of each OBX among the OBX segments of the message, with that of
    /// its RXA among the RXA segments, both from one.
    pub places: BTreeMap<usize, usize>,
    /// The place of each RXA whose notes (RXA-9) stand beside the source of its
    /// information, among the RXA segments of the message, from one.
    pub notes: BTreeSet<usize>,
}

/// The segments can hold anything a sender says of a patient, so they are left
/// out.
impl std::fmt::Debug for Beside {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Beside")
            .field("places", &self.places)
            .field("notes", &self.notes)
            .finish_non_exhaustive()
    }
}

impl Beside {
    /// Returns the places of what is kept as text, each with that of its RXA.
    #[must_use]
    pub fn told(&self) -> Vec<(usize, Location)> {
        let notes = self
            .notes
            .iter()
            .map(|rxa| (*rxa, Location::segment("RXA", *rxa).with_field(NOTES)));
        let observations = self
            .places
            .iter()
            .map(|(place, rxa)| (*rxa, Location::segment("OBX", *place)));
        notes.chain(observations).collect()
    }

    /// Returns the segments of each vaccination as the original content of its
    /// composition.
    #[must_use]
    pub fn contents(&self) -> BTreeMap<usize, OriginalContent> {
        self.texts
            .iter()
            .map(|(position, text)| {
                let content = OriginalContent {
                    text: text.clone(),
                    formalism: String::from(FORMALISM),
                };
                (*position, content)
            })
            .collect()
    }

    /// Whether `kept`, what the composition of a vaccination keeps as it was
    /// sent, says what this message says beside the one at `position`.
    #[must_use]
    pub fn stands_in(&self, position: usize, kept: Option<&OriginalContent>) -> bool {
        let said = self.texts.get(&position).map_or_default(|text| says(text));
        kept.map_or(said.is_empty(), |kept| {
            kept.formalism == FORMALISM && says(&kept.text) == said
        })
    }
}

/// Returns what the segments of `text` say of their vaccination.
///
/// A sender may count the observations through the whole message, so OBX-1 and
/// NTE-1 are left out and a sub-id (OBX-4) is told by its place. An RXA stands
/// there for its notes alone.
fn says(text: &str) -> Vec<String> {
    let mut said = Vec::new();
    let mut groups: BTreeMap<&str, usize> = BTreeMap::new();
    for segment in text.split(['\r', '\n']) {
        let Some(separator) = segment.chars().nth(3) else {
            continue;
        };
        let mut fields = segment.split(separator).enumerate();
        let id = fields.next().map_or_default(|(_, id)| id);
        for (position, field) in fields.filter(|(_, field)| !field.is_empty()) {
            match (id, position) {
                ("OBX" | "NTE", 1) => {}
                ("OBX", 4) => {
                    let next = groups.len();
                    let group = groups.entry(field).or_insert(next);
                    said.push(format!("OBX-4={group}"));
                }
                ("RXA", position) if position != NOTES => {}
                _ => said.push(format!("{id}-{position}={field}")),
            }
        }
    }
    said
}

/// Returns whether `segment`, an RXA, has a note beside the source of what it
/// tells from history.
///
/// The record has one place for both, the comment of the action, and the source
/// stands there, since it says that the dose was not given here.
fn has_note_beside_source(segment: &Segment) -> bool {
    let Some(field) = segment.field(NOTES) else {
        return false;
    };
    let (mut source, mut note) = (false, false);
    for repetition in field.repetitions() {
        let part = |place| {
            repetition
                .component(place)
                .and_then(|component| component.subcomponent(1))
                .filter(|text| !text.is_empty())
        };
        if part(3) == Some(SOURCES) {
            source |= part(1).is_some_and(|code| code != NEW_RECORD);
        } else {
            note |= part(1).or_else(|| part(2)).is_some();
        }
    }
    source && note
}

/// Returns `segment` as the message wrote it.
pub(super) fn written(segment: &Segment, separator: char) -> String {
    let mut text = String::from(segment.id());
    for field in segment.fields() {
        text.push(separator);
        text.push_str(field.written());
    }
    text
}

/// Takes the observations beside the vaccinations of `message` out of
/// `bundle` and out of `lost`, and returns their segments, after the RXA whose
/// notes have no other place.
///
/// It takes none when one of them is about the patient and no vaccination,
/// or when a vaccination has no entry: the message is refused then, and names
/// what cannot be stored.
pub fn keep(message: &Message, bundle: &mut Value, lost: &mut Vec<Location>) -> Beside {
    if message.message_type(1) != Some("VXU") {
        return Beside::default();
    }
    let separator = message.delimiters().field;
    let mut segments: Vec<Vec<String>> = Vec::new();
    let mut places = BTreeMap::new();
    let mut notes = BTreeSet::new();
    let (mut place, mut rxa) = (0_usize, 0_usize);
    // Whether the segments now read stand after an RXA and after an OBX of it.
    let (mut given, mut observed) = (false, false);
    for segment in message.segments() {
        match segment.id() {
            "ORC" => (given, observed) = (false, false),
            "RXA" => {
                rxa = rxa.saturating_add(1);
                segments.push(Vec::new());
                if has_note_beside_source(segment) {
                    notes.insert(rxa);
                    if let Some(vaccination) = segments.last_mut() {
                        vaccination.push(written(segment, separator));
                    }
                }
                (given, observed) = (true, false);
            }
            "OBX" => {
                place = place.saturating_add(1);
                if !given {
                    return Beside::default();
                }
                observed = true;
                places.insert(place, rxa);
            }
            _ => {}
        }
        if observed
            && matches!(segment.id(), "OBX" | "NTE")
            && let Some(vaccination) = segments.last_mut()
        {
            vaccination.push(written(segment, separator));
        }
    }
    let Some(Value::Array(entries)) = (match bundle {
        Value::Object(document) => document.get_mut("entry"),
        _ => None,
    }) else {
        return Beside::default();
    };
    let is = |entry: &Value, resource_type: &str| {
        entry
            .get("resource")
            .and_then(|resource| resource.get("resourceType"))
            .and_then(Value::as_str)
            == Some(resource_type)
    };
    let vaccinations = entries
        .iter()
        .filter(|entry| is(entry, "Immunization"))
        .count();
    if (places.is_empty() && notes.is_empty()) || vaccinations != segments.len() {
        return Beside::default();
    }
    if !places.is_empty() {
        entries.retain(|entry| !is(entry, "Observation"));
    }
    lost.retain(|at| !(at.segment == "OBX" && places.contains_key(&at.sequence)));
    let texts = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| is(entry, "Immunization"))
        .map(|(position, _)| position)
        .zip(segments)
        .filter(|(_, kept)| !kept.is_empty())
        .map(|(position, kept)| (position, kept.join("\r")))
        .collect();
    Beside {
        texts,
        places,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::{Charset, decode};
    use ferrobridge_hl7v2::parse::Location;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;

    use fhirconnect::engine::origin::OriginalContent;

    use super::{Beside, FORMALISM, keep, says};

    /// The message of `segments` after a header of `kind`, with the Bundle of
    /// `types` and every OBX of it lost.
    fn kept(kind: &str, segments: &[&str], types: &[&str]) -> (Beside, usize, Vec<usize>) {
        let mut text = format!("MSH|^~\\&|VAX|EAST|EHR|NORTH|20261204||{kind}|V-1|P|2.5.1\r");
        for segment in segments {
            text.push_str(segment);
            text.push('\r');
        }
        let decoded = decode(text.as_bytes(), Charset::Ascii).expect("ASCII");
        let message = lex(&decoded.text, decoded.charset)
            .expect("a message")
            .message;
        let entries: Vec<String> = types
            .iter()
            .map(|of| format!(r#"{{"resource":{{"resourceType":"{of}"}}}}"#))
            .collect();
        let mut bundle: Value =
            serde_json::from_str(&format!(r#"{{"entry":[{}]}}"#, entries.join(",")))
                .expect("a Bundle");
        let count = segments.iter().filter(|one| one.starts_with("OBX")).count();
        let mut lost: Vec<Location> = (1..=count)
            .map(|place| Location::segment("OBX", place).with_field(5))
            .collect();
        let beside = keep(&message, &mut bundle, &mut lost);
        let left = bundle
            .get("entry")
            .and_then(Value::as_array)
            .map_or(0, <[Value]>::len);
        (beside, left, lost.iter().map(|at| at.sequence).collect())
    }

    #[test]
    fn each_vaccination_keeps_its_own_observations_as_they_were_written() {
        let (beside, left, lost) = kept(
            "VXU^V04^VXU_V04",
            &[
                "ORC|RE||V-1",
                "RXA|0|1|20261204||141^Influenza^CVX|0.5",
                "OBX|1|CE|A-1^Paid by^L||P^Self \\T\\ others^L||||||F",
                "NTE|1||Told by the parent",
                "ORC|RE||V-2",
                "RXA|0|1|20261204||113^Tetanus^CVX|0.5",
                "ORC|RE||V-3",
                "RXA|0|1|20261204||05^Measles^CVX|0.5",
                "OBX|1|TS|A-2^Leaflet of^L||20260101||||||F",
            ],
            &[
                "Patient",
                "Immunization",
                "Observation",
                "Immunization",
                "Immunization",
            ],
        );
        let texts: Vec<(usize, &str)> = beside
            .texts
            .iter()
            .map(|(position, text)| (*position, text.as_str()))
            .collect();
        assert_eq!(
            vec![
                (
                    1,
                    "OBX|1|CE|A-1^Paid by^L||P^Self \\T\\ others^L||||||F\rNTE|1||Told by the parent"
                ),
                (3, "OBX|1|TS|A-2^Leaflet of^L||20260101||||||F"),
            ],
            texts
        );
        assert_eq!((4, Vec::<usize>::new()), (left, lost));
    }

    #[test]
    fn a_text_says_the_same_wherever_its_segments_are_counted() {
        let first = "OBX|1|TX|A-2^Earlier reaction^L|1|None||||||F\rNTE|1||Told by the parent";
        let counted = "OBX|4|TX|A-2^Earlier reaction^L|3|None||||||F||\rNTE|2||Told by the parent";
        assert_eq!(says(first), says(counted));
        assert_ne!(says(first), says(&first.replace("None", "Fever")));
        let noted = "RXA|0|1|20261204||141^Influenza^CVX|0.5|||01^Told^NIP001~^Sore";
        assert_eq!(says(noted), says(&noted.replace("0.5", "0.25")));
        assert_ne!(says(noted), says(&noted.replace("Sore", "Red")));
    }

    #[test]
    fn what_a_composition_keeps_is_held_against_the_message() {
        let kept = |text: &str, formalism: &str| OriginalContent {
            text: text.to_owned(),
            formalism: formalism.to_owned(),
        };
        let mut beside = Beside::default();
        beside.texts.insert(1, String::from("NTE|1||Fever"));
        for (position, standing, same) in [
            (1, Some(kept("NTE|2||Fever", FORMALISM)), true),
            (1, Some(kept("NTE|1||None", FORMALISM)), false),
            (1, Some(kept("NTE|1||Fever", "text/plain")), false),
            (1, None, false),
            (2, None, true),
            (2, Some(kept("NTE|1||Fever", FORMALISM)), false),
        ] {
            assert_eq!(same, beside.stands_in(position, standing.as_ref()));
        }
    }

    #[test]
    fn an_observation_of_the_patient_or_of_a_laboratory_is_never_kept_so() {
        let result = "OBX|1|NM|1^Glucose^L||5.4|mmol/L|||||F";
        for (kind, segments) in [
            (
                "VXU^V04^VXU_V04",
                vec![
                    result,
                    "ORC|RE||V-1",
                    "RXA|0|1|20261204||141^Influenza^CVX|0.5",
                ],
            ),
            ("ORU^R01^ORU_R01", vec!["OBR|1", result]),
        ] {
            let (beside, left, lost) = kept(kind, &segments, &["Observation", "Immunization"]);
            assert_eq!(Beside::default(), beside, "{kind}");
            assert_eq!((2, vec![1]), (left, lost), "{kind}");
        }
    }
}
