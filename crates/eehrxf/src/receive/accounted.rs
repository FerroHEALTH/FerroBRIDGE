// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The received elements a mapping project accounts for, and the issue that
//! declares each one the run carried into no structured element (feature
//! `openehr`).
//!
//! FHIRconnect 1.0.0 is silent on an input element no mapping names, so a run
//! that leaves one out reports nothing; the engine lists instead every element
//! a mapping read (`fhirconnect::engine::outcome::Outcome::reads`). A project
//! names the elements whose loss a reader of the composition must be told of
//! ([`crate::mappings::Project::accounted`]), and each present instance of one
//! that no read reached, in the resource the read names, becomes a `warning`
//! issue of type `incomplete` whose `expression` is the element's FHIRPath,
//! the shape the engine's own losses take. The element stays in the
//! composition's `FEEDER_AUDIT.original_content`. No specification governs
//! this: our own design.
//!
//! The engine records a read where a mapping takes a value, so the section
//! that leads to an entry records none, and neither does a reference a
//! mapping follows into its target. A project that accounts for [`SECTION`]
//! declares each section of the received `Composition` none of whose entries
//! resolves to a resource the run read, at the section, once, and an instance
//! of an element it follows (`crate::mappings::Project::followed`) that
//! resolves to a resource the run read is carried.

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::operation_outcome::OperationOutcomeIssue;
use fhir_types::r4::primitives;
use fhir_types::r4::schema::SCHEMAS;
use fhir_types::schema::Kind;
use fhir_types::schema::TypeSchema;
use fhirconnect::engine::outcome::Location;
use fhirconnect::operations::issues::WARNING;
use fhirconnect::operations::issues::issue;

use crate::receive::reference::{self, Target};

/// The `IssueType` code of an element the composition does not carry
/// (<https://hl7.org/fhir/R4/valueset-issue-type.html>), the code the engine
/// gives its own losses.
const INCOMPLETE: &str = "incomplete";

/// The sentence every issue carries.
const NOT_CARRIED: &str = "the element is carried into no structured element of the \
                           composition; the composition's original content keeps it";

/// The accounted path of a section of the received `Composition`, carried
/// when one of its entries is.
const SECTION: &str = "Composition.section";

/// The accounted path of an entry of the Bundle, whatever its type: one whose resource no
/// read reached and no declared element or section names is declared at its place.
const ENTRY: &str = "Bundle.entry";

/// The accounted status of a document that is not finished, for a project whose template has
/// no place for one and gives every document back as a finished one.
const UNFINISHED: &str = "Composition.status.where($this != 'final')";

/// The types whose entry is declared by its elements, or is the subject the caller resolved.
const APART: [&str; 2] = ["Composition", "Patient"];

/// Returns one issue per present instance of an element `accounted` names
/// that no element of `reads` reached, in the entries of the Bundle `document`;
/// an instance of an element `followed` names that resolves to a resource
/// `reads` reached is carried.
///
/// Each `accounted` entry is a FHIRPath of element names rooted at a resource
/// type (`Observation.referenceRange`), a choice element by its name without a type
/// (`Condition.onset`), one type of it as the JSON writes it (`Observation.effectivePeriod`),
/// [`UNFINISHED`] or [`ENTRY`]. An
/// instance is reported at the shallowest path below which no read lies, so
/// a range no mapping read is one issue and a range whose bounds were read
/// reports only what of it was not.
pub(super) fn not_carried(
    document: &Value,
    accounted: &[&str],
    followed: &[&str],
    reads: &[Location],
) -> Vec<OperationOutcomeIssue> {
    let mut issues = Vec::new();
    let mut named: Vec<(usize, &Value)> = Vec::new();
    let Some(Value::Array(entries)) = document.get("entry") else {
        return issues;
    };
    let resolved = Resolved::new(document, reads);
    for (holder, resource) in entries
        .iter()
        .enumerate()
        .filter_map(|(holder, entry)| Some((holder, entry.get("resource")?)))
    {
        let Some(kind) = resource.get("resourceType").and_then(Value::as_str) else {
            continue;
        };
        let reference = resource
            .get("id")
            .and_then(Value::as_str)
            .map(|id| format!("{kind}/{id}"));
        let read: Vec<&str> = reads
            .iter()
            .filter(|location| location.resource() == reference.as_deref())
            .filter_map(Location::fhir)
            .collect();
        if kind == "Composition" && accounted.contains(&SECTION) {
            named.extend(sections(&resolved, holder, &mut issues));
        }
        if kind == "Composition"
            && accounted.contains(&UNFINISHED)
            && let Some(status) = resource.get("status")
            && status.as_str() != Some("final")
        {
            report("Composition.status", status, None, &read, &mut issues);
        }
        let apart = [SECTION, ENTRY, UNFINISHED];
        for path in accounted.iter().filter(|path| !apart.contains(path)) {
            let Some((root, steps)) = path.split_once('.') else {
                continue;
            };
            if root != kind {
                continue;
            }
            let steps: Vec<&str> = steps.split('.').collect();
            let mut found = Vec::new();
            let held = SCHEMAS.type_named(kind);
            instances((resource, held), String::from(kind), &steps, &mut found);
            let follows = followed.contains(path);
            for (at, value, held) in found {
                if follows && resolved.reaches_read(holder, value) {
                    continue;
                }
                let before = issues.len();
                report(&at, value, held, &read, &mut issues);
                if issues.len() > before {
                    named.push((holder, value));
                }
            }
        }
    }
    if accounted.contains(&ENTRY) {
        resolved.unread_entries(named, &mut issues);
    }
    issues
}

