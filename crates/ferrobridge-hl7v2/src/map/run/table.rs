// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A coded value the guide sends through a table map: its translation, and
//! what the message wrote where there is none.
//!
//! The terminology server translates, and the run holds no list of codes. A
//! code without a translation is still what the sender said, so it is kept as
//! sent and never dropped. No system is written that the message does not
//! name. No specification governs any of it: our own design.

use std::collections::{BTreeMap, BTreeSet};

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::tree::element::{Location as Element, Resolved};

use crate::map::maps::{Kind, MappedVia};
use crate::map::run::datum::Datum;
use crate::map::run::{Base, Kept, Part, Pending, Request, Run};
use crate::map::terminology::{Registry, Terminology};
use crate::map::{MapError, Outcome, RowRef};
use crate::parse::Location;

/// HL7's extension that keeps a code beside an element bound to other codes.
const ALTERNATE_CODES: &str = "http://hl7.org/fhir/StructureDefinition/alternate-codes";

/// The elements whose resource or patient reads as something else without its
/// code.
///
/// The status of an `Observation` is none of them: without it R4 has no
/// `Observation`, and the run names the value that is lost then.
const NEEDED: [(&str, &str); 4] = [
    ("DiagnosticReport", "status"),
    ("Immunization", "status"),
    ("Patient", "deceasedBoolean"),
    ("Patient", "multipleBirthBoolean"),
];

/// The three parts of a translated concept, by the member of a `Coding`.
const CODING: [(&str, Part); 3] = [
    ("system", Part::System),
    ("code", Part::Code),
    ("display", Part::Display),
];

/// What the message wrote of a coded value.
#[derive(Debug, Clone)]
pub(super) struct Sent {
    /// The code.
    pub(super) code: Option<String>,
    /// The text beside it.
    pub(super) text: Option<String>,
    /// The name of its system.
    pub(super) system: Option<String>,
}

impl Sent {
    /// Reads the first triplet of `datum`.
    fn of(datum: Datum<'_>) -> Self {
        let part = |position| datum.child(position).text().map(String::from);
        Self {
            code: datum.text().map(String::from),
            text: part(2),
            system: part(3),
        }
    }

    /// Returns the text, or the code without one.
    fn words(&self) -> Option<&String> {
        self.text.as_ref().or(self.code.as_ref())
    }
}

/// One code of the message as one map reads it into one resource, whichever
/// of its elements it goes to.
///
/// The location ends at the field, so the row's source names the component.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Reading<'r> {
    resource: usize,
    at: &'r Location,
    map: &'static str,
    source: &'static str,
    code: &'r str,
}

