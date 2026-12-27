// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The quotes of the record that a client read here and sends back.
//!
//! A value the record holds in words, where FHIR R4 takes codes alone, goes out
//! as a line of the `note` ([`crate::facade::handlers::subset`],
//! [`fhirconnect::engine::library::quoted`]). An update that brings the line
//! back says nothing new: the line is no comment of anybody, and the value
//! stands where it stood unless the resource states another one. So the line is
//! taken out before the resource is mapped, and the value is put back into the
//! entry afterwards. A line that is no quote of the standing version is what a
//! person wrote, and stays. No specification governs it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::engine::library::quoted::CLINICAL_STATUS;
use fhirconnect::engine::library::quoted::DIAGNOSTIC_CERTAINTY;
use fhirconnect::engine::library::quoted::DIAGNOSTIC_STATUS;
use fhirconnect::engine::library::quoted::VERIFICATION_STATUS;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;

use super::merge::beside_items;
use super::merge::node_id;
use super::merge::unnamed;
use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::subset::QUOTED;
use crate::facade::handlers::subset::RECORDED;
use crate::facade::ingest::Refused;
use crate::facade::ingest::Revision;
use crate::facade::ingest::binding::canonical_as;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::request::Inbound;

/// A value of an entry that its resource quotes in a note.
struct Quote {
    /// The name of what it says.
    name: String,
    /// The line of the note.
    line: String,
    /// The path of its node, from the entry.
    path: String,
}

/// Returns `inbound`, which updates the entry `revision` names, without the lines
/// of its notes that quote that entry as it stands; `None` when it has none.
///
/// # Errors
///
/// Returns the [`Refused`] of a standing composition that cannot be read.
pub(in crate::facade::ingest) fn without(
    inbound: &Inbound,
    program: &Loaded,
    revision: &Revision<'_>,
) -> Result<Option<Inbound>, Refused> {
    let Some(document) = inbound.document().as_object() else {
        return Ok(None);
    };
    let notes = document.get("note").and_then(Value::as_array);
    if !(notes.into_iter().flatten())
        .any(|note| text_of(note).is_some_and(|at| at.contains(QUOTED)))
    {
        return Ok(None);
    }
    let (program, index) = (program.program(), program.index());
    let standing = canonical_as(revision.standing, index.template_id(), index.generation())?;
    let target = engine::entry::entry_named(program, index, &standing, revision.entry_path)?;
    let Some(item) = target.as_ref().and_then(|entry| entry.item(&standing)) else {
        return Ok(None);
    };
    let quotes_now = quotes(program, item).into_iter().map(|quote| quote.line);
    let mut body = document.clone();
    let taken = take_out(&mut body, &quotes_now.collect());
    Ok((!taken.is_empty()).then(|| inbound.clone().unquoted(Value::Object(body), taken)))
}

/// Returns `built` with each value of the entry `target` of `standing` whose quote
/// was `taken` out of the resource, where `built` states no other one; `None` when
/// none was.
///
/// # Errors
///
/// Returns a `422` that names a value which cannot be put back, so none is lost
/// without a word, and a `500` when the entries of `built` cannot be named.
pub(super) fn kept(
    program: &Loaded,
    (standing, target): (&CanonicalComposition, &Entry),
    built: &CanonicalComposition,
    taken: &BTreeSet<String>,
) -> Result<Option<CanonicalComposition>, Refused> {
    let Some(stood) = target.item(standing).filter(|_| !taken.is_empty()) else {
        return Ok(None);
    };
    let entry = engine::entry::entry_of(program.program(), program.index(), built)?;
    let Some((entry, mut item)) = entry.and_then(|entry| {
        let item = entry.item(built)?.clone();
        Some((entry, item))
    }) else {
        return Ok(None);
    };
    for quote in quotes(program.program(), stood) {
        if !taken.contains(&quote.line) {
            continue;
        }
        put_back(&mut item, stood, &quote.path);
        if nodes(&item, &quote.path).is_empty() {
            return Err(Refused::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::error(IssueType::NotSupported).diagnosing(format!(
                    "a note quotes the {} of the record, which this update would take out, so nothing is changed: state it in its own element",
                    quote.name
                )),
            ));
        }
    }
    Ok(entry.replaced(built, item))
}

