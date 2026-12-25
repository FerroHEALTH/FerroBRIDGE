// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A coded value the guide sends through a table map: its translation, and
//! what the message wrote where there is none.
//!
//! The terminology server translates, and the run holds no list of codes. A
//! code without a translation is still what the sender said, so it is kept as
//! sent and never dropped. No system is written that the message does not
//! name. No specification governs any of it: our own design.

use fhirconnect::tree::element::{Location as Element, Resolved};

use crate::map::maps::{Kind, MappedVia};
use crate::map::run::datum::Datum;
use crate::map::run::{Base, Kept, Part, Pending, Request, Run, SentPart};
use crate::map::{Outcome, RowRef};
use crate::parse::Location;
use fhir_types::codec::Value;

/// HL7's extension that keeps a code beside an element bound to other codes.
pub(super) const ALTERNATE_CODES: &str = "http://hl7.org/fhir/StructureDefinition/alternate-codes";

/// The elements whose meaning a wrong or missing code changes, so a message
/// whose code has no translation there is refused.
const NEEDED: [(&str, &str); 5] = [
    ("DiagnosticReport", "status"),
    ("Immunization", "status"),
    ("Observation", "status"),
    ("Patient", "deceasedBoolean"),
    ("Patient", "multipleBirthBoolean"),
];

/// The three parts of a translated concept, by the member of a `Coding`.
const CODING: [(&str, Part); 3] = [
    ("system", Part::System),
    ("code", Part::Code),
    ("display", Part::Display),
];

impl<'a> Run<'a> {
    /// Records the translation of a table value, written as the code, the
    /// Coding or the `CodeableConcept` the target element holds, and what is
    /// written in its place when the server has none.
    ///
    /// No specification governs where a translated concept lands in a
    /// complex target: our own design writes a Coding's `system`, `code` and
    /// `display`, and a `CodeableConcept`'s first `coding`.
    pub(super) fn table(
        &mut self,
        leaf: &Base,
        resolved: &Resolved,
        mapped_via: &MappedVia,
        datum: Datum<'a>,
        at: &Location,
        reference: &RowRef,
    ) {
        let found = match mapped_via {
            MappedVia::Table(id) => self.corpus.get(id).filter(|map| map.kind == Kind::Table),
            MappedVia::Unresolved(_) => None,
        };
        let Some(map) = found else {
            let text = match mapped_via {
                MappedVia::Table(id) => format!("ConceptMap/{id}"),
                MappedVia::Unresolved(text) => text.clone(),
            };
            self.outcomes.push(Outcome::UnresolvedTable {
                at: at.clone(),
                row: reference.clone(),
                mapped_via: text,
            });
            return;
        };
        let concept = match resolved.location() {
            Element::Complex(schema) => Some(schema.name),
            _ => None,
        };
        let text = datum.child(2).text().map(String::from);
        let Some(code) = datum.text() else {
            // A coded element with a text alone has nothing to translate.
            if let Some(text) = text.filter(|_| concept == Some("CodeableConcept")) {
                let text = Pending::Ready(Value::String(text));
                self.write(&leaf.child("text", ""), text, at, reference, false);
            }
            return;
        };
        let kept = match concept {
            Some("CodeableConcept" | "Coding") => Kept::InPlace,
            _ if self.is_needed(leaf) => Kept::Never,
            _ => Kept::Beside,
        };
        self.applied.insert(map.id);
        let request = self.requests.len();
        self.requests.push(Request {
            code: String::from(code),
            text,
            system: datum.child(3).text().map(String::from),
            kept,
            url: map.url.clone(),
            groups: map.groups.clone(),
            at: at.clone(),
            row: reference.clone(),
            answer: None,
        });
        let mut write = |leaf: &Base, part| {
            let value = Pending::Translation { request, part };
            self.write(leaf, value, at, reference, false);
        };
        match concept {
            Some("Coding") => {
                for (name, part) in CODING {
                    write(&leaf.child(name, ""), part);
                }
            }
            Some("CodeableConcept") => {
                write(&leaf.child("text", ""), Part::Sent(SentPart::Text));
                let coding = leaf.child("coding", "");
                for (name, part) in CODING {
                    write(&coding.child(name, ""), part);
                }
            }
            _ => {
                write(leaf, Part::Code);
                if kept == Kept::Beside {
                    beside(leaf, write);
                }
            }
        }
    }

    /// Whether the message is refused when the code at `leaf` has no
    /// translation.
    fn is_needed(&self, leaf: &Base) -> bool {
        let [slot] = leaf.slots.as_slice() else {
            return false;
        };
        self.resources.get(leaf.resource).is_some_and(|resource| {
            NEEDED
                .iter()
                .any(|(of, name)| *of == resource.type_name && *name == &*slot.name)
        })
    }
}

/// Writes the code as sent beside the element `leaf`, whose own codes are
/// FHIR's: as the text of the concept a `coding.code` stands in, and in the
/// extension [`ALTERNATE_CODES`] of any other.
fn beside(leaf: &Base, mut write: impl FnMut(&Base, Part)) {
    if let [concept @ .., coding, _] = leaf.slots.as_slice()
        && &*coding.name == "coding"
    {
        let concept = Base {
            resource: leaf.resource,
            slots: concept.to_vec(),
        };
        write(&concept.child("text", ""), Part::Sent(SentPart::Text));
        return;
    }
    let extension = leaf.child("extension", "sent");
    write(&extension.child("url", ""), Part::Sent(SentPart::Url));
    let concept = extension.child("valueCodeableConcept", "");
    write(&concept.child("text", ""), Part::Sent(SentPart::Text));
    let coding = concept.child("coding", "");
    for (name, part) in [
        ("system", SentPart::System),
        ("code", SentPart::Code),
        ("display", SentPart::Display),
    ] {
        write(&coding.child(name, ""), Part::Sent(part));
    }
}

impl Request {
    /// Returns what `part` of this holds: of its translation, or of what the
    /// message wrote when there is none.
    pub(super) fn part(&self, part: Part) -> Option<Value> {
        let text = match (&self.answer, part) {
            (Some(concept), Part::Code) => concept.code.clone()?,
            (Some(concept), Part::System) => concept.system.clone()?,
            (Some(concept), Part::Display) => concept.display.clone()?,
            (Some(_), Part::Sent(_)) => return None,
            (None, Part::Sent(part)) => self.sent(part)?,
            (None, _) if self.kept != Kept::InPlace => return None,
            (None, Part::Code) => self.sent(SentPart::Code)?,
            (None, Part::System) => self.sent(SentPart::System)?,
            // A Coding has no text of its own, so its display is all that says what was sent.
            (None, Part::Display) => self.sent(SentPart::Text)?,
        };
        Some(match text.as_str() {
            "true" if part == Part::Code => Value::Bool(true),
            "false" if part == Part::Code => Value::Bool(false),
            _ => Value::String(text),
        })
    }

    /// Returns `part` of what the message wrote. A code whose system it does
    /// not name is a text alone, since a code means nothing without one.
    fn sent(&self, part: SentPart) -> Option<String> {
        let system = self.system.as_ref();
        match part {
            SentPart::Url => Some(String::from(ALTERNATE_CODES)),
            SentPart::Text => Some(self.text.as_ref().unwrap_or(&self.code).clone()),
            SentPart::System => system.cloned(),
            SentPart::Code => system.map(|_| self.code.clone()),
            SentPart::Display => system.and(self.text.clone()),
        }
    }
}
