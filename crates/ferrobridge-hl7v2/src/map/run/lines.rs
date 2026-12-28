// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What an OBX-5 holds that no row of the guide carries into one `Observation`: a text
//! with an OBX for each line ([`Lines`]), and a file.
//!
//! The rows make an `Observation` of each OBX. The first line's keeps the whole text, and
//! those of the others leave the Bundle with what they made.
//!
//! The guide writes an `ED` only when its encoding is `Base64`, gives it ED.3 alone as its
//! media type, and names an extension by a url FHIR does not define. So the run writes the
//! file itself. No specification governs either: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use fhir_types::codec::Value;

use crate::map::carried::Carried;
use crate::map::encapsulated::Encapsulated;
use crate::map::lines::Lines;
use crate::map::run::document::title;
use crate::map::run::text::line_of;
use crate::map::run::{Base, Identity, Pending, Run, Slot};
use crate::map::{Outcome, RowRef};
use crate::parse::{Location, Segment};

/// The extension that holds the file of a result.
// NOTE: FHIR R4 has no `Observation.valueAttachment`, and https://hl7.org/fhir/R4/versions.html#extensions
// names the extension for an element of another release: `http://hl7.org/fhir/[version]/StructureDefinition/extension-[Path]`.
pub(super) const FILE: &str =
    "http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value";

/// The row a text of several OBX segments is written under.
const TEXT: RowRef = RowRef {
    map: "ferrobridge-result-text",
    source: "OBX-5",
    target: "valueString",
};

/// The row that names the extension of a file.
const FILE_URL: RowRef = RowRef {
    map: "ferrobridge-result-file",
    source: "OBX-5",
    target: "extension.url",
};

/// The row a file is written under.
const FILE_VALUE: RowRef = RowRef {
    map: "ferrobridge-result-file",
    source: "OBX-5",
    target: "extension.valueAttachment",
};

/// Returns the slot `name` of a path, with the instance `key`.
fn slot(name: &str, key: &str) -> Slot {
    Slot {
        name: Arc::from(name),
        key: String::from(key),
    }
}

impl<'a> Run<'a> {
    /// Returns each OBX of the message with its place among them, from one.
    fn results(&self) -> Vec<(usize, &'a Segment)> {
        let segments = self.parsed.message().segments().iter();
        (1_usize..)
            .zip(segments.filter(|segment| segment.id() == "OBX"))
            .collect()
    }

    /// Returns the `Observation` of the OBX at `sequence`.
    fn result_at(&self, sequence: usize) -> Option<usize> {
        let mut findings = self.findings.iter();
        findings
            .find(|finding| finding.is_of_result(sequence))
            .map(|finding| finding.resource)
    }

    /// Writes the file of each result that is one (OBX-2 `ED`).
    ///
    /// One that cannot be read, and one of several in an OBX-5, is written nowhere, so the
    /// run names it as lost (`Run::lost`).
    pub(super) fn files(&mut self) {
        for (sequence, segment) in self.results() {
            let Some(resource) = self
                .result_at(sequence)
                .filter(|_| segment.text(2) == Some("ED"))
            else {
                continue;
            };
            let is_value =
                |at: &Location| (&*at.segment, at.sequence, at.field) == ("OBX", sequence, Some(5));
            if let Some(result) = self.resources.get_mut(resource) {
                result.writes.retain(|write| {
                    let first = write.slots.first();
                    !(is_value(&write.at) && first.is_some_and(|slot| &*slot.name == "extension"))
                });
            }
            // The guide's map of an `ED` has no row for its encoding.
            self.outcomes.retain(
                |outcome| !matches!(outcome, Outcome::ComponentsDropped { at, .. } if is_value(at)),
            );
            let values = segment.field(5).map_or_default(|field| field.repetitions());
            let [value] = values else {
                continue;
            };
            let Ok(file) = Encapsulated::read(value, &self.types) else {
                continue;
            };
            let mut at = Location::segment("OBX", sequence).with_field(5);
            at.repetition = Some(1);
            let name = title(segment);
            let of_file = |member: &str| vec![slot("valueAttachment", ""), slot(member, "")];
            let mut writes = vec![
                (vec![slot("url", "")], &FILE_URL, FILE),
                (of_file("contentType"), &FILE_VALUE, file.media_type()),
                (of_file("data"), &FILE_VALUE, file.base64()),
            ];
            if let Some(name) = &name {
                writes.push((of_file("title"), &FILE_VALUE, name));
            }
            for (mut path, row, text) in writes {
                path.insert(0, slot("extension", "file"));
                let leaf = Base {
                    resource,
                    slots: path,
                };
                let value = Pending::Ready(Value::String(String::from(text)));
                self.write(&leaf, value, &at, row, false);
            }
        }
    }