/// Puts the node of `stood` at `path` into `item` when that has none there.
fn put_back(item: &mut serde_json::Value, stood: &serde_json::Value, path: &str) {
    let Some((head, attribute)) = path.split_once(']').and_then(|(head, _)| {
        let (attribute, _) = head.strip_prefix('/')?.split_once('[')?;
        Some((format!("{head}]"), attribute))
    }) else {
        return;
    };
    let Some(before) = stood.get(attribute) else {
        return;
    };
    let is_written = |at: &str| at != path;
    let merged = beside_items(&is_written, &head, before, item.get(attribute).cloned());
    if let Some((members, merged)) = item.as_object_mut().zip(merged) {
        members.insert(attribute.to_owned(), merged);
    }
}

/// Returns each value of the entry `item` that a resource of `program` quotes when
/// no code of FHIR says the same.
fn quotes(program: &Program, item: &serde_json::Value) -> Vec<Quote> {
    let mut rows = BTreeSet::new();
    for root in program.roots() {
        quoting(root.mappings(), &mut rows);
    }
    let own = format!("[{}]", node_id(item));
    let mut found = Vec::new();
    for (name, path) in rows {
        let path = path.split_once(&own).map_or(path.as_str(), |(_, at)| at);
        for node in nodes(item, path) {
            if let Some(words) = node
                .pointer("/value/value")
                .and_then(serde_json::Value::as_str)
            {
                found.push(Quote {
                    name: name.clone(),
                    line: format!("{name}{QUOTED}{words}"),
                    path: path.to_owned(),
                });
            }
        }
    }
    found
}

/// Adds to `rows` the name and the path of what each of `mappings`, and of the rows
/// below them, writes in words.
fn quoting(mappings: &[Mapping], rows: &mut BTreeSet<(String, String)>) {
    for mapping in mappings {
        quoting(mapping.followed_by(), rows);
        let name = match mapping.method() {
            Method::Slot { mappings, .. }
            | Method::SlotContext { mappings, .. }
            | Method::Reference { mappings, .. } => {
                quoting(mappings, rows);
                None
            }
            Method::Programmed { code, .. } => match code.as_str() {
                CLINICAL_STATUS => Some(String::from("clinicalStatus")),
                VERIFICATION_STATUS => Some(String::from("verificationStatus")),
                DIAGNOSTIC_CERTAINTY => Some(String::from("diagnostic certainty")),
                DIAGNOSTIC_STATUS => Some(String::from("diagnostic status")),
                _ => None,
            },
            _ => None,
        };
        let beside = || {
            let expression = mapping.fhir()?.expression().to_string();
            let element = expression.strip_prefix("$resource.")?.split('.').next()?;
            expression.contains(RECORDED).then(|| element.to_owned())
        };
        if let Some((name, target)) = name.or_else(beside).zip(mapping.openehr()) {
            let path = unnamed(target.node().aql_path().as_str());
            // The words are those of the node, whatever attribute of its value the row names.
            if let Some(path) = path.rfind(']').and_then(|end| path.get(..=end)) {
                rows.insert((name, path.to_owned()));
            }
        }
    }
}

/// Returns the nodes at `path` below `node`, whose steps each name an attribute and
/// a node id.
fn nodes<'v>(node: &'v serde_json::Value, path: &str) -> Vec<&'v serde_json::Value> {
    let mut found = vec![node];
    for step in path.split('/').skip(1) {
        let Some((attribute, id)) = step.trim_end_matches(']').split_once('[') else {
            return Vec::new();
        };
        found = found
            .into_iter()
            .filter_map(|node| node.get(attribute))
            .flat_map(|held| {
                held.as_array()
                    .map_or_else(|| vec![held], |all| all.iter().collect())
            })
            .filter(|node| node_id(node) == id)
            .collect();
    }
    found
}

