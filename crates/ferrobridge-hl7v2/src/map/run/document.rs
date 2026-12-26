// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The content of a document: what the OBX segments of an MDM message make of
//! its `DocumentReference`.
//!
//! The guide's `segment-obx-to-documentreference` writes `content.data` and
//! `content.url`, which FHIR R4 does not have (they are the attachment's), gives
//! a text the media type `application/text`, and leaves the title and the status
//! of a document without TXA-19 open. Its map of the header writes TXA-3, a code of
//! HL7 table 0191, where FHIR has a media type. So the run writes the content itself
//! and drops what the guide's rows wrote there. No
//! specification governs that: our own design.
//!
//! An `ED` is one attachment with the bytes the sender encoded. HL7 v2.5.1 §9.3
//! prefers one OBX for each headed block, and many senders write one for each
//! line, so the texts that follow one another under one OBX-3 and OBX-4 are one
//! attachment, a line each.
//!
//! A document whose blocks are all empty is none: it would stand in the record as a
//! letter that says nothing, so the run names its value as lost.
//!
//! A note (NTE) on a block is a text of its own after it, under the block's name. The
//! segments are read in the order of the message, so a part that the definition of
//! its version gives no place (#3140) keeps its own.

use std::sync::Arc;

use fhir_types::codec::Value;

use crate::map::encapsulated::Encapsulated;
use crate::map::run::text::{line_of, with_unit};
use crate::map::run::{Base, Kept, Pending, Run, Slot};
use crate::map::{Outcome, RowRef};
use crate::parse::{Delimiters, Field, Location, Repetition, Segment};

/// The message structure whose OBX segments are a document (HL7 v2.5.1 §9.5.2).
const STRUCTURE: &str = "MDM_T02";

/// The resource a document becomes.
const DOCUMENT: &str = "DocumentReference";

/// The guide's maps whose rows this module stands in for, which count nothing as
/// unknown here.
const GUIDE_ROWS: [&str; 2] = [
    "segment-obx-to-documentreference",
    "segment-nte-to-documentreference",
];

/// The rows the content is written under.
const CONTENT: RowRef = RowRef {
    map: "ferrobridge-mdm-content",
    source: "OBX-5",
    target: "content.attachment",
};

/// The rows the statuses and the type of a document are written under.
const STATUS: RowRef = RowRef {
    map: "ferrobridge-mdm-content",
    source: "TXA",
    target: "status",
};

/// The row the time of the documented activity is written under.
const TIME: RowRef = RowRef {
    map: "ferrobridge-mdm-content",
    source: "TXA-4",
    target: "context.period.start",
};

/// The row the time a document was written is written under.
const CREATED: RowRef = RowRef {
    map: "ferrobridge-mdm-content",
    source: "TXA-6",
    target: "date",
};

/// The extension that holds the day a document was written.
const CREATED_ON: &str = "http://hl7.org/fhir/6.0/StructureDefinition/extension-date";

/// The code system HL7 publishes for table 0270, Document Type.
const TYPES: &str = "http://terminology.hl7.org/CodeSystem/v2-0270";

/// The code system HL7 publishes for table 0272, Document Confidentiality Status.
const LABELS: &str = "http://terminology.hl7.org/CodeSystem/v2-0272";

/// The extension that keeps the code a message wrote beside FHIR's own.
const SENT: &str = "http://hl7.org/fhir/StructureDefinition/alternate-codes";

/// One value to write: where it comes from, its row, its path and itself.
type Write = (Location, &'static RowRef, Vec<&'static str>, Value);

/// Returns the writes of `time`, when the document was written (TXA-6, at `at`).
///
/// FHIR R4 `DocumentReference.date` is an instant. A day without a time stands in
/// the extension the guide names for it, FHIR R6's own element, and never as an
/// instant the message does not give.
fn created(time: Value, at: &Location) -> Vec<Write> {
    if time.as_str().is_some_and(|time| time.contains('T')) {
        return vec![(at.clone(), &CREATED, vec!["date"], time)];
    }
    let url = Value::String(String::from(CREATED_ON));
    vec![
        (at.clone(), &CREATED, vec!["extension", "url"], url),
        (
            at.clone(),
            &CREATED,
            vec!["extension", "valueDateTime"],
            time,
        ),
    ]
}

/// One attachment of a document, with where it begins.
struct Part {
    at: Location,
    title: Option<String>,
    body: Body,
}

