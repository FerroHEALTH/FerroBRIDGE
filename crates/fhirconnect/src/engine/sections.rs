// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The sections a document holds inside other sections.
//!
//! FHIR R4 lets a section hold sections (`Composition.section.section`), and
//! what one says does not depend on how deep it stands
//! (<https://hl7.org/fhir/R4/composition-definitions.html#Composition.section.section>).
//! A FHIRconnect path has no step for any depth, so a run into openEHR reads a
//! copy of the document that lists each inner section after the outermost ones,
//! once. Everything the run tells is told by the path the section has in the
//! document that was sent. No specification governs this: our own design.

use core::fmt;

use fhir_types::codec::Value;

use crate::engine::arrival::Arrival;
use crate::engine::outcome::Location;
use crate::engine::outcome::Outcome;
use crate::engine::outcome::Warning;

/// The resource whose sections nest.
const COMPOSITION: &str = "Composition";

/// The element that holds the sections, of a document and of a section.
const SECTION: &str = "section";

/// A document whose inner sections stand beside the outermost ones.
pub(crate) struct Lifted {
    /// The copy a run reads.
    document: Value,
    /// The path in the copy of each section that stood in another one, with its
    /// path in the document that was sent.
    paths: Vec<(String, String)>,
}

impl fmt::Debug for Lifted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lifted")
            .field("paths", &self.paths)
            .finish_non_exhaustive()
    }
}

impl Lifted {
    /// Returns `document` with its inner sections lifted, `None` when it has none.
    pub(crate) fn of(document: &Value) -> Option<Self> {
        if document.get("resourceType").and_then(Value::as_str) != Some(COMPOSITION) {
            return None;
        }
        let outermost = document.get(SECTION).and_then(Value::as_array)?;
        let mut inner = Vec::new();
        for (place, section) in outermost.iter().enumerate() {
            collect(
                section,
                &format!("{COMPOSITION}.{SECTION}[{place}]"),
                &mut inner,
            );
        }
        if inner.is_empty() {
            return None;
        }
        let mut sections = outermost.to_vec();
        let mut paths = Vec::with_capacity(inner.len());
        for (path, section) in inner {
            paths.push((format!("{COMPOSITION}.{SECTION}[{}]", sections.len()), path));
            sections.push(section);
        }
        let mut copy = document.clone();
        if let Value::Object(ref mut held) = copy {
            held.insert(String::from(SECTION), Value::Array(sections));
        }
        Some(Self {
            document: copy,
            paths,
        })
    }

    /// Returns the copy a run reads.
    pub(crate) const fn document(&self) -> &Value {
        &self.document
    }

    /// Returns `outcome` with every path as it is in the document that was sent.
    pub(crate) fn told<T>(&self, outcome: Outcome<T>) -> Outcome<T> {
        let warnings = self.warnings(outcome.warnings().to_vec());
        let reads = outcome
            .reads()
            .iter()
            .map(|location| self.location(location.clone()))
            .collect();
        let arrivals = |held: &[Arrival]| -> Vec<Arrival> {
            held.iter()
                .map(|arrival| {
                    let location = self.location(arrival.location().clone());
                    arrival.clone().at(location)
                })
                .collect()
        };
        let (arrived, displaced) = (arrivals(outcome.arrived()), arrivals(outcome.displaced()));
        let (consumed, subject) = (outcome.consumed().to_vec(), outcome.subject().to_vec());
        let reached = outcome.reached().to_vec();
        let (value, created) = outcome.into_parts();
        Outcome::new(value, warnings)
            .with_created(created)
            .with_consumed(consumed)
            .with_subject(subject)
            .with_reads(reads)
            .with_arrived(arrived)
            .with_displaced(displaced)
            .with_reached(reached)
    }

    /// Returns `warnings`, each at its path in the document that was sent.
    pub(crate) fn warnings(&self, warnings: Vec<Warning>) -> Vec<Warning> {
        warnings
            .into_iter()
            .map(|warning| {
                let (loss, location) = warning.into_parts();
                Warning::new(loss, self.location(location))
            })
            .collect()
    }

