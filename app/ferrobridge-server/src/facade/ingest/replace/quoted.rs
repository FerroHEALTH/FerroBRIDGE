// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The quotes of the record that a client read here and sends back.
//!
//! A value the record holds in words, where FHIR R4 takes codes alone, goes out
//! as a line of the `note` ([`crate::facade::handlers::subset`],
//! [`fhirconnect::engine::library::quoted`]). An update that brings the line
//! back says nothing new: the line is no comment of anybody, so it is taken out before
//! the resource is mapped. A program that shows no notes sends none back, and nobody
//! reads that as a word on an illness. So every value the standing version quotes stays
//! where it stood, note or no note, unless the resource states another one in its own
//! element: it is put back into the entry afterwards.
//!
//! The certainty and the status of a problem are one element of a `Condition`, and so are
//! the parts that say how it stands ([`STANDS_FOR`]), so a `verificationStatus` or a
//! `clinicalStatus` that the standing version does not give replaces all of its own, and
//! the answer names each. A new `active` takes the date of resolution out with them, and so
//! does the end of an illness that had come back, since the date is that of an earlier end.
//! Words can say that it came back too, and nobody reads them here: beside them the date stays,
//! and the answer says whose day it then is.
//! An update that leaves out the status of an illness that is there now takes the date out
//! with it: alone it would say that the illness is over.
//! A line that is no quote of the standing version is what a person wrote, and stays; the
//! answer names one that has the form of a quote and other words. The onset of an allergy that is held as a duration is given in its own
//! element ([`ONSET`]), which every program shows, so it stays when it comes back and goes
//! when it does not. No specification governs it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::engine::library::onset;
use fhirconnect::engine::library::quoted;
use fhirconnect::engine::library::quoted::Quoting;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::traverse::functions::Datum;
use fhirconnect::engine::traverse::functions::Ports;
use fhirconnect::engine::traverse::functions::SELF_PORT;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::matching::node_id_matches;

use super::Sent;
use super::merge::beside_items;
use super::merge::node_id;
use super::merge::unnamed;
use super::named;
use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::subset;
use crate::facade::handlers::subset::QUOTED;
use crate::facade::handlers::subset::RECORDED;
use crate::facade::ingest::Ingest;
use crate::facade::ingest::Refused;
use crate::facade::ingest::Revision;
use crate::facade::ingest::binding::canonical_as;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::request::Inbound;

/// Each element of a `Condition` that stands for several values of the record, with
/// those that a note quotes.
const STANDS_FOR: [(&str, &[Quoting]); 2] = [
    (
        "verificationStatus",
        &[quoted::DIAGNOSTIC_CERTAINTY, quoted::DIAGNOSTIC_STATUS],
    ),
    (
        CLINICAL_STATUS,
        &[
            quoted::RESOLUTION_PHASE,
            quoted::REMISSION_STATUS,
            quoted::EPISODICITY,
            quoted::CURRENT_OR_PAST,
            quoted::ACTIVE_OR_INACTIVE,
        ],
    ),
];

/// The element of a `Condition` that says how the illness stands.
const CLINICAL_STATUS: &str = "clinicalStatus";

/// The codes of [`CLINICAL_STATUS`] that say that the illness is there now.
const THERE_NOW: [&str; 3] = ["active", "relapse", "recurrence"];

/// Those of [`THERE_NOW`] that say that it had ended before.
const CAME_BACK: [&str; 2] = ["relapse", "recurrence"];

/// The element that quotes an onset the record holds as a duration
/// ([`onset::QUOTED_DURATION`]).
const ONSET: &str = "onsetString";

/// What an update says in an element of [`STANDS_FOR`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    /// Nothing.
    Unstated,
    /// What the standing version gives.
    AsRead,
    /// Something else.
    Another,
}

/// A value of an entry that its resource quotes in a note, or in [`ONSET`].
struct Quote {
    /// The name of what it says.
    name: String,
    /// The line of the note, or the whole text of [`ONSET`].
    line: String,
    /// The path of its node, from the entry.
    path: String,
}