/// The entries of a received document and the resources a run read, to tell
/// whether a reference names a resource the run carried.
struct Resolved<'d> {
    entries: Vec<reference::Entry<'d>>,
    read: BTreeSet<&'d str>,
}

impl<'d> Resolved<'d> {
    /// Reads the entries of the Bundle `document` and the resources `reads`
    /// reached.
    fn new(document: &'d Value, reads: &'d [Location]) -> Self {
        Self {
            entries: document.as_object().map_or_default(reference::entries),
            read: reads.iter().filter_map(Location::resource).collect(),
        }
    }

    /// Returns whether `value`, held by the resource of the entry at `holder`, is a
    /// reference that resolves to an entry, or to a resource its holder contains, that the
    /// run read.
    fn reaches_read(&self, holder: usize, value: &Value) -> bool {
        // NOTE: no specification governs this: our own design; a reference that names no single entry
        // names no resource the run read, so it carries nothing.
        let target = value
            .as_object()
            .and_then(|reference| reference::resolve_in(&self.entries, holder, reference).ok());
        match target {
            Some(Target::Entry(index)) => self.is_read(index),
            Some(Target::Contained { entry, ref id }) => self
                .resource(entry)
                .and_then(|resource| resource.get("contained")?.as_array())
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
                .filter(|held| held.get("id").and_then(Value::as_str) == Some(id))
                .filter_map(name_of)
                .any(|named| self.read.contains(named.as_str())),
            None => false,
        }
    }

    /// Returns the resource of the entry at `index`.
    fn resource(&self, index: usize) -> Option<&'d Object> {
        self.entries.get(index)?.resource
    }

    /// Returns whether the run read the resource of the entry at `index`.
    fn is_read(&self, index: usize) -> bool {
        self.resource(index)
            .and_then(name_of)
            .is_some_and(|named| self.read.contains(named.as_str()))
    }

    /// Appends one issue per entry whose resource the run did not read and that nothing of
    /// `named` names, each an element that was declared, with the entry that holds it.
    ///
    /// A resource that a declared one names is said to be missing with it.
    fn unread_entries(
        &self,
        named: Vec<(usize, &'d Value)>,
        issues: &mut Vec<OperationOutcomeIssue>,
    ) {
        let mut covered = BTreeSet::new();
        let mut left = named;
        while let Some((holder, value)) = left.pop() {
            match value {
                Value::Object(members) => {
                    if let Ok(Target::Entry(index)) =
                        reference::resolve_in(&self.entries, holder, members)
                        && !self.is_read(index)
                        && covered.insert(index)
                        && let Some(resource) = self.resource(index)
                    {
                        left.extend(resource.values().map(|member| (index, member)));
                    }
                    left.extend(members.values().map(|member| (holder, member)));
                }
                Value::Array(items) => left.extend(items.iter().map(|item| (holder, item))),
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
            }
        }
        for index in 0..self.entries.len() {
            let Some(kind) = self
                .resource(index)
                .and_then(|resource| resource.get("resourceType")?.as_str())
            else {
                continue;
            };
            if APART.contains(&kind) || covered.contains(&index) || self.is_read(index) {
                continue;
            }
            let text = format!(
                "the {kind} of this entry is carried into no structured element of the \
                 composition; the composition's original content keeps it"
            );
            let mut declared = issue(WARNING, INCOMPLETE, &text);
            declared.expression = vec![primitives::String::from(format!("{ENTRY}[{index}]"))];
            issues.push(declared);
        }
    }
}

/// Returns the type and the id of `resource`, as a read names it.
fn name_of(resource: &Object) -> Option<String> {
    let text = |name: &str| resource.get(name).and_then(Value::as_str);
    Some(format!("{}/{}", text("resourceType")?, text("id")?))
}

/// Appends one issue per section of the `Composition` of the entry at
/// `holder` none of whose entries resolves to a resource the run read, and returns
/// each such section with `holder`.
fn sections<'d>(
    resolved: &Resolved<'d>,
    holder: usize,
    issues: &mut Vec<OperationOutcomeIssue>,
) -> Vec<(usize, &'d Value)> {
    let mut named = Vec::new();
    let Some(Value::Array(held)) = resolved
        .entries
        .get(holder)
        .and_then(|entry| entry.resource)
        .and_then(|composition| composition.get("section"))
    else {
        return named;
    };
    for (index, section) in held.iter().enumerate() {
        let carried = section
            .get("entry")
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .any(|entry| resolved.reaches_read(holder, entry));
        if !carried {
            let mut declared = issue(WARNING, INCOMPLETE, NOT_CARRIED);
            declared.expression = vec![primitives::String::from(format!("{SECTION}[{index}]"))];
            issues.push(declared);
            named.push((holder, section));
        }
    }
    named
}

