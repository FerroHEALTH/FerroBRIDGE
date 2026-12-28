// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The end of a run: the translations asked, the writes applied, the
//! required-element pass, and the Bundle assembled.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ferrobridge_term::request::Translation;
use fhir_types::codec::{Json, Value};
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::tree::Occurrence;
use fhirconnect::tree::element::Move;
use fhirconnect::tree::path::FhirPath;
use fhirconnect::tree::write::{write, write_resolved};

use crate::map::carried::Carried;
use crate::map::constraint;
use crate::map::run::dangling::{Unlinked, unlink};
use crate::map::run::dose;
use crate::map::run::encounter;
use crate::map::run::lost::{Landed, landed};
use crate::map::run::patient;
use crate::map::run::range;
use crate::map::run::resource::document_of;
use crate::map::run::text::has_all;
use crate::map::run::undated;
use crate::map::run::unit;
use crate::map::run::write::resolve_path;
use crate::map::run::{Identity, Kept, Pending, Request, Resource, Run, Write};
use crate::map::terminology::Terminology;
use crate::map::{MapError, Outcome};
use crate::parse::Location;
use ferrobridge_term::client::Client;

/// A resource that enters the Bundle: its type, its full url and its document.
type Entered = (String, String, Value);

/// Where the first value of each entry came from, in entry order.
type Origins = Vec<Option<Location>>;

/// A finished run: the Bundle, where its entries came from, the element each
/// field went to, and the outcomes.
type Finished = (Value, Origins, Vec<Carried>, Vec<Outcome>);

/// Asks `translator` for each of `requests` in one request and sets their
/// answers, and returns how many translations that were.
///
/// # Errors
///
/// Returns [`MapError::Terminology`] when the server refuses a translation
/// before the one that answers, or cannot be reached.
async fn answer(translator: &Client, requests: Vec<&mut Request>) -> Result<usize, MapError> {
    let asked: Vec<Translation> = requests
        .iter()
        .flat_map(|request| {
            request.groups.iter().map(|group| {
                Translation::new(group.source.as_str(), request.code.as_str())
                    .with_concept_map(request.url.as_str())
                    .with_target_system(group.target.as_str())
            })
        })
        .collect();
    let refused = |concept_map: &str, source| MapError::Terminology {
        concept_map: concept_map.to_owned(),
        source: Box::new(source),
    };
    let Some(first) = requests.iter().find(|request| !request.groups.is_empty()) else {
        return Ok(0);
    };
    let mut answers = translator
        .translate_all(&asked)
        .await
        .map_err(|source| refused(&first.url, source))?
        .into_iter();
    for request in requests {
        for answer in answers.by_ref().take(request.groups.len()) {
            if request.answer.is_some() {
                continue;
            }
            let answer = answer.map_err(|source| refused(&request.url, source))?;
            request.answer = answer.accepted().find_map(|found| found.concept.clone());
        }
    }
    Ok(asked.len())
}