impl Quote {
    /// Returns the element of [`STANDS_FOR`] that stands for it with others.
    fn stated_by(&self) -> Option<&'static str> {
        STANDS_FOR
            .iter()
            .find(|(_, values)| values.iter().any(|value| value.about == self.name))
            .map(|&(element, _)| element)
    }

    /// Returns what is said of it when `element` of the `resource_type` has a new value,
    /// which it does not stand beside.
    fn replaced_by(&self, resource_type: &str, element: &str) -> Warning {
        let about = self.name.clone();
        let at = Location::default().with_fhir(format!("{resource_type}.{element}"));
        Warning::new(Loss::Replaced { about }, at)
    }
}

/// Returns `inbound`, which updates the entry `revision` names, without the lines
/// of its notes, the [`ONSET`] and the identifiers ([`named::take_out`]) that quote that
/// entry as it stands; `None` when it has none.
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
    let is_quoting = (notes.into_iter().flatten())
        .any(|note| text_of(note).is_some_and(|at| at.contains(QUOTED)));
    if !is_quoting && !document.contains_key(ONSET) && !named::names(document) {
        return Ok(None);
    }
    let (program, index) = (program.program(), program.index());
    let standing = canonical_as(revision.standing, index.template_id(), index.generation())?;
    let target = engine::entry::entry_named(program, index, &standing, revision.entry_path)?;
    let Some(item) = target.as_ref().and_then(|entry| entry.item(&standing)) else {
        return Ok(None);
    };
    let (onsets, others): (Vec<Quote>, Vec<Quote>) = quotes(program, item)
        .into_iter()
        .partition(|quote| quote.name == ONSET);
    let mut body = document.clone();
    let mut taken = take_out(
        &mut body,
        &others.into_iter().map(|quote| quote.line).collect(),
    );
    for Quote { line, .. } in onsets {
        if body.get(ONSET).and_then(Value::as_str) == Some(line.as_str()) {
            body.remove(ONSET);
            taken.insert(line);
        }
    }
    let is_named = named::take_out(&mut body, (standing.value(), item));
    let is_changed = is_named || !taken.is_empty();
    Ok(is_changed.then(|| inbound.clone().unquoted(Value::Object(body), taken)))
}