    /// Returns `location` with its path as it is in the document that was sent.
    fn location(&self, location: Location) -> Location {
        let sent = location.fhir().and_then(|path| self.sent(path));
        match sent {
            Some(path) => location.with_fhir(path),
            None => location,
        }
    }

    /// Returns the path in the document that was sent of the element at `path` of
    /// the copy, `None` for one outside the lifted sections.
    fn sent(&self, path: &str) -> Option<String> {
        self.paths.iter().find_map(|(lifted, sent)| {
            let below = path.strip_prefix(lifted.as_str())?;
            Some(format!("{sent}{below}"))
        })
    }
}

/// Adds each section inside `section`, which stands at `path`, to `inner` in
/// document order, without the sections it holds itself.
fn collect(section: &Value, path: &str, inner: &mut Vec<(String, Value)>) {
    let held = section.get(SECTION).and_then(Value::as_array);
    for (place, one) in held.into_iter().flatten().enumerate() {
        let path = format!("{path}.{SECTION}[{place}]");
        let mut alone = one.clone();
        if let Value::Object(ref mut members) = alone {
            members.remove(SECTION);
        }
        inner.push((path.clone(), alone));
        collect(one, &path, inner);
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
mod tests {
    use fhir_types::codec::Value;

    use super::Lifted;
    use crate::engine::outcome::Location;
    use crate::engine::outcome::Loss;
    use crate::engine::outcome::Warning;

    fn document() -> Value {
        Value::from_serde_json(serde_json::json!({
            "resourceType": "Composition",
            "section": [
                { "title": "A" },
                { "title": "B", "section": [
                    { "title": "B1" },
                    { "title": "B2", "section": [{ "title": "B2a" }] }
                ] }
            ]
        }))
    }

    #[test]
    fn each_inner_section_stands_once_after_the_outermost_ones() -> Result<(), &'static str> {
        let lifted = Lifted::of(&document()).ok_or("the document nests sections")?;
        let sections = lifted
            .document()
            .get("section")
            .and_then(Value::as_array)
            .ok_or("the copy has sections")?;
        let titles: Vec<&str> = sections
            .iter()
            .filter_map(|section| section.get("title").and_then(Value::as_str))
            .collect();
        assert_eq!(titles, ["A", "B", "B1", "B2", "B2a"]);
        assert!(
            sections
                .iter()
                .skip(2)
                .all(|section| section.get("section").is_none()),
            "a lifted section holds no section of its own, so none is read twice"
        );
        Ok(())
    }

    #[test]
    fn a_loss_is_told_at_the_path_of_the_document_that_was_sent() -> Result<(), &'static str> {
        let lifted = Lifted::of(&document()).ok_or("the document nests sections")?;
        let told = |path: &str| {
            lifted
                .warnings(vec![Warning::new(
                    Loss::NotStored,
                    Location::default().with_fhir(path),
                )])
                .first()
                .and_then(|warning| warning.location().fhir().map(String::from))
        };
        for (read, sent) in [
            (
                "Composition.section[1].title",
                "Composition.section[1].title",
            ),
            (
                "Composition.section[2].entry[0]",
                "Composition.section[1].section[0].entry[0]",
            ),
            (
                "Composition.section[4]",
                "Composition.section[1].section[1].section[0]",
            ),
            ("Procedure.status", "Procedure.status"),
        ] {
            assert_eq!(told(read).as_deref(), Some(sent));
        }
        Ok(())
    }

    #[test]
    fn a_document_with_no_inner_section_is_read_as_it_is() {
        for document in [
            serde_json::json!({ "resourceType": "Composition", "section": [{ "title": "A" }] }),
            serde_json::json!({ "resourceType": "Procedure" }),
        ] {
            assert!(Lifted::of(&Value::from_serde_json(document)).is_none());
        }
    }
}