impl Run<'_> {
    /// Asks the translator for every recorded translation, in one request.
    ///
    /// Each table value is asked of every target system of its map, and the
    /// answer is the first system's, in the map's order, that holds an
    /// accepted concept, as asking them one after the other would give. What a map
    /// that extends one of the guide's has no answer for is asked of the guide's
    /// (`Maps::extended`), in a second request.
    ///
    /// # Errors
    ///
    /// Returns [`MapError::Terminology`] when the server refuses a
    /// translation before the one that answers, or cannot be reached, and what
    /// [`Run::leave_other_systems`] returns.
    pub(in crate::map) async fn translate(
        &mut self,
        terminology: Option<&Terminology>,
    ) -> Result<usize, MapError> {
        let Some(terminology) = terminology else {
            let unanswered: Vec<Outcome> = self
                .requests
                .iter()
                .filter(|request| request.kept != Kept::Open)
                .map(|request| Outcome::NoTerminology {
                    at: request.at.clone(),
                    row: request.row.clone(),
                })
                .collect();
            self.outcomes.extend(unanswered);
            return Ok(0);
        };
        self.leave_other_systems(terminology).await?;
        let translator = terminology.client();
        let mut asked = answer(translator, self.requests.iter_mut().collect()).await?;
        // NOTE: no specification governs this: our own design; a server that does not hold the
        // extending map yet still translates each code the guide's own map has.
        let mut extended: Vec<Request> = Vec::new();
        let mut places = Vec::new();
        for (place, request) in self.requests.iter().enumerate() {
            if request.answer.is_none()
                && let Some(map) = self.corpus.extended(&request.url)
            {
                places.push(place);
                extended.push(Request {
                    url: map.url.clone(),
                    ..request.clone()
                });
            }
        }
        asked = asked.saturating_add(answer(translator, extended.iter_mut().collect()).await?);
        for (place, found) in places.into_iter().zip(extended) {
            if let Some(request) = self.requests.get_mut(place) {
                request.answer = found.answer;
            }
        }
        let unanswered: Vec<Outcome> = self
            .requests
            .iter()
            .filter(|request| request.answer.is_none() && request.kept != Kept::Open)
            .map(|request| Outcome::Untranslated {
                at: request.at.clone(),
                row: request.row.clone(),
                concept_map: request.url.clone(),
            })
            .collect();
        self.outcomes.extend(unanswered);
        self.keep_untranslated();
        Ok(asked)
    }

    /// Returns each code without a translation that an element R4 requires is read from:
    /// the full url of its resource among `resources`, the element, and the outcome when
    /// the resource is left out for lack of it.
    fn uncoded(&self, resources: &[Resource]) -> Vec<(String, String, Outcome)> {
        let requests = self.requests.iter().filter(|request| {
            request.answer.is_none() && matches!(request.kept, Kept::Nowhere | Kept::Open)
        });
        requests
            .filter_map(|request| {
                let resource = resources.get(request.leaf.resource)?;
                let element = request.leaf.slots.first()?;
                let outcome = Outcome::ResourceUncoded {
                    at: request.at.clone(),
                    row: request.row.clone(),
                    resource: resource.type_name.clone(),
                    full_url: resource.full_url.clone(),
                };
                Some((resource.full_url.clone(), element.name.to_string(), outcome))
            })
            .collect()
    }

    /// Applies every write and returns the envelope's document, when it was
    /// built, and each resource's type, full url and document with the place its
    /// first value came from, in the order the run created them, with every
    /// dangling reference removed.
    fn documents(&mut self) -> (Option<Value>, Vec<(Entered, Option<Location>)>) {
        self.siblings();
        let mut documents = Vec::new();
        let mut values = BTreeSet::from_iter(core::mem::take(&mut self.joined));
        let resources = core::mem::take(&mut self.resources);
        for resource in resources.iter().filter(|resource| !resource.omitted) {
            let mut document = self.build(resource, &mut values);
            if resource.type_name == "Observation" {
                unit::leave_out_alone(&mut document);
                for _kept in 0..range::bounds(&mut document) {
                    self.outcomes.push(Outcome::TextRange {
                        full_url: resource.full_url.clone(),
                    });
                }
            }
            documents.push((resource, document));
        }
        patient::refer(&mut documents);
        undated::say(&mut documents);
        for full_url in dose::settle(&mut documents) {
            self.outcomes.push(Outcome::AmountNotKnown { full_url });
        }
        let uncoded = self.uncoded(&resources);
        let mut entries: Vec<(&Resource, Value)> = Vec::new();
        let mut envelope = None;
        for (resource, mut document) in documents {
            let complete = self.complete(resource, &mut document);
            if resource.identity == Identity::Envelope {
                envelope = Some(document);
                continue;
            }
            if !complete {
                let of_it = uncoded.iter().filter(|(url, ..)| *url == resource.full_url);
                let lacking = of_it.filter(|(_, element, _)| document.get(element).is_none());
                let lacking = lacking.map(|(_, _, outcome)| outcome.clone());
                self.outcomes.extend(lacking);
                continue;
            }
            if let Value::Object(object) = &document {
                let decoded = fhir_types::r4::resource::Resource::from_json(
                    object,
                    &mut fhir_types::codec::Path::root(&resource.type_name),
                );
                if let Err(error) = decoded {
                    self.outcomes.push(Outcome::Undecodable {
                        resource: resource.type_name.clone(),
                        full_url: resource.full_url.clone(),
                        error,
                    });
                    continue;
                }
            }
            entries.push((resource, document));
        }
        self.unlink(&resources, &mut entries);
        self.lost(&values, &entries);
        let entries = entries
            .into_iter()
            .map(|(resource, document)| {
                let origin = resource.writes.first().map(|write| write.at.clone());
                let entry = (
                    resource.type_name.clone(),
                    resource.full_url.clone(),
                    document,
                );
                (entry, origin)
            })
            .collect();
        (envelope, entries)
    }

    /// Applies every write and returns each resource's type, full url and
    /// document, in the order the run created them, with the outcomes.
    pub(in crate::map) fn resources(mut self) -> (Vec<Entered>, Vec<Outcome>) {
        let (_, entries) = self.documents();
        let entries = entries.into_iter().map(|(entry, _)| entry).collect();
        (entries, self.outcomes)
    }

    /// Applies every write and assembles the Bundle, with the place each entry's
    /// first value came from and the element each field went to.
    ///
    /// # Errors
    ///
    /// Returns [`MapError::NoMessageHeader`] when the Bundle is a `message`
    /// and no complete `MessageHeader` enters it.
    pub(in crate::map) fn finish(mut self) -> Result<Finished, MapError> {
        let (envelope, mut entries) = self.documents();
        entries.sort_by_key(|((type_name, _, _), _)| type_name != "MessageHeader");
        let mut bundle = envelope.unwrap_or_else(|| document_of("Bundle"));
        let message = bundle.get("type").and_then(Value::as_str) == Some("message");
        let headed = entries
            .first()
            .is_some_and(|((type_name, _, _), _)| type_name == "MessageHeader");
        // NOTE: HL7 R4 Bundle invariant bdl-12: a `message` Bundle's first resource is a
        // MessageHeader, so a run that could not complete one refuses the message.
        if message && !headed {
            let dropped = self
                .outcomes
                .iter()
                .rev()
                .find(|outcome| match outcome {
                    Outcome::MissingRequired {
                        resource, element, ..
                    } => resource == "MessageHeader" && element == "MessageHeader",
                    Outcome::Undecodable { resource, .. } => resource == "MessageHeader",
                    _ => false,
                })
                .cloned()
                .map(Box::new);
            return Err(MapError::NoMessageHeader { dropped });
        }
        let (entries, origins) = entries.into_iter().unzip();
        enter(&mut bundle, entries, &mut self.outcomes);
        let carried = core::mem::take(&mut self.carried);
        let carried = self.with_lines(carried);
        Ok((bundle, origins, carried, self.outcomes))
    }

    /// Removes every reference a kept entry holds to a resource left out of
    /// the Bundle, counting each, and leaves out an entry the removal makes
    /// incomplete, until no reference dangles.
    ///
    /// NOTE: no specification governs this: our own design; the reference goes and the
    /// referring resource stays, so the Bundle resolves (R4 Bundle §Resolving references).
    fn unlink(&mut self, resources: &[Resource], entries: &mut Vec<(&Resource, Value)>) {
        let mut dropped: BTreeMap<String, String> = resources
            .iter()
            .filter(|resource| resource.identity != Identity::Envelope)
            .filter(|resource| {
                !entries
                    .iter()
                    .any(|(kept, _)| kept.full_url == resource.full_url)
            })
            .map(|resource| (resource.full_url.clone(), resource.type_name.clone()))
            .collect();
        loop {
            let mut incomplete = Vec::new();
            for (position, (resource, document)) in entries.iter_mut().enumerate() {
                let mut found = Vec::new();
                unlink(document, &resource.type_name, &dropped, &mut found);
                if found.is_empty() {
                    continue;
                }
                for Unlinked {
                    element,
                    target,
                    target_resource,
                } in found
                {
                    self.outcomes.push(Outcome::DanglingReference {
                        resource: resource.type_name.clone(),
                        full_url: resource.full_url.clone(),
                        element,
                        target_resource,
                        target,
                    });
                }
                if !self.complete(resource, document) {
                    incomplete.push(position);
                }
            }
            if incomplete.is_empty() {
                return;
            }
            for position in incomplete.into_iter().rev() {
                if position < entries.len() {
                    let (resource, _) = entries.remove(position);
                    dropped.insert(resource.full_url.clone(), resource.type_name.clone());
                }
            }
        }
    }

    /// Drops from `document` every element that lacks one its definition
    /// requires, counting each, and answers whether the resource itself is
    /// complete.
    ///
    /// NOTE: no specification governs this: our own design; an element whose
    /// required sibling no row wrote is left out, so the resource decodes.
    fn complete(&mut self, resource: &Resource, document: &mut Value) -> bool {
        let (Value::Object(object), Some(schema)) =
            (document, SCHEMAS.type_named(&resource.type_name))
        else {
            return true;
        };
        if resource.type_name == "Encounter" {
            encounter::state(object);
        }
        let mut dropped = Vec::new();
        let incomplete = constraint::prune(object, schema, &resource.type_name, &mut dropped);
        let missing = |element: String, required: &str| Outcome::MissingRequired {
            resource: resource.type_name.clone(),
            full_url: resource.full_url.clone(),
            element,
            required: String::from(required),
        };
        for found in dropped {
            self.outcomes.push(missing(found.element, found.required));
        }
        let Some(required) = incomplete else {
            return true;
        };
        self.outcomes
            .push(missing(resource.type_name.clone(), required));
        false
    }

    /// Answers whether a write may go ahead, counting why when it may not: an
    /// element an earlier write filled, or a value outside the lexical form
    /// of the primitive `resolved` ends on.
    fn admits(
        &mut self,
        pending: &Write,
        resolved: &fhirconnect::tree::element::Resolved,
        value: &Value,
        superseded: bool,
    ) -> bool {
        if superseded {
            self.outcomes.push(Outcome::Superseded {
                at: pending.at.clone(),
                row: pending.row.clone(),
            });
            return false;
        }
        let Some((element, fhir_type, error)) = refusal(resolved, value) else {
            return true;
        };
        self.outcomes.push(Outcome::InvalidValue {
            at: pending.at.clone(),
            row: pending.row.clone(),
            element,
            fhir_type: String::from(fhir_type),
            error,
        });
        false
    }

    /// Applies one resource's writes in order, and adds each value of a
    /// result it holds then to `values`.
    fn build(&mut self, resource: &Resource, values: &mut BTreeSet<Landed>) -> Value {
        let mut document = document_of(&resource.type_name);
        let mut indices: BTreeMap<(Vec<usize>, String, String), usize> = BTreeMap::new();
        let mut lengths: BTreeMap<(Vec<usize>, String), usize> = BTreeMap::new();
        let mut written: BTreeSet<(String, Vec<usize>)> = BTreeSet::new();
        let mut chosen: BTreeMap<(String, Vec<usize>), String> = BTreeMap::new();
        let full_url: Arc<str> = Arc::from(resource.full_url.as_str());
        for pending in &resource.writes {
            let Some(value) = self.settle(&pending.value) else {
                continue;
            };
            let names: Vec<&str> = pending.slots.iter().map(|slot| &*slot.name).collect();
            let place = match resolve_path(&resource.type_name, &names) {
                Ok(place) => place,
                Err(error) => {
                    self.outcomes.push(Outcome::UnknownElement {
                        at: pending.at.clone(),
                        row: pending.row.clone(),
                        error,
                    });
                    continue;
                }
            };
            let mut occurrence = Vec::new();
            let mut fresh = Vec::new();
            let mut prefix = String::new();
            for (slot, repeats) in pending.slots.iter().zip(&place.repeats) {
                prefix.push('.');
                prefix.push_str(&slot.name);
                if !repeats {
                    continue;
                }
                let key = (occurrence.clone(), prefix.clone(), slot.key.clone());
                let index = if let Some(index) = indices.get(&key) {
                    *index
                } else {
                    let length = (occurrence.clone(), prefix.clone());
                    let next = lengths.get(&length).copied().unwrap_or_default();
                    fresh.push((key, length, next));
                    next
                };
                occurrence.push(index);
            }
            let leaf = (prefix.clone(), occurrence.clone());
            let taken = alternatives(&place.resolved, &occurrence);
            let superseded = written.contains(&leaf)
                || taken
                    .iter()
                    .any(|(choice, key)| chosen.get(choice).is_some_and(|earlier| earlier != key));
            if !self.admits(pending, &place.resolved, &value, superseded) {
                continue;
            }
            let cut = value
                .as_str()
                .is_some_and(|text| !has_all(&pending.words, text));
            match write_resolved(
                &mut document,
                &place.path,
                &place.resolved,
                &Occurrence::new(occurrence),
                value,
            ) {
                Ok(()) => {
                    for (key, length, next) in fresh {
                        indices.insert(key, next);
                        lengths.insert(length, next.saturating_add(1));
                    }
                    written.insert(leaf);
                    chosen.extend(taken);
                    values.extend(landed(resource, pending));
                    if let Some(field) = pending.at.field {
                        self.carried.push(Carried {
                            segment: pending.at.segment.clone(),
                            sequence: pending.at.sequence,
                            field,
                            full_url: Arc::clone(&full_url),
                            path: format!("{}{prefix}", resource.type_name),
                        });
                    }
                    if cut {
                        self.outcomes.push(Outcome::ValueLost {
                            at: pending.at.clone(),
                        });
                    }
                }
                Err(error) => self.outcomes.push(Outcome::Unwritable {
                    at: pending.at.clone(),
                    row: pending.row.clone(),
                    error,
                }),
            }
        }
        document
    }

    /// The value a pending write carries once the translations are in.
    pub(super) fn settle(&self, pending: &Pending) -> Option<Value> {
        match pending {
            Pending::Ready(value) => Some(value.clone()),
            Pending::Translation { request, part } => self.requests.get(*request)?.part(*part),
            Pending::Registry { lookup } => {
                self.lookups.get(*lookup)?.answer.clone().map(Value::String)
            }
            Pending::Sibling { .. } => None,
        }
    }
}