impl Ingest<'_> {
    /// Returns the composition of `sent` with each value of the entry `target` of
    /// `standing` that the standing resource quotes, where the resource states no other
    /// one, with what is said of each that another one took the place of; `None` when
    /// there is none to put back or to name.
    ///
    /// A quote counts when a reader is given it in a note, whether it was sent back or not,
    /// and one in [`ONSET`] when it was sent back.
    ///
    /// # Errors
    ///
    /// Returns a `422` that names a value which cannot be put back, so none is lost
    /// without a word, a `500` when the entries of the composition cannot be named, and
    /// the refusal of a terminology server that did not answer.
    pub(super) async fn with_quoted(
        &self,
        program: &Loaded,
        (standing, target): (&CanonicalComposition, &Entry),
        sent: Sent<'_>,
    ) -> Result<Option<(CanonicalComposition, Vec<Warning>)>, Refused> {
        let Some(stood) = target.item(standing) else {
            return Ok(None);
        };
        let quotes = quotes(program.program(), stood);
        if quotes.is_empty() {
            return Ok(None);
        }
        let resource_type = program.program().resource().as_str();
        let read = self.readable(program, &target.isolate(standing)).await?;
        let mut shown = read.as_ref().and_then(Value::as_object).cloned();
        let shown = shown.as_mut().map_or_default(|shown| {
            subset::quote(shown, resource_type);
            take_out(
                shown,
                &quotes.iter().map(|quote| quote.line.clone()).collect(),
            )
        });
        let counts =
            |quote: &Quote| sent.quoted.contains(&quote.line) || shown.contains(&quote.line);
        if !quotes.iter().any(counts) {
            return Ok(None);
        }
        let mut spoken = BTreeMap::new();
        for (element, _) in STANDS_FOR {
            let is_quoted = |quote: &Quote| quote.stated_by() == Some(element) && counts(quote);
            if quotes.iter().any(is_quoted) {
                spoken.insert(element, said(read.as_ref(), (sent.document, element)));
            }
        }
        let entry = engine::entry::entry_of(program.program(), program.index(), sent.built)?;
        let Some((entry, mut item)) = entry.and_then(|entry| {
            let item = entry.item(sent.built)?.clone();
            Some((entry, item))
        }) else {
            return Ok(None);
        };
        let outdated = outdates_the_end(read.as_ref(), sent.document);
        let is_ended = outdated.is_none() && ends(read.as_ref(), sent.document);
        let mut told = Vec::new();
        for quote in quotes.iter().filter(|quote| counts(quote)) {
            let element = quote.stated_by();
            match element.and_then(|element| Some((element, spoken.get(element)?))) {
                Some((element, Said::Another)) => {
                    told.push(quote.replaced_by(resource_type, element));
                }
                None if outdated.is_some()
                    && quote.name == quoted::RESOLUTION_DATE.about
                    && nodes(&item, &quote.path).is_empty() =>
                {
                    if outdated == Some(Outdated::LeftOut) {
                        let element = format!("{resource_type}.{CLINICAL_STATUS}");
                        for about in [quote.name.as_str(), CLINICAL_STATUS] {
                            let about = about.to_owned();
                            let at = Location::default().with_fhir(element.clone());
                            told.push(Warning::new(Loss::LeftOut { about }, at));
                        }
                    } else {
                        told.push(quote.replaced_by(resource_type, CLINICAL_STATUS));
                    }
                }
                Some((_, Said::AsRead | Said::Unstated)) | None => {
                    let is_kept_day = is_ended
                        && quote.name == quoted::RESOLUTION_DATE.about
                        && nodes(&item, &quote.path).is_empty();
                    restore(&mut item, stood, quote)?;
                    if is_kept_day {
                        let at = format!("{resource_type}.{CLINICAL_STATUS}");
                        let at = Location::default().with_fhir(at);
                        told.push(Warning::new(Loss::DayKept, at));
                    }
                    if is_changed(quote, read.as_ref(), sent.document) {
                        let about = quote.name.clone();
                        let at = Location::default().with_fhir(format!("{resource_type}.note"));
                        told.push(Warning::new(Loss::QuoteChanged { about }, at));
                    }
                }
            }
        }
        let built = entry.replaced(sent.built, item);
        Ok(built.map(|built| (built, told)))
    }
}

/// Returns what the `document` of an update says in `element`, against `read`, what its
/// standing entry alone reads as.
fn said(read: Option<&Value>, (document, element): (&Value, &str)) -> Said {
    let Some(stated) = document.get(element) else {
        return Said::Unstated;
    };
    let given = read.and_then(|read| read.get(element));
    let (stated, given) = (codings(stated), given.map_or_default(codings));
    let is_as_read = !given.is_empty() && given.iter().all(|one| stated.contains(one));
    if is_as_read {
        Said::AsRead
    } else {
        Said::Another
    }
}

/// Whether a line of a note of `document` has the form of `quote` and other words, and is not
/// a comment that `read`, what the standing entry alone reads as, gives already.
///
/// The lines that quote the record as it stands are out of the notes by now.
fn is_changed(quote: &Quote, read: Option<&Value>, document: &Value) -> bool {
    let form = format!("{}{QUOTED}", quote.name);
    let given = read.map_or_default(note_lines);
    note_lines(document)
        .into_iter()
        .any(|line| line.starts_with(&form) && !given.contains(&line))
}

/// Returns each line of the notes of `resource`.
fn note_lines(resource: &Value) -> Vec<&str> {
    let notes = resource.get("note").and_then(Value::as_array);
    (notes.into_iter().flatten())
        .filter_map(text_of)
        .flat_map(str::lines)
        .collect()
}

/// Why the day an illness ended goes out of the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outdated {
    /// Another status leaves no place for it.
    Replaced,
    /// The update leaves out the status that said that the illness is there now.
    LeftOut,
}