    /// Makes one result of each text the message has in an OBX for each line.
    pub(super) fn texts(&mut self) {
        let lines = Lines::of(self.parsed.message());
        let segments: BTreeMap<usize, &Segment> = self.results().into_iter().collect();
        let delimiters = self.parsed.message().delimiters();
        let mut gone: BTreeSet<usize> = BTreeSet::new();
        for text in lines.texts() {
            let made: Option<Vec<usize>> = text.iter().map(|line| self.result_at(*line)).collect();
            let Some((&first, others)) = made.as_deref().and_then(<[usize]>::split_first) else {
                continue;
            };
            let Some(full_url) = self.resources.get(first).map(|one| one.full_url.clone()) else {
                continue;
            };
            let words: Vec<String> = text
                .iter()
                .filter_map(|line| segments.get(line))
                .map(|segment| {
                    let kind = segment.text(2).unwrap_or_default();
                    let values = segment.field(5).map_or_default(|field| field.repetitions());
                    let values = values.iter().map(|value| line_of(kind, value, delimiters));
                    values.collect::<Vec<String>>().join("\n")
                })
                .collect();
            self.withdraw(first, |slots| {
                slots.first().is_some_and(|slot| {
                    slot.name.starts_with("value") || &*slot.name == "dataAbsentReason"
                })
            });
            let leaf = Base {
                resource: first,
                slots: vec![slot("valueString", "")],
            };
            let at = Location::segment("OBX", text.first().copied().unwrap_or(1)).with_field(5);
            let value = Pending::Ready(Value::String(words.join("\n")));
            self.write(&leaf, value, &at, &TEXT, false);
            for line in text.iter().skip(1) {
                self.joined.push((full_url.clone(), *line, 5, None));
            }
            gone.extend(others);
        }
        self.further = lines.further();
        self.leave_out(gone);
    }

    /// Leaves the resources `gone`, and each that one of them made, out of the Bundle.
    fn leave_out(&mut self, mut gone: BTreeSet<usize>) {
        for (place, resource) in self.resources.iter_mut().enumerate() {
            // A resource stands after the one that made it.
            let from = match resource.identity {
                Identity::Created { parent, .. } => Some(parent),
                Identity::Sibling { anchor, .. } => Some(anchor),
                Identity::Envelope | Identity::Message { .. } => None,
            };
            if from.is_some_and(|from| gone.contains(&from)) {
                gone.insert(place);
            }
            if gone.contains(&place) {
                resource.omitted = true;
            }
        }
        self.findings
            .retain(|finding| !gone.contains(&finding.resource));
    }

    /// Returns `carried` with the fields of each further line of a text, which say what
    /// those of its first line do.
    pub(super) fn with_lines(&self, mut carried: Vec<Carried>) -> Vec<Carried> {
        let mut further = Vec::new();
        for (line, first) in &self.further {
            let of_first = carried
                .iter()
                .filter(|one| one.segment == "OBX" && one.sequence == *first);
            further.extend(of_first.map(|one| Carried {
                sequence: *line,
                ..one.clone()
            }));
        }
        carried.extend(further);
        carried
    }
}