impl<'a> Run<'a> {
    /// Records the translation of a table value, written as the code, the
    /// Coding or the `CodeableConcept` the target element holds.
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
        let kept = match resolved.location() {
            Element::Complex(schema) if schema.name == "CodeableConcept" => Kept::Concept,
            Element::Complex(schema) if schema.name == "Coding" => Kept::Coding,
            _ => self.kept_beside(leaf),
        };
        let sent = Sent::of(datum);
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
            // The guide leaves the table open here, so nothing translates the code.
            if kept == Kept::Concept {
                self.keep_concept(leaf, &sent, at, reference);
            }
            if let (Kept::Nowhere, Some(code)) = (kept, datum.text()) {
                self.requests.push(Request {
                    code: String::from(code),
                    url: String::new(),
                    groups: Vec::new(),
                    at: at.clone(),
                    row: reference.clone(),
                    answer: None,
                    sent,
                    kept: Kept::Open,
                    leaf: leaf.clone(),
                });
            }
            return;
        };
        let Some(code) = datum.text() else {
            if kept == Kept::Concept {
                self.keep_concept(leaf, &sent, at, reference);
            }
            return;
        };
        self.applied.insert(map.id);
        let request = self.requests.len();
        self.requests.push(Request {
            code: String::from(code),
            url: map.url.clone(),
            groups: map.groups.clone(),
            at: at.clone(),
            row: reference.clone(),
            answer: None,
            sent,
            kept,
            leaf: leaf.clone(),
        });
        let coding = match kept {
            Kept::Coding => leaf.clone(),
            Kept::Concept => leaf.child("coding", ""),
            Kept::Beside | Kept::Named | Kept::Nowhere | Kept::Open => {
                let value = Pending::Translation {
                    request,
                    part: Part::Code,
                };
                self.write(leaf, value, at, reference, false);
                return;
            }
        };
        for (name, part) in CODING {
            let value = Pending::Translation { request, part };
            self.write(&coding.child(name, ""), value, at, reference, false);
        }
    }

    /// Returns where the code of the element `leaf`, whose codes are FHIR's own,
    /// is kept.
    ///
    /// An element R4 requires holds a code of FHIR's or its resource is left out,
    /// so nothing beside it stands for it.
    fn kept_beside(&self, leaf: &Base) -> Kept {
        let ([slot], Some(resource)) = (leaf.slots.as_slice(), self.resources.get(leaf.resource))
        else {
            return Kept::Beside;
        };
        let named = (resource.type_name.as_str(), &*slot.name);
        if NEEDED.contains(&named) {
            return Kept::Named;
        }
        let required = SCHEMAS
            .element(&format!("{}.{}", named.0, named.1))
            .is_some_and(|(_, field)| field.min > 0);
        if required {
            Kept::Nowhere
        } else {
            Kept::Beside
        }
    }

    /// Takes the maps from each request for a specimen type that names another coding system
    /// than the one its map translates, so that the code stays as it was sent.
    ///
    /// `LIQ^Liquor^99LAB` is cerebrospinal fluid at its laboratory, and `LIQ` a liquid in HL7
    /// table 0487. A name the message gives a system is asked of `terminology` when it is
    /// neither the address of the table nor its name of HL7 table 0396. A code without a
    /// system is read as one of the table.
    ///
    /// # Errors
    ///
    /// Returns [`MapError::Registry`] when the server refuses a search or cannot be reached.
    // NOTE: HL7 v2.5.1 §2.A.1.13, `CWE`: a coding system that is not present means "HL7 coding
    // system", and component 3 "identifies the coding scheme being used in the identifier".
    // TODO(#3663): the other codes of a specimen, and those of other resources.
    pub(super) async fn leave_other_systems(
        &mut self,
        terminology: &Terminology,
    ) -> Result<(), MapError> {
        for request in &mut self.requests {
            let resource = self.resources.get(request.leaf.resource);
            let is_type = resource.is_some_and(|one| one.type_name == "Specimen")
                && matches!(request.leaf.slots.as_slice(), [slot] if &*slot.name == "type");
            let Some(name) = request.sent.system.as_deref() else {
                continue;
            };
            let is_table = |system: &str| request.groups.iter().any(|one| one.source == system);
            let is_named = request
                .groups
                .iter()
                .any(|one| is_name_of(name, &one.source));
            if !is_type || request.kept != Kept::Concept || is_table(name) || is_named {
                continue;
            }
            let oid = name.strip_prefix("urn:oid:").unwrap_or(name);
            let (systems, _) = terminology
                .systems(Registry::CodeSystem, oid)
                .await
                .map_err(|source| MapError::Registry {
                    authority: name.to_owned(),
                    source: Box::new(source),
                })?;
            if !systems.iter().any(|system| is_table(system)) {
                request.groups.clear();
            }
        }
        Ok(())
    }

    /// Writes what the message wrote for each request the terminology server has
    /// no translation for.
    ///
    /// A map may read one code for two elements, as `datatype-xtn-to-contactpoint`
    /// reads XTN.3 for `system` and `use`. The code is not noted beside an element
    /// ([`Kept::Beside`]) when another target of the same reading has it, translated
    /// or as sent, so one that nothing translates is noted once. A target that holds
    /// the code itself, or needs it, never gives way to another.
    pub(super) fn keep_untranslated(&mut self) {
        let requests = core::mem::take(&mut self.requests);
        let mut holders: BTreeMap<Reading<'_>, BTreeSet<&'static str>> = BTreeMap::new();
        for request in &requests {
            if request.answer.is_some() || matches!(request.kept, Kept::Concept | Kept::Coding) {
                let targets = holders.entry(request.reading()).or_default();
                targets.insert(request.row.target);
            }
        }
        for request in requests.iter().filter(|request| request.answer.is_none()) {
            let (at, row) = (&request.at, &request.row);
            match request.kept {
                Kept::Concept => self.keep_concept(&request.leaf, &request.sent, at, row),
                Kept::Coding => self.keep_coding(&request.leaf, &request.sent, true, at, row),
                Kept::Beside => {
                    let targets = holders.entry(request.reading()).or_default();
                    if targets.iter().all(|target| *target == row.target) {
                        targets.insert(row.target);
                        self.keep_beside(&request.leaf, &request.sent, at, row);
                    }
                }
                Kept::Named => self.outcomes.push(Outcome::CodeNeeded {
                    at: at.clone(),
                    row: row.clone(),
                }),
                Kept::Nowhere | Kept::Open => {}
            }
        }
        self.requests = requests;
    }

    /// Writes `sent` as the `CodeableConcept` at `leaf`: its text, and its
    /// coding when it names a system.
    fn keep_concept(&mut self, leaf: &Base, sent: &Sent, at: &Location, row: &RowRef) {
        if let Some(words) = sent.words() {
            self.keep(&leaf.child("text", ""), words, at, row);
        }
        self.keep_coding(&leaf.child("coding", ""), sent, false, at, row);
    }

    /// Writes `sent` as the `Coding` at `leaf`. A code whose system the
    /// message does not name means nothing to a reader, so it is a display
    /// then where the coding stands `alone`, and is left to the text of its
    /// concept elsewhere.
    fn keep_coding(&mut self, leaf: &Base, sent: &Sent, alone: bool, at: &Location, row: &RowRef) {
        match (&sent.system, &sent.code) {
            (Some(system), Some(code)) => {
                self.code_system(system, &leaf.child("system", ""), at, row);
                self.keep(&leaf.child("code", ""), code, at, row);
                if let Some(text) = &sent.text {
                    self.keep(&leaf.child("display", ""), text, at, row);
                }
            }
            _ if alone => {
                if let Some(words) = sent.words() {
                    self.keep(&leaf.child("display", ""), words, at, row);
                }
            }
            _ => {}
        }
    }

    /// Writes `sent` beside the element `leaf`, whose own codes are FHIR's: as
    /// the text of the concept a `coding.code` stands in, and in the extension
    /// [`ALTERNATE_CODES`] of any other.
    fn keep_beside(&mut self, leaf: &Base, sent: &Sent, at: &Location, row: &RowRef) {
        if let [concept @ .., coding, _] = leaf.slots.as_slice()
            && &*coding.name == "coding"
        {
            let concept = Base {
                resource: leaf.resource,
                slots: concept.to_vec(),
            };
            if let Some(words) = sent.words() {
                self.keep(&concept.child("text", ""), words, at, row);
            }
            return;
        }
        let extension = leaf.child("extension", "sent");
        self.keep(&extension.child("url", ""), ALTERNATE_CODES, at, row);
        self.keep_concept(&extension.child("valueCodeableConcept", ""), sent, at, row);
    }

    /// Writes `text` at `leaf`.
    fn keep(&mut self, leaf: &Base, text: &str, at: &Location, row: &RowRef) {
        let value = Pending::Ready(Value::String(String::from(text)));
        self.write(leaf, value, at, row, false);
    }
}

/// Whether `name` is the one HL7 table 0396 gives the HL7 table at the address `system`, such
/// as `HL70487` for `http://terminology.hl7.org/CodeSystem/v2-0487`.
fn is_name_of(name: &str, system: &str) -> bool {
    let number = system.rsplit_once("/v2-").map(|(_, number)| number);
    number.is_some() && name.strip_prefix("HL7") == number
}

impl Request {
    /// Returns what the request reads.
    fn reading(&self) -> Reading<'_> {
        Reading {
            resource: self.leaf.resource,
            at: &self.at,
            map: self.row.map,
            source: self.row.source,
            code: &self.code,
        }
    }

    /// Returns `part` of the translation, `None` without one.
    pub(super) fn part(&self, part: Part) -> Option<Value> {
        let concept = self.answer.as_ref()?;
        let text = match part {
            Part::Code => concept.code.clone(),
            Part::System => concept.system.clone(),
            Part::Display => concept.display.clone(),
        }?;
        Some(match text.as_str() {
            "true" if part == Part::Code => Value::Bool(true),
            "false" if part == Part::Code => Value::Bool(false),
            _ => Value::String(text),
        })
    }
}