/// Returns why the `clinicalStatus` in the `document` of an update leaves no place for the day
/// the illness ended, against `read`, what its standing entry alone reads as; `None` when the
/// day stays.
///
/// "If condition is abated, then clinicalStatus must be either inactive, resolved, or
/// remission" (R4 `Condition`, invariant `con-4`), so a new `active` takes the day out. A
/// `relapse` and a `recurrence` had an end, and keep the day of it.
/// When one that is there now ends, the day is that of an earlier end, and beside the new
/// status it would read as the day of this one. The same goes for one whose status is left
/// out: R4 replaces what is sent, and a day with no status beside it reads as an illness of
/// the past.
fn outdates_the_end(read: Option<&Value>, document: &Value) -> Option<Outdated> {
    let is_there_now = |codes: &[&str]| codes.iter().any(|code| THERE_NOW.contains(code));
    let was_there = is_there_now(&statuses(read));
    let stated = statuses(Some(document));
    match said(read, (document, CLINICAL_STATUS)) {
        Said::AsRead => None,
        Said::Unstated => was_there.then_some(Outdated::LeftOut),
        Said::Another => {
            let is_outdated = if is_there_now(&stated) {
                !stated.iter().any(|code| CAME_BACK.contains(code))
            } else {
                was_there
            };
            is_outdated.then_some(Outdated::Replaced)
        }
    }
}

/// Whether the `document` of an update states a `clinicalStatus` that ends the illness and that
/// `read`, what its standing entry alone reads as, does not give.
fn ends(read: Option<&Value>, document: &Value) -> bool {
    let stated = statuses(Some(document));
    said(read, (document, CLINICAL_STATUS)) == Said::Another
        && !stated.is_empty()
        && !stated.iter().any(|code| THERE_NOW.contains(code))
}

/// Returns the codes of the [`CLINICAL_STATUS`] of `resource`.
fn statuses(resource: Option<&Value>) -> Vec<&str> {
    let status = resource.and_then(|resource| resource.get(CLINICAL_STATUS));
    let codings = status.map_or_default(codings);
    codings.into_iter().filter_map(|(_, code)| code).collect()
}

/// Returns the system and the code of each coding of `concept`.
fn codings(concept: &Value) -> Vec<(Option<&str>, Option<&str>)> {
    let codings = concept.get("coding").and_then(Value::as_array);
    codings
        .into_iter()
        .flatten()
        .map(|coding| {
            let system = coding.get("system").and_then(Value::as_str);
            (system, coding.get("code").and_then(Value::as_str))
        })
        .collect()
}

/// Puts the value `quote` names back into `item` as it stands in `stood`.
///
/// An element of [`STANDS_FOR`] that says what the standing version gives is written
/// into one of the values it was read from, so that one is taken out first.
///
/// # Errors
///
/// Returns a `422` that names a value which has no place in `item`.
fn restore(
    item: &mut serde_json::Value,
    stood: &serde_json::Value,
    quote: &Quote,
) -> Result<(), Refused> {
    if quote.stated_by().is_some() {
        take_away(item, &quote.path);
    }
    put_back(item, stood, &quote.path);
    if nodes(item, &quote.path).is_empty() {
        return Err(Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::NotSupported).diagnosing(format!(
                "a note quotes the {} of the record, which this update would take out, so nothing is changed: state it in its own element",
                quote.name
            )),
        ));
    }
    Ok(())
}

/// Takes the nodes at `path` out of `node`.
fn take_away(node: &mut serde_json::Value, path: &str) {
    let Some((step, below)) = path.strip_prefix('/').and_then(|path| path.split_once(']')) else {
        return;
    };
    let Some((attribute, id)) = step.split_once('[') else {
        return;
    };
    let Some(held) = node.get_mut(attribute) else {
        return;
    };
    if below.is_empty() {
        if let Some(items) = held.as_array_mut() {
            items.retain(|item| !node_id_matches(id, node_id(item)));
        }
        return;
    }
    let held = match held {
        serde_json::Value::Array(items) => items.iter_mut().collect(),
        one => vec![one],
    };
    for item in held {
        if node_id_matches(id, node_id(item)) {
            take_away(item, below);
        }
    }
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
    let is_written = |at: &str| !is_one_path(at, path);
    let merged = beside_items(&is_written, &head, before, item.get(attribute).cloned());
    if let Some((members, merged)) = item.as_object_mut().zip(merged) {
        members.insert(attribute.to_owned(), merged);
    }
}