/// What an attachment holds.
enum Body {
    /// A file as it was sent.
    File(Encapsulated),
    /// The lines of a text, under the OBX-3 and OBX-4 they share.
    Text {
        under: (String, String),
        lines: Vec<String>,
    },
}

impl Part {
    /// Whether this holds nothing a person can read.
    fn is_blank(&self) -> bool {
        match self.body {
            Body::Text { ref lines, .. } => lines.iter().all(|line| line.trim().is_empty()),
            Body::File(ref file) => file.base64().is_empty(),
        }
    }

    /// Returns the lines of this text when it stands under `wanted`.
    fn under(&mut self, wanted: &(String, String)) -> Option<&mut Vec<String>> {
        match self.body {
            Body::Text {
                ref under,
                ref mut lines,
            } if under == wanted => Some(lines),
            Body::Text { .. } | Body::File(_) => None,
        }
    }
}

impl Run<'_> {
    /// Writes the content of the document a message carries.
    pub(super) fn document(&mut self) {
        if self.parsed.structure_name() != STRUCTURE {
            return;
        }
        let Some(resource) = self
            .resources
            .iter()
            .position(|resource| resource.type_name == DOCUMENT)
        else {
            return;
        };
        self.withdraw(resource, |slots| {
            slots.first().is_some_and(|slot| &*slot.name == "content")
        });
        self.outcomes.retain(
            |outcome| !matches!(outcome, Outcome::UnknownElement { row, .. } if GUIDE_ROWS.contains(&row.map)),
        );
        self.header(resource);
        let parts = self.parts(resource);
        if parts.iter().all(Part::is_blank) {
            self.without_content();
            return;
        }
        for (index, part) in parts.into_iter().enumerate() {
            let data = match part.body {
                Body::File(file) => file,
                Body::Text { ref lines, .. } => Encapsulated::text(&lines.join("\n")),
            };
            let mut members = vec![("contentType", data.media_type()), ("data", data.base64())];
            if let Some(ref title) = part.title {
                members.push(("title", title));
            }
            for (member, value) in members {
                let slot = |name: &str, key: String| Slot {
                    name: Arc::from(name),
                    key,
                };
                let leaf = Base {
                    resource,
                    slots: vec![
                        slot("content", format!("#{index}")),
                        slot("attachment", String::new()),
                        slot(member, String::new()),
                    ],
                };
                let value = Pending::Ready(Value::String(String::from(value)));
                self.write(&leaf, value, &part.at, &CONTENT, false);
            }
        }
    }

    /// Names what a document without content leaves out.
    ///
    /// The run names each value that no part holds itself (`Run::lost`), so this
    /// names the first empty one of a message that has no other.
    fn without_content(&mut self) {
        let segments = self.parsed.message().segments();
        let of = |id: &str| segments.iter().position(|segment| segment.id() == id);
        let valued = segments
            .iter()
            .any(|segment| segment.id() == "OBX" && segment.field(5).is_some_and(Field::is_valued));
        let at = match (of("OBX"), of("TXA")) {
            (Some(_), _) if valued => return,
            (Some(index), _) => self.parsed.location(index).with_field(5),
            (None, Some(index)) => self.parsed.location(index),
            (None, None) => return,
        };
        self.outcomes.push(Outcome::ValueLost { at });
    }

    /// Takes away what the guide's rows wrote of the document `resource` where
    /// `gone` holds, a code the terminology server has yet to answer for included,
    /// which is then kept nowhere: this module writes the element itself.
    fn withdraw(&mut self, resource: usize, gone: impl Fn(&[Slot]) -> bool) {
        if let Some(document) = self.resources.get_mut(resource) {
            document.writes.retain(|write| !gone(&write.slots));
        }
        for request in &mut self.requests {
            if request.leaf.resource == resource && gone(&request.leaf.slots) {
                request.kept = Kept::Nowhere;
            }
        }
    }

    /// Writes what the header of the document (TXA) says and no row of the guide
    /// carries into FHIR R4.
    ///
    /// The guide writes TXA-17 into `docStatus` as it stands, which is no code of
    /// FHIR's `composition-status`, and an availability other than `AV` into the
    /// extension alone, and a confidentiality (TXA-18) the terminology server does not
    /// translate would be a text without its table. Here each status keeps the message's own code beside FHIR's,
    /// in the extension the guide names for it, and no table of ours turns one into
    /// the other. No specification governs that: our own design.
    fn header(&mut self, resource: usize) {
        let segments = self.parsed.message().segments();
        let Some((index, header)) = segments
            .iter()
            .enumerate()
            .find(|(_, segment)| segment.id() == "TXA")
        else {
            return;
        };
        self.withdraw(resource, |slots| match slots {
            [first, rest @ ..] => {
                ["docStatus", "securityLabel"].contains(&&*first.name)
                    || (!rest.is_empty() && &*first.name == "status")
            }
            [] => false,
        });
        let at = |field: usize| self.parsed.location(index).with_field(field);
        let (completion, availability) = (at(17), at(19));
        let mut writes: Vec<Write> = Vec::new();
        for (field, at, element, table) in [
            (17, &completion, "docStatus", "0271"),
            (19, &availability, "status", "0273"),
        ] {
            let Some(code) = header.text(field) else {
                continue;
            };
            let concept = [element, "extension", "valueCodeableConcept", "coding"];
            writes.push((
                at.clone(),
                &STATUS,
                vec![element, "extension", "url"],
                Value::String(String::from(SENT)),
            ));
            for (member, value) in [
                (
                    "system",
                    format!("http://terminology.hl7.org/CodeSystem/v2-{table}"),
                ),
                ("code", String::from(code)),
            ] {
                let path = concept.into_iter().chain([member]).collect();
                writes.push((at.clone(), &STATUS, path, Value::String(value)));
            }
        }
        // NOTE: HL7 v2.5.1 §9.6.1.18: TXA-18 is a code of table 0272. The guide translates it, and a
        // code without a translation would be a text alone, so the message's own code is written.
        if let Some(code) = header.text(18) {
            for (member, value) in [("system", LABELS), ("code", code)] {
                let value = Value::String(String::from(value));
                let path = vec!["securityLabel", "coding", member];
                writes.push((at(18), &STATUS, path, value));
            }
        }
        // NOTE: FHIR R4 DocumentReference.status is 1..1, "the status of this document reference",
        // and a message that brings a document and no availability brings its current one.
        if header.text(19).is_none() {
            writes.push((
                availability,
                &STATUS,
                vec!["status"],
                Value::String(String::from("current")),
            ));
        }
        writes.extend(self.kind(resource, header, &at(2)));
        let written = header
            .text(6)
            .and_then(|text| self.date_time(text, &at(6), &CREATED));
        if let Some(time) = &written {
            writes.extend(created(time.clone(), &at(6)));
        }
        // NOTE: HL7 v2.5.1 §9.6.1.4: TXA-4 is when the documented activity was performed; a
        // document without one has the time it was created, TXA-6.
        let performed = header
            .text(4)
            .and_then(|text| self.date_time(text, &at(4), &TIME))
            .map(|time| (at(4), time));
        if let Some((at, time)) = performed.or_else(|| written.map(|time| (at(6), time))) {
            writes.push((at, &TIME, vec!["context", "period", "start"], time));
        }
        for (at, row, path, value) in writes {
            let leaf = Base {
                resource,
                slots: path
                    .into_iter()
                    .map(|name| Slot {
                        name: Arc::from(name),
                        key: String::new(),
                    })
                    .collect(),
            };
            self.write(&leaf, Pending::Ready(value), &at, row, false);
        }
    }

    /// Returns what the document's type (TXA-2, at `at`) says that the guide's own
    /// row leaves out, whose writes it takes away then.
    fn kind(&mut self, resource: usize, header: &Segment, at: &Location) -> Vec<Write> {
        // NOTE: HL7 v2.5.1 §9.6.1.2: a code of TXA-2 is one of table 0270, whose system a sender
        // leaves out; a coded text needs its system to be one.
        let kind = header
            .field(2)
            .and_then(|field| field.repetitions().first());
        let part =
            |position: usize| kind.and_then(|kind| kind.component(position)?.subcomponent(1));
        // The chapter's own example leaves the `&` of "history & physical" unescaped (§9.7).
        let joint: String = self
            .parsed
            .message()
            .delimiters()
            .encoding_characters()
            .chars()
            .skip(3)
            .take(1)
            .collect();
        let name = kind
            .and_then(|kind| kind.component(2))
            .filter(|name| name.is_valued())
            .map(|name| name.subcomponents().join(&joint));
        let mut writes = Vec::new();
        if let Some(code) = part(1).filter(|_code| part(3).is_none()) {
            self.withdraw(resource, |slots| {
                slots.first().is_some_and(|slot| &*slot.name == "type")
            });
            for (member, value) in [
                ("system", Some(TYPES)),
                ("code", Some(code)),
                ("display", name.as_deref()),
            ] {
                if let Some(value) = value {
                    let value = Value::String(String::from(value));
                    writes.push((at.clone(), &STATUS, vec!["type", "coding", member], value));
                }
            }
        }
        writes
    }

    /// Returns the attachments of the message in its order.
    ///
    /// A value that is no part of one, such as an `RP` the bridge does not fetch
    /// or a file that does not decode, is written nowhere, so the run names it as
    /// lost (`Run::lost`).
    fn parts(&mut self, resource: usize) -> Vec<Part> {
        let full_url = self
            .resources
            .get(resource)
            .map_or_default(|document| document.full_url.clone());
        let delimiters = self.parsed.message().delimiters();
        let mut parts: Vec<Part> = Vec::new();
        for (index, segment) in self.parsed.message().segments().iter().enumerate() {
            if segment.id() == "NTE" {
                let at = self.parsed.location(index).with_field(3);
                if let Some(note) = note(segment, at, &parts, delimiters) {
                    parts.push(note);
                }
                continue;
            }
            let Some(field) = segment.field(5).filter(|_| segment.id() == "OBX") else {
                continue;
            };
            let written = |position: usize| {
                segment
                    .field(position)
                    .map_or_default(|field| String::from(field.written()))
            };
            let under = (written(3), written(4));
            // An OBX with no value is an empty line of the text around it.
            if !field.is_valued() && matches!(segment.text(2), Some("TX" | "FT" | "ST")) {
                if let Some(lines) = parts.last_mut().and_then(|part| part.under(&under)) {
                    lines.push(String::new());
                }
                continue;
            }
            for (repetition, value) in (1_usize..).zip(field.repetitions()) {
                if !value.is_valued() {
                    continue;
                }
                let mut at = self.parsed.location(index).with_field(5);
                at.repetition = Some(repetition);
                if segment.text(2) == Some("ED") {
                    if let Ok(file) = Encapsulated::read(value, &self.types) {
                        parts.push(Part {
                            at,
                            title: title(segment),
                            body: Body::File(file),
                        });
                    }
                    continue;
                }
                let Some(line) = line(segment, value, delimiters) else {
                    continue;
                };
                if segment.text(2) == Some("NM") {
                    // The unit of a number stands in its line.
                    self.joined.push((full_url.clone(), at.sequence, 6, None));
                }
                if let Some(lines) = parts.last_mut().and_then(|part| part.under(&under)) {
                    lines.push(line);
                    self.joined
                        .push((full_url.clone(), at.sequence, 5, Some(repetition)));
                } else {
                    parts.push(Part {
                        at,
                        title: title(segment),
                        body: Body::Text {
                            under: under.clone(),
                            lines: vec![line],
                        },
                    });
                }
            }
        }
        parts
    }
}

