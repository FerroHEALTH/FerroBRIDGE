// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The remarks of a laboratory on a result and on a whole order, each as one text.
//!
//! A laboratory writes each line of a remark in an NTE of its own, below the OBX or the
//! OBR it is about (HL7 v2.5.1 §7.3.1), and the maps make a note of each. The record has
//! one comment for a result, so the lines are one text there, in the order of the
//! message. An NTE without a comment is an empty line between two others. No
//! specification says how a receiver joins them: our own design.

use std::collections::BTreeMap;
use std::sync::Arc;

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::map::remark::lines;
use ferrobridge_hl7v2::parse::{Field, Message};
use fhir_types::codec::Value;

use crate::facade::ingest::nodes::says;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::layout::Layout;
use crate::hl7v2::origin;

/// The field of an NTE that holds the comment.
const COMMENT: usize = 3;

/// The extension that holds a remark on a whole report.
// NOTE: FHIR R4 `DiagnosticReport` has no `note`, R5 has one, and R5 versions.html (Extensions for
// converting between versions) names the extension that holds an element of another version.
const REPORT_NOTE: &str =
    "http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.note";

/// One remark: the NTE segments that stand together below one OBX or OBR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Remark {
    /// The segment it is about, `OBX` or `OBR`, and its place among those, from one.
    about: (&'static str, usize),
    /// The place of each NTE with a comment, from one.
    said: Vec<usize>,
    /// The place of each NTE without one, from one.
    pub(super) empty: Vec<usize>,
    /// Its lines.
    lines: Vec<String>,
}

impl Remark {
    /// Returns its text, without the empty lines before the first and after the last word,
    /// and `None` when it has none.
    fn text(&self) -> Option<String> {
        let text = self.lines.join("\n");
        let lines: Vec<&str> = text.split('\n').collect();
        let is_filled = |line: &&str| !line.trim().is_empty();
        let first = lines.iter().position(is_filled)?;
        let last = lines.iter().rposition(is_filled)?;
        Some(lines.get(first..=last)?.join("\n"))
    }

    /// Returns the type of the resource that holds it, and the element.
    fn target(&self) -> (&'static str, &'static str) {
        match self.about.0 {
            "OBR" => ("DiagnosticReport", "extension.value.text"),
            _ => ("Observation", "note.text"),
        }
    }
}

/// Returns the remarks of `message` on its results and orders, in its order.
///
/// An NTE behind any other segment, such as the patient, is none of them, and neither is
/// one of a document or a vaccination.
#[must_use]
pub(super) fn read(message: &Message) -> Vec<Remark> {
    let is_document = message.segments().iter().any(|one| one.id() == "TXA");
    if !origin::carries_results(message) || is_document {
        return Vec::new();
    }
    let layout = Layout::of(message);
    let mut remarks: Vec<Remark> = Vec::new();
    let (mut orders, mut results, mut notes) = (0_usize, 0_usize, 0_usize);
    let mut about = None;
    for segment in message.segments() {
        match segment.id() {
            "OBR" => {
                orders = orders.saturating_add(1);
                about = Some(("OBR", orders));
            }
            "OBX" => {
                results = results.saturating_add(1);
                about = Some(("OBX", results));
            }
            "NTE" => {
                notes = notes.saturating_add(1);
                let Some(about) = about else {
                    continue;
                };
                if remarks.last().is_none_or(|last| last.about != about) {
                    remarks.push(Remark {
                        about,
                        said: Vec::new(),
                        empty: Vec::new(),
                        lines: Vec::new(),
                    });
                }
                let Some(remark) = remarks.last_mut() else {
                    continue;
                };
                let comment = segment.field(COMMENT).filter(|field| field.is_valued());
                if let Some(comment) = comment {
                    remark.said.push(notes);
                    remark.lines.extend(lines(comment, message.delimiters()));
                } else {
                    remark.empty.push(notes);
                    remark.lines.push(String::new());
                }
            }
            // NOTE: HL7 v2.9 §7.3.1 has the participations (PRT) before the NTE of an OBX, and v2.5.1
            // §7.3.2 has the ORC of a report by specimen between the OBR and its NTE.
            "PRT" => {}
            "ORC" if layout.control_follows => {}
            _ => about = None,
        }
    }
    remarks
}