/// Whether two paths name one node: an archetype can stand with its release in one
/// and without it in the other.
fn is_one_path(one: &str, other: &str) -> bool {
    let (one, other): (Vec<&str>, Vec<&str>) =
        (one.split('/').collect(), other.split('/').collect());
    one.len() == other.len()
        && one.iter().zip(&other).all(|(one, other)| {
            let step = |step: &str| {
                let (attribute, id) = step.trim_end_matches(']').split_once('[')?;
                Some((attribute.to_owned(), id.to_owned()))
            };
            match (step(one), step(other)) {
                (Some((attribute, id)), Some((same, wanted))) => {
                    attribute == same && node_id_matches(&wanted, &id)
                }
                _ => one == other,
            }
        })
}

/// Returns the part of `path` below its step to the archetype `own`, the whole of it
/// when it has none.
fn below<'p>(path: &'p str, own: &str) -> &'p str {
    let mut end = 0_usize;
    for step in path.split_inclusive(']') {
        end = end.saturating_add(step.len());
        let id = step.trim_end_matches(']').rsplit_once('[');
        if id.is_some_and(|(_, id)| node_id_matches(id, own)) {
            return path.get(end..).unwrap_or_default();
        }
    }
    path
}

/// Returns each value of the entry `item` that a resource of `program` quotes when
/// no code or element of FHIR says the same.
fn quotes(program: &Program, item: &serde_json::Value) -> Vec<Quote> {
    let mut rows = BTreeSet::new();
    for root in program.roots() {
        quoting(root.mappings(), &mut rows);
    }
    let mut found = Vec::new();
    for (name, path) in rows {
        let path = below(&path, node_id(item));
        for node in nodes(item, path) {
            let line = if name == ONSET {
                onset_of(node)
            } else {
                let words = node
                    .pointer("/value/value")
                    .and_then(serde_json::Value::as_str);
                words.map(|words| format!("{name}{QUOTED}{words}"))
            };
            if let Some(line) = line {
                found.push(Quote {
                    name: name.clone(),
                    line,
                    path: path.to_owned(),
                });
            }
        }
    }
    found
}

/// Returns what [`ONSET`] says of the duration `node` holds, by the function that writes
/// it; `None` for a node that holds another value.
fn onset_of(node: &serde_json::Value) -> Option<String> {
    let held = node.get("value")?;
    let class = held.get("_type").and_then(serde_json::Value::as_str)?;
    if class != "DV_DURATION" {
        return None;
    }
    let ports = Ports::new().with(SELF_PORT, Datum::new(class, held.clone()));
    // NOTE: no specification governs this: our own design; a duration the function cannot read
    // was given to no reader, so nothing quotes it.
    let said = onset::duration_to_fhir(&ports).ok()??;
    said.as_str().map(str::to_owned)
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
            Method::Programmed { code, .. } if code.as_str() == onset::QUOTED_DURATION => {
                Some(String::from(ONSET))
            }
            Method::Programmed { code, .. } => quoted::ALL
                .iter()
                .find(|quoting| quoting.code == code.as_str())
                .map(|quoting| quoting.about.to_owned()),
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
            .filter(|node| node_id_matches(id, node_id(node)))
            .collect();
    }
    found
}

/// Returns the text of `note`.
fn text_of(note: &Value) -> Option<&str> {
    note.get("text").and_then(Value::as_str)
}