/// The Bundle paths of an entry's members.
const ENTRY_PATHS: [&str; 2] = ["$resource.entry.fullUrl", "$resource.entry.resource"];

/// Writes each entry's `fullUrl` and resource into `bundle` at its index,
/// counting every member the writer refuses as [`Outcome::EntryUnwritable`].
fn enter(bundle: &mut Value, entries: Vec<Entered>, outcomes: &mut Vec<Outcome>) {
    for (index, (resource, full_url, document)) in entries.into_iter().enumerate() {
        let occurrence = Occurrence::new([index]);
        let [url_path, resource_path] = ENTRY_PATHS;
        for (path, value) in [
            (url_path, Value::String(full_url.clone())),
            (resource_path, document),
        ] {
            #[expect(
                clippy::expect_used,
                reason = "ENTRY_PATHS are literals in the FHIRPath grammar, which the test below parses"
            )]
            let parsed = path
                .parse::<FhirPath>()
                .expect("an entry path should parse");
            if let Err(error) = write(&SCHEMAS, bundle, &parsed, &occurrence, value) {
                outcomes.push(Outcome::EntryUnwritable {
                    resource: resource.clone(),
                    full_url: full_url.clone(),
                    path,
                    error,
                });
            }
        }
    }
}

/// The choice elements a write steps through, each keyed by its instance
/// (the members before it, the stem and the occurrence indices spent so far)
/// with the alternative the write takes.
///
/// A choice element that does not repeat holds one alternative
/// (<https://hl7.org/fhir/R4/json.html>, choice elements;
/// <https://hl7.org/fhir/R4/elementdefinition.html>, `ElementDefinition.max`),
/// so a write taking another alternative of an instance already written is
/// refused.
fn alternatives(
    resolved: &fhirconnect::tree::element::Resolved,
    occurrence: &[usize],
) -> Vec<((String, Vec<usize>), String)> {
    let mut found = Vec::new();
    let mut members = String::new();
    let mut spent = 0usize;
    for step in resolved.moves() {
        let (Move::Member(field) | Move::Extension { field, .. }) = step else {
            continue;
        };
        let stem = field
            .path()
            .rsplit('.')
            .next()
            .and_then(|name| name.strip_suffix("[x]"));
        if let Some(stem) = stem.filter(|_| !field.repeats()) {
            let spent_indices = occurrence.get(..spent).unwrap_or_default().to_vec();
            found.push((
                (format!("{members}.{stem}"), spent_indices),
                String::from(field.key()),
            ));
        }
        if field.repeats() {
            spent = spent.saturating_add(1);
        }
        members.push('.');
        members.push_str(field.key());
    }
    found
}