/// Returns the text of `note`.
fn text_of(note: &Value) -> Option<&str> {
    note.get("text").and_then(Value::as_str)
}

/// Takes each line that is one of `quoted` out of the `note` of `body`, with a note
/// that holds nothing else, and returns the lines it took.
fn take_out(body: &mut Object, quoted: &BTreeSet<String>) -> BTreeSet<String> {
    let mut taken = BTreeSet::new();
    let Some(notes) = body.get("note").and_then(Value::as_array) else {
        return taken;
    };
    let mut kept = Vec::new();
    for note in notes {
        let text = text_of(note).unwrap_or_default();
        let (gone, own): (Vec<&str>, Vec<&str>) =
            text.lines().partition(|line| quoted.contains(*line));
        if gone.is_empty() {
            kept.push(note.clone());
            continue;
        }
        taken.extend(gone.into_iter().map(str::to_owned));
        if let Some(members) = note.as_object()
            && own.iter().any(|line| !line.trim().is_empty())
        {
            let mut members = members.clone();
            members.insert(String::from("text"), Value::String(own.join("\n")));
            kept.push(Value::Object(members));
        }
    }
    if kept.is_empty() {
        body.remove("note");
    } else {
        body.insert(String::from("note"), Value::Array(kept));
    }
    taken
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use fhir_types::codec::Object;
    use fhir_types::codec::Value;

    use super::put_back;
    use super::take_out;

    /// A `note` for each of `texts`.
    fn notes(texts: &[&str]) -> Object {
        let note = |text: &&str| {
            let mut members = Object::new();
            members.insert(String::from("text"), Value::String((*text).to_owned()));
            Value::Object(members)
        };
        let mut body = Object::new();
        let all = texts.iter().map(note).collect();
        body.insert(String::from("note"), Value::Array(all));
        body
    }

    #[test]
    fn the_quotes_of_the_record_alone_are_taken_out() {
        let quote = String::from("verificationStatus in the record: Refuted");
        let typed = "severity in the record: moderate, patient says severe";
        let mut body = notes(&[
            &quote,
            &format!("A synthetic remark\n{quote}"),
            typed,
            "verificationStatus in the record: Unsure",
        ]);
        let quoted = BTreeSet::from([quote]);
        assert_eq!(quoted, take_out(&mut body, &quoted));
        assert_eq!(
            notes(&[
                "A synthetic remark",
                typed,
                "verificationStatus in the record: Unsure"
            ]),
            body
        );
        let mut alone = notes(&["verificationStatus in the record: Refuted"]);
        take_out(&mut alone, &quoted);
        assert!(!alone.contains_key("note"));
    }

    #[test]
    fn a_quoted_value_stands_where_it_stood_unless_another_one_is_stated() {
        let element = |id: &str, words: &str| {
            serde_json::json!({
                "archetype_node_id": id, "value": { "_type": "DV_TEXT", "value": words }
            })
        };
        let entry = |items: &[serde_json::Value]| serde_json::json!({ "data": { "archetype_node_id": "at0001", "items": items } });
        let (substance, note) = (
            element("at0002", "Synthetic"),
            element("at0006", "A remark"),
        );
        let refuted = element("at0063", "Refuted");
        let stood = entry(&[substance.clone(), refuted.clone(), note.clone()]);
        let path = "/data[at0001]/items[at0063]";

        let mut item = entry(std::slice::from_ref(&substance));
        put_back(&mut item, &stood, path);
        assert_eq!(entry(&[substance.clone(), refuted]), item, "and no other");

        let stated = entry(&[substance, element("at0063", "Confirmed")]);
        let mut item = stated.clone();
        put_back(&mut item, &stood, path);
        assert_eq!(stated, item);
    }
}