/// Takes each of `quoted` that stands in the `note` of `body` out of it, with a note that
/// holds nothing else, and returns those it took.
///
/// The words of the record can have a line break, so a quote can be several lines.
fn take_out(body: &mut Object, quoted: &BTreeSet<String>) -> BTreeSet<String> {
    let mut taken = BTreeSet::new();
    let Some(notes) = body.get("note").and_then(Value::as_array) else {
        return taken;
    };
    let mut kept = Vec::new();
    for note in notes {
        let text = text_of(note).unwrap_or_default();
        let (gone, own) = parted(text, quoted);
        if gone.is_empty() {
            kept.push(note.clone());
            continue;
        }
        taken.extend(gone.into_iter().cloned());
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

/// Returns each of `quoted` that stands in `text`, and the other lines of it.
///
/// Where two begin at one line, the longer one is meant.
fn parted<'q, 't>(text: &'t str, quoted: &'q BTreeSet<String>) -> (Vec<&'q String>, Vec<&'t str>) {
    let (mut gone, mut own) = (Vec::new(), Vec::new());
    let lines: Vec<&str> = text.lines().collect();
    let mut left = lines.as_slice();
    while let Some((line, below)) = left.split_first() {
        let begun = quoted.iter().filter_map(|quote| {
            let said: Vec<&str> = quote.lines().collect();
            left.starts_with(&said).then_some((quote, said.len()))
        });
        if let Some((quote, length)) = begun.max_by_key(|&(_, length)| length) {
            gone.push(quote);
            left = left.get(length..).unwrap_or_default();
        } else {
            own.push(*line);
            left = below;
        }
    }
    (gone, own)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use fhir_types::codec::Object;
    use fhir_types::codec::Value;

    use super::Quote;
    use super::below;
    use super::put_back;
    use super::restore;
    use super::take_away;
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
    fn a_quote_with_a_line_break_is_taken_out_whole() {
        let first = String::from("verificationStatus in the record: Refuted");
        let whole = format!("{first}\nby a synthetic test\n\nof 2019");
        let quoted = BTreeSet::from([first.clone(), whole.clone()]);
        let mut body = notes(&[&format!("A remark\n{whole}\nAnother"), &first]);
        assert_eq!(quoted, take_out(&mut body, &quoted));
        assert_eq!(notes(&["A remark\nAnother"]), body);
        let part = BTreeSet::from([whole]);
        let mut body = notes(&[&first]);
        assert!(take_out(&mut body, &part).is_empty(), "a part of it");
        assert_eq!(notes(&[&first]), body);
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

    #[test]
    fn a_value_below_an_archetype_with_its_release_is_found_taken_out_and_put_back() {
        let status = |words: &str| {
            serde_json::json!({
                "archetype_node_id": "at0004", "value": { "_type": "DV_TEXT", "value": words }
            })
        };
        let entry = |items: &[serde_json::Value]| {
            serde_json::json!({ "data": { "archetype_node_id": "at0001", "items": [{
                "archetype_node_id": "openEHR-EHR-CLUSTER.problem_qualifier.v2.0.3",
                "items": items
            }] } })
        };
        let path = below(
            "/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[openEHR-EHR-CLUSTER.problem_qualifier.v2]/items[at0004]",
            "openEHR-EHR-EVALUATION.problem_diagnosis.v1.4.1",
        );
        let stood = entry(&[status("Ruled out")]);
        let mut item = entry(&[status("Refuted")]);
        take_away(&mut item, path);
        assert_eq!(entry(&[]), item);
        put_back(&mut item, &stood, path);
        assert_eq!(stood, item);
    }

    // No row of a shipped mapping quotes a value below the events of an entry.
    #[test]
    fn a_quoted_value_with_no_place_in_the_update_refuses_it_by_name() {
        let stood = serde_json::json!({ "data": {
            "archetype_node_id": "at0001",
            "events": [{ "archetype_node_id": "at0002", "data": {
                "archetype_node_id": "at0003",
                "items": [{
                    "archetype_node_id": "at0004",
                    "value": { "_type": "DV_TEXT", "value": "Synthetic words" }
                }]
            } }]
        } });
        let quote = Quote {
            name: String::from("verificationStatus"),
            line: String::from("verificationStatus in the record: Synthetic words"),
            path: String::from("/data[at0001]/events[at0002]/data[at0003]/items[at0004]"),
        };
        let mut item = serde_json::json!({ "data": { "archetype_node_id": "at0001" } });
        let refused = restore(&mut item, &stood, &quote).expect_err("it has no place");
        let said = format!("{refused:?}");
        assert!(
            said.contains("a note quotes the verificationStatus of the record"),
            "{said}"
        );
        assert!(
            !said.contains("Synthetic words"),
            "no value is told: {said}"
        );
    }
}