/// The element, primitive type and refusal of a value outside the lexical
/// form of the primitive `resolved` ends on, `None` when the value keeps it
/// or the path ends on no primitive.
fn refusal(
    resolved: &fhirconnect::tree::element::Resolved,
    value: &Value,
) -> Option<(String, &'static str, fhir_types::codec::DecodeErrorKind)> {
    if !matches!(
        resolved.location(),
        fhirconnect::tree::element::Location::Primitive(_)
            | fhirconnect::tree::element::Location::Attribute
    ) {
        return None;
    }
    let code = resolved.type_code()?;
    let error = constraint::lexical(code, value).err()?;
    Some((String::from(resolved.leaf()), code, error))
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;
    use fhirconnect::tree::path::FhirPath;

    use super::{ENTRY_PATHS, alternatives, enter};
    use crate::map::Outcome;
    use crate::map::run::write::resolve_path;

    #[test]
    fn the_entry_paths_parse() {
        for path in ENTRY_PATHS {
            assert!(path.parse::<FhirPath>().is_ok(), "{path} parses");
        }
    }

    #[test]
    fn an_entry_the_writer_refuses_is_counted_naming_the_resource() {
        let mut bundle: Value = serde_json::from_str(
            r#"{"resourceType":"Bundle","type":"message","entry":"not an array"}"#,
        )
        .expect("a JSON document");
        let patient: Value =
            serde_json::from_str(r#"{"resourceType":"Patient"}"#).expect("a JSON document");
        let mut outcomes = Vec::new();
        enter(
            &mut bundle,
            vec![(String::from("Patient"), String::from("urn:uuid:p"), patient)],
            &mut outcomes,
        );
        let refused: Vec<(&str, &str, &str)> = outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                Outcome::EntryUnwritable {
                    resource,
                    full_url,
                    path,
                    ..
                } => Some((resource.as_str(), full_url.as_str(), *path)),
                _ => None,
            })
            .collect();
        assert_eq!(
            refused,
            [
                ("Patient", "urn:uuid:p", "$resource.entry.fullUrl"),
                ("Patient", "urn:uuid:p", "$resource.entry.resource"),
            ]
        );
        assert_eq!(outcomes.len(), 2, "each refused member is one outcome");
    }

    #[test]
    fn two_alternatives_of_one_extension_value_share_the_choice_instance() {
        let string = resolve_path("Observation", &["extension", "valueString"]).expect("a path");
        let concept = resolve_path(
            "Observation",
            &["extension", "valueCodeableConcept", "coding", "code"],
        )
        .expect("a path");
        let choice = (String::from(".extension.value"), vec![0]);
        assert_eq!(
            alternatives(&string.resolved, &[0]),
            vec![(choice.clone(), String::from("valueString"))]
        );
        assert_eq!(
            alternatives(&concept.resolved, &[0, 0]),
            vec![(choice, String::from("valueCodeableConcept"))]
        );
        assert_eq!(
            alternatives(&concept.resolved, &[1, 0]),
            vec![(
                (String::from(".extension.value"), vec![1]),
                String::from("valueCodeableConcept")
            )]
        );
    }
}