/// The note `segment` writes on the last of `parts`, `None` for one on no block of
/// the document or with no text.
fn note(segment: &Segment, at: Location, parts: &[Part], delimiters: &Delimiters) -> Option<Part> {
    let on = parts.last()?;
    let lines: Vec<String> = segment
        .field(3)
        .filter(|text| text.is_valued())?
        .repetitions()
        .iter()
        .map(|line| line_of("FT", line, delimiters))
        .collect();
    Some(Part {
        title: on.title.clone(),
        body: Body::Text {
            under: (String::from("NTE"), at.sequence.to_string()),
            lines,
        },
        at,
    })
}

/// The name OBX-3 gives a block: its text, else its code.
fn title(segment: &Segment) -> Option<String> {
    let name = segment.field(3)?.repetitions().first()?;
    [2, 9, 1]
        .into_iter()
        .find_map(|position| name.component(position)?.subcomponent(1))
        .map(String::from)
}

/// The line a value of `segment` is in a text, `None` for a type with no text.
///
/// HL7 v2.5.1 §9.3 lets a document hold coded and numeric blocks beside its text.
/// A coded one is its text. A number or a text has its unit from OBX-6.
fn line(segment: &Segment, value: &Repetition, delimiters: &Delimiters) -> Option<String> {
    let part = |position: usize| {
        value
            .component(position)
            .and_then(|component| component.subcomponent(1))
    };
    match segment.text(2)? {
        kind @ ("TX" | "FT" | "ST") => {
            let text = line_of(kind, value, delimiters);
            Some(with_unit(text, segment, delimiters))
        }
        "CE" | "CWE" | "CNE" | "CF" => [2, 9, 1].into_iter().find_map(part).map(String::from),
        "NM" => Some(with_unit(String::from(part(1)?), segment, delimiters)),
        _ => None,
    }
}
