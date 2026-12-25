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
//! A result of a laboratory never goes this way, since nobody would find it.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Location, Message, Segment};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::OriginalContent;

/// The formalism the kept segments are written in: HL7's own media type of
/// a v2 message in its vertical bar encoding.
pub const FORMALISM: &str = "x-application/hl7-v2+er7";

/// The observations of a message that are kept as text.
#[derive(Default, Clone, PartialEq, Eq)]
pub struct Beside {
    /// The segments of each vaccination that has any, by the place of its
    /// `Immunization` among the entries of the Bundle.
    pub texts: BTreeMap<usize, String>,
    /// The place of each OBX among the OBX segments of the message, from one.
    pub places: BTreeSet<usize>,
}

/// The segments can hold anything a sender says of a patient, so they are left
/// out.
impl std::fmt::Debug for Beside {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Beside")
            .field("places", &self.places)
            .finish_non_exhaustive()
    }
}

impl Beside {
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
}

/// Returns `segment` as the message wrote it.
fn written(segment: &Segment, separator: char) -> String {
    let mut text = String::from(segment.id());
    for field in segment.fields() {
        text.push(separator);
        text.push_str(field.written());
    }
    text
}

/// Takes the observations beside the vaccinations of `message` out of
/// `bundle` and out of `lost`, and returns their segments.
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
    let mut places = BTreeSet::new();
    let mut place = 0_usize;
    // Whether the segments now read stand after an RXA and after an OBX of it.
    let (mut given, mut observed) = (false, false);
    for segment in message.segments() {
        match segment.id() {
            "ORC" => (given, observed) = (false, false),
            "RXA" => {
                segments.push(Vec::new());
                (given, observed) = (true, false);
            }
            "OBX" => {
                place = place.saturating_add(1);
                if !given {
                    return Beside::default();
                }
                observed = true;
                places.insert(place);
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
    if places.is_empty() || vaccinations != segments.len() {
        return Beside::default();
    }
    entries.retain(|entry| !is(entry, "Observation"));
    lost.retain(|at| !(at.segment == "OBX" && places.contains(&at.sequence)));
    let texts = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| is(entry, "Immunization"))
        .map(|(position, _)| position)
        .zip(segments)
        .filter(|(_, kept)| !kept.is_empty())
        .map(|(position, kept)| (position, kept.join("\r")))
        .collect();
    Beside { texts, places }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::{Charset, decode};
    use ferrobridge_hl7v2::parse::Location;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;

    use super::{Beside, keep};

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