/// Returns where each of `remarks` stands once [`state`] wrote it, by what the run
/// `carried` of the OBX or OBR it is about.
#[must_use]
pub(super) fn placed(remarks: &[Remark], carried: &[Carried]) -> Vec<Carried> {
    let mut placed = Vec::new();
    for remark in remarks {
        let (kind, element) = remark.target();
        let (segment, sequence) = remark.about;
        let mut urls: Vec<&Arc<str>> = carried
            .iter()
            .filter(|one| one.segment == segment && one.sequence == sequence)
            .filter(|one| one.path.split('.').next() == Some(kind))
            .map(|one| &one.full_url)
            .collect();
        urls.sort();
        urls.dedup();
        for url in urls {
            placed.extend(remark.said.iter().map(|note| Carried {
                segment: "NTE".into(),
                sequence: *note,
                field: COMMENT,
                full_url: Arc::clone(url),
                path: format!("{kind}.{element}"),
            }));
        }
    }
    placed
}

/// Writes each of `remarks` as one text on each resource of `bundle` it is `placed` on:
/// the note of a result, and the note of a report in [`REPORT_NOTE`].
pub(super) fn state(bundle: &mut Value, remarks: &[Remark], placed: &[Carried]) {
    for remark in remarks {
        let Some(text) = remark.text() else {
            continue;
        };
        let is_of = |url: &str| {
            let mut places = placed.iter();
            places.any(|one| &*one.full_url == url && remark.said.contains(&one.sequence))
        };
        for entry in entries_of(bundle).into_iter().flatten() {
            let url = entry.get("fullUrl").and_then(Value::as_str);
            if !url.is_some_and(is_of) {
                continue;
            }
            let Some(resource) = resource_of(entry) else {
                continue;
            };
            let note = object([("text", Value::String(text.clone()))]);
            if remark.about.0 == "OBR" {
                let extensions = resource
                    .entry(String::from("extension"))
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(extensions) = extensions {
                    let url = Value::String(String::from(REPORT_NOTE));
                    extensions.push(object([("url", url), ("valueAnnotation", note)]));
                }
            } else {
                resource.insert(String::from("note"), Value::Array(vec![note]));
            }
        }
    }
}

/// Adds `words` to the comment of `result`, as lines of their own below what it says,
/// unless it says them.
pub(super) fn add(result: &mut BTreeMap<String, Value>, words: &str) {
    let held = (result.get("note"))
        .and_then(|notes| notes.as_array()?.first()?.get("text")?.as_str())
        .map(str::to_owned);
    let text = match held {
        Some(held) if says(&held, words) => return,
        Some(held) => format!("{held}\n{words}"),
        None => words.to_owned(),
    };
    let note = object([("text", Value::String(text))]);
    result.insert(String::from("note"), Value::Array(vec![note]));
}

/// Returns the JSON object of `members`.
fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let members = members.map(|(name, value)| (name.to_owned(), value));
    Value::Object(BTreeMap::from(members))
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{Remark, read};

    /// The remarks of a report of `segments`.
    fn of(segments: &[&str]) -> Vec<Remark> {
        let text = format!(
            "MSH|^~\\&|LAB|NORTHLAB|||20261201||ORU^R01|1|P|2.5.1\r{}\r",
            segments.join("\r")
        );
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        read(&message)
    }

    #[test]
    fn a_remark_belongs_to_the_segment_it_stands_below() {
        let found = of(&[
            "PID|1",
            "NTE|1||Of the patient",
            "OBR|1",
            "NTE|1||Of the order",
            "OBX|1",
            "OBX|2",
            "NTE|1||Of the second",
            "NTE|2||result",
            "SPM|1",
            "NTE|1||Of the specimen",
        ]);
        let found: Vec<_> = found
            .iter()
            .map(|one| (one.about, one.said.clone(), one.text()))
            .collect();
        assert_eq!(
            vec![
                (("OBR", 1), vec![2], Some(String::from("Of the order"))),
                (
                    ("OBX", 2),
                    vec![3, 4],
                    Some(String::from("Of the second\nresult"))
                ),
            ],
            found
        );
    }

    #[test]
    fn an_empty_line_stands_between_two_others_alone() {
        for (notes, text) in [
            (vec!["", "One", "", "Two", "", ""], Some("One\n\nTwo")),
            (vec!["", "\"\""], None),
            (vec!["  1  2", "  3  4 "], Some("  1  2\n  3  4 ")),
            (vec!["One~~Two"], Some("One\n\nTwo")),
        ] {
            let mut segments = vec![String::from("OBX|1")];
            segments.extend(notes.iter().map(|note| format!("NTE|1|L|{note}")));
            let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
            let found = of(&segments);
            let [remark] = found.as_slice() else {
                panic!("one remark: {found:?}");
            };
            assert_eq!(text, remark.text().as_deref(), "{notes:?}");
        }
    }

    #[test]
    fn a_vaccination_and_a_document_have_no_remark_of_a_result() {
        for other in ["RXA|0|1", "TXA|1"] {
            assert_eq!(
                Vec::<Remark>::new(),
                of(&[other, "OBX|1", "NTE|1||Synthetic"])
            );
        }
    }
}