/// Appends every instance of the element `steps` names below `value`, which is of the type
/// `held`, with its FHIRPath rendered from `path`, an index on every repeating step, and the
/// type it holds.
///
/// R4 json.html §Choice of data types writes `onsetDateTime` for the element `onset`, which a
/// step names as FHIRPath does. A step may name one type of it instead, and the path it renders
/// is the one of the element.
fn instances<'value>(
    (value, held): (&'value Value, Option<&'static TypeSchema>),
    path: String,
    steps: &[&str],
    found: &mut Vec<Instance<'value>>,
) {
    let Some((step, rest)) = steps.split_first() else {
        found.push((path, value, held));
        return;
    };
    let member = value.as_object().and_then(|members| {
        members
            .iter()
            .filter(|(key, _)| !key.starts_with('_'))
            .find(|(key, _)| element_of(held, key).0 == *step || key.as_str() == *step)
    });
    let Some((key, member)) = member else {
        return;
    };
    let (name, inner) = element_of(held, key);
    match member {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                instances(
                    (item, inner),
                    format!("{path}.{name}[{index}]"),
                    rest,
                    found,
                );
            }
        }
        member => instances((member, inner), format!("{path}.{name}"), rest, found),
    }
}

/// An instance of an accounted element: its FHIRPath, its value and the type it holds.
type Instance<'value> = (String, &'value Value, Option<&'static TypeSchema>);

/// Appends the issues of the instance `value` at `path`, of the type `held`,
/// that `read` leaves unreached.
fn report(
    path: &str,
    value: &Value,
    held: Option<&'static TypeSchema>,
    read: &[&str],
    issues: &mut Vec<OperationOutcomeIssue>,
) {
    if read.iter().any(|reached| within(path, reached)) {
        return;
    }
    if !read.iter().any(|reached| within(reached, path)) {
        let mut declared = issue(WARNING, INCOMPLETE, NOT_CARRIED);
        declared.expression = vec![primitives::String::from(path)];
        issues.push(declared);
        return;
    }
    match value {
        Value::Object(members) => {
            for (key, member) in members {
                let (name, inner) = element_of(held, key);
                report(&format!("{path}.{name}"), member, inner, read, issues);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                report(&format!("{path}[{index}]"), item, held, read, issues);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Returns the FHIRPath name of the element the JSON member `key` of a `held`
/// is, with the type it holds.
fn element_of<'key>(
    held: Option<&'static TypeSchema>,
    key: &'key str,
) -> (&'key str, Option<&'static TypeSchema>) {
    // NOTE: R4 json.html §Primitive Types: `_name` holds the id and
    // extensions of the primitive `name`, so it is reported under it.
    let name = key.strip_prefix('_').unwrap_or(key);
    let Some(member) = held.and_then(|held| held.member(key)) else {
        return (name, None);
    };
    let inner = match member.kind {
        _ if member.sibling => SCHEMAS.type_named("Element"),
        Kind::Complex(of) => SCHEMAS.type_named(of),
        _ => None,
    };
    // NOTE: R4 fhirpath.html §Polymorphism in FHIR: a choice is named without its `[x]`, so
    // `valueAnnotation` is `value`, the name a run records its reads under.
    (member.field.name, inner)
}

/// Returns whether the element at `path` lies at or below `ancestor`.
fn within(path: &str, ancestor: &str) -> bool {
    path.strip_prefix(ancestor)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.') || rest.starts_with('['))
}

#[cfg(test)]
mod tests {
    use fhir_types::r4::schema::SCHEMAS;

    use super::element_of;
    use super::within;

    #[test]
    fn a_choice_is_named_without_its_type() {
        let extension = SCHEMAS.type_named("Extension");
        let (name, inner) = element_of(extension, "valueAnnotation");
        assert_eq!(name, "value");
        assert_eq!(inner.map(|held| held.name), Some("Annotation"));
        assert_eq!(element_of(extension, "_valueString").0, "value");
        assert_eq!(element_of(extension, "url").0, "url");
        assert_eq!(element_of(None, "_text").0, "text");
    }

    #[test]
    fn an_element_lies_within_itself_and_its_ancestors_alone() {
        assert!(within("Observation.basedOn[0]", "Observation.basedOn[0]"));
        assert!(within(
            "Observation.basedOn[0].identifier",
            "Observation.basedOn[0]"
        ));
        assert!(within("Observation.basedOn[0]", "Observation.basedOn"));
        assert!(!within("Observation.basedOn[1]", "Observation.basedOn[0]"));
        assert!(!within("Observation.basedOnX", "Observation.basedOn"));
    }
}
