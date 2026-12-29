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
//!
//! A project that accounts for [`ENTRY`] declares each entry the run read nothing of, by what a
//! clinician calls it and its place, also when a declared section or element refers to it. The
//! `diagnostics` of an issue about an element name the entry that holds it.

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::operation_outcome::OperationOutcomeIssue;
use fhir_types::r4::primitives;
use fhir_types::r4::schema::SCHEMAS;
use fhir_types::schema::Kind;
use fhir_types::schema::TypeSchema;
use fhirconnect::engine::member;
use fhirconnect::engine::outcome::Location;
use fhirconnect::operations::issues::INFORMATION;
use fhirconnect::operations::issues::WARNING;
use fhirconnect::operations::issues::issue;

use crate::receive::reference::{self, Target};
use crate::receive::stopped;

/// The `IssueType` code of an element the composition does not carry
/// (<https://hl7.org/fhir/R4/valueset-issue-type.html>), the code the engine
/// gives its own losses.
const INCOMPLETE: &str = "incomplete";

/// The sentence every issue carries.
const NOT_CARRIED: &str = "the element is carried into no structured element of the \
                           composition; the composition's original content keeps it";

/// What a medicine is called that stands in the section of the stopped ones.
const STOPPED: &str = "a medicine the document lists as stopped before it was written";

/// What the answer says of the patient a document states.
const OF_THE_PATIENT: &str = "the record is about the patient of its EHR, so what the document \
                              states of the patient is taken into no element of the composition \
                              and does not change the patient index; the composition's original \
                              content keeps it";

/// The `IssueType` code of what is told and is no loss of the record.
const INFORMATIONAL: &str = "informational";

/// The accounted path of a section of the received `Composition`, carried
/// when one of its entries is.
const SECTION: &str = "Composition.section";

/// The accounted path of an entry of the Bundle, whatever its type.
///
/// One whose resource the run did not read is declared at its place, and one it read in part, of
/// a type the project names no element of, by each element it did not read.
const ENTRY: &str = "Bundle.entry";

/// The types whose entry is declared by its elements, or is the subject the caller resolved.
const APART: [&str; 2] = ["Composition", "Patient"];

/// The types a party of the record is made of, by its name and an identifier.
const PARTIES: [&str; 5] = [
    "Device",
    "Organization",
    "Practitioner",
    ROLE,
    "RelatedPerson",
];

/// The type that names a person by a reference.
const ROLE: &str = "PractitionerRole";

/// What the record holds of a party, or the engine names itself when the record does not.
const OF_A_PARTY: [&str; 6] = [
    "code",
    "deviceName",
    "identifier",
    "name",
    "organization",
    "practitioner",
];

/// The members that name a resource or its patient, or repeat it for a reader.
const UNSAID: [&str; 7] = [
    "id",
    "implicitRules",
    "meta",
    "patient",
    "resourceType",
    "subject",
    "text",
];

/// Returns one issue per present instance of an element `accounted` names
/// that no element of `reads` reached, in the entries of the Bundle `document`;
/// an instance of an element `followed` names that resolves to a resource
/// `reads` reached is carried.
///
/// Each `accounted` entry is a FHIRPath of element names rooted at a resource
/// type (`Observation.referenceRange`), a choice element by its name without a type
/// (`Condition.onset`), one type of it as the JSON writes it (`Observation.effectivePeriod`),
/// or [`ENTRY`]. An entry `told` names was declared before, and `stopped` is the code of the
/// section of the medicines that were stopped. An
/// instance is reported at the shallowest path below which no read lies, so
/// a range no mapping read is one issue and a range whose bounds were read
/// reports only what of it was not.
pub(super) fn not_carried(
    document: &Value,
    accounted: &[&str],
    followed: &[&str],
    reads: &[Location],
    told: &[String],
    stopped: Option<&str>,
) -> Vec<OperationOutcomeIssue> {
    let mut issues = Vec::new();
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
        let read = read_of(reads, reference.as_deref());
        if kind == "Composition" && accounted.contains(&SECTION) {
            let held = resource.get("section").and_then(Value::as_array);
            let place = (holder, SECTION);
            sections(
                &resolved,
                place,
                held.unwrap_or_default(),
                &read,
                &mut issues,
            );
        }
        for path in (accounted.iter()).filter(|path| ![SECTION, ENTRY].contains(path)) {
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
                for declared in issues.iter_mut().skip(before) {
                    declared.diagnostics = Some(primitives::String::from(at_entry(holder)));
                }
            }
        }
    }
    if accounted.contains(&ENTRY) {
        let stopped = stopped.map_or_default(|code| stopped::places(&resolved.entries, code));
        resolved.entries_left(accounted, reads, (told, &stopped), &mut issues);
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

    /// Returns the place of each entry whose resource is a party of the record: one that an
    /// element the run read refers to, and the person of such a [`ROLE`].
    fn parties(&self, reads: &[Location]) -> BTreeSet<usize> {
        let mut found = BTreeSet::new();
        for (holder, entry) in self.entries.iter().enumerate() {
            let Some(resource) = entry.resource else {
                continue;
            };
            let named = name_of(resource);
            let read = read_of(reads, named.as_deref());
            let Some(kind) = entry.resource_type().filter(|_| !read.is_empty()) else {
                continue;
            };
            let mut left: Vec<(String, &Value, Option<&'static TypeSchema>)> = Vec::new();
            let held = SCHEMAS.type_named(kind);
            for (key, member) in resource {
                let (name, inner) = element_of(held, key);
                left.push((format!("{kind}.{name}"), member, inner));
            }
            while let Some((path, value, held)) = left.pop() {
                match value {
                    Value::Object(members) => {
                        if read.iter().any(|reached| within(&path, reached)) {
                            self.party(holder, members, &mut found);
                        }
                        for (key, member) in members {
                            let (name, inner) = element_of(held, key);
                            left.push((format!("{path}.{name}"), member, inner));
                        }
                    }
                    Value::Array(items) => {
                        for (index, item) in items.iter().enumerate() {
                            left.push((format!("{path}[{index}]"), item, held));
                        }
                    }
                    Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
                }
            }
        }
        found
    }

    /// Adds to `found` the entry of the party `reference` names, and of the person of a [`ROLE`].
    fn party(&self, holder: usize, reference: &Object, found: &mut BTreeSet<usize>) {
        // NOTE: a reference that names no single entry names no party of the document.
        let Ok(Target::Entry(index)) = reference::resolve_in(&self.entries, holder, reference)
        else {
            return;
        };
        let kind = self
            .entries
            .get(index)
            .and_then(reference::Entry::resource_type);
        if !kind.is_some_and(|kind| PARTIES.contains(&kind)) || !found.insert(index) {
            return;
        }
        let person = self
            .resource(index)
            .filter(|_| kind == Some(ROLE))
            .and_then(|role| role.get("practitioner")?.as_object());
        if let Some(person) = person {
            self.party(index, person, found);
        }
    }

    /// Appends one issue per entry the run did not carry whole: at its place when it read nothing
    /// of its resource, or else with each element it did not read.
    ///
    /// An entry `told` names, and one of a type `accounted` names elements of that the run read,
    /// is declared already. A medicine at a place of `stopped` is called one that was stopped.
    fn entries_left(
        &self,
        accounted: &[&str],
        reads: &[Location],
        (told, stopped): (&[String], &BTreeSet<usize>),
        issues: &mut Vec<OperationOutcomeIssue>,
    ) {
        let parties = self.parties(reads);
        for (index, entry) in self.entries.iter().enumerate() {
            let place = at_entry(index);
            let Some((resource, kind)) = entry.resource.zip(entry.resource_type()) else {
                continue;
            };
            if APART.contains(&kind) || told.contains(&place) {
                continue;
            }
            let is_party = parties.contains(&index);
            if !is_party && !self.is_read(index) {
                let called = if stopped.contains(&index) {
                    STOPPED
                } else {
                    called(kind)
                };
                let text = format!(
                    "{called}: the {kind} of this entry is carried into no structured element of the \
                     composition; the composition's original content keeps it"
                );
                let mut declared = issue(WARNING, INCOMPLETE, &text);
                declared.expression = vec![primitives::String::from(place)];
                issues.push(declared);
                continue;
            }
            let is_listed = accounted
                .iter()
                .filter_map(|path| path.split_once('.'))
                .any(|(root, _)| root == kind);
            if is_listed {
                continue;
            }
            let named = name_of(resource);
            let read = read_of(reads, named.as_deref());
            let mut left = Vec::new();
            for (key, member) in resource {
                let (name, held) = element_of(SCHEMAS.type_named(kind), key);
                if is_party && OF_A_PARTY.contains(&name) {
                    beside_the_name(resource, (kind, name), member, &mut left);
                } else if !UNSAID.contains(&name) {
                    report(&format!("{kind}.{name}"), member, held, &read, &mut left);
                }
            }
            left.retain(|one| !is_the_function(one, resource));
            if left.is_empty() {
                continue;
            }
            let text = format!(
                "{}: these elements of the {kind} are carried into no structured element of the \
                 composition; the composition's original content keeps them",
                called(kind)
            );
            let mut declared = issue(WARNING, INCOMPLETE, &text);
            declared.expression = left.into_iter().flat_map(|one| one.expression).collect();
            declared.diagnostics = Some(primitives::String::from(place));
            issues.push(declared);
        }
    }
}

/// Appends what the record does not hold of `held`, the element `name` of `resource`, a party of
/// the type `kind` that it keeps by one name and an identifier: each other name, and the use and the
/// period of one it keeps.
fn beside_the_name(
    resource: &Object,
    (kind, name): (&str, &str),
    held: &Value,
    left: &mut Vec<OperationOutcomeIssue>,
) {
    let kept = member::name_of(&Value::Object(resource.clone()));
    let mut is_kept = false;
    for (place, one) in held.as_array().unwrap_or_default().iter().enumerate() {
        let at = format!("{kind}.{name}[{place}]");
        let paths = if ["name", "deviceName"].contains(&name) {
            let mut alone = Object::new();
            alone.insert(String::from(name), Value::Array(vec![one.clone()]));
            let is_this = !is_kept && member::name_of(&Value::Object(alone)) == kept;
            is_kept |= is_this;
            if is_this { used(one, &at) } else { vec![at] }
        } else {
            used(one, &at)
        };
        for path in paths {
            let mut declared = issue(WARNING, INCOMPLETE, NOT_CARRIED);
            declared.expression = vec![primitives::String::from(path)];
            left.push(declared);
        }
    }
}

/// Returns the path of the use and of the period that `held`, a name or an identifier at `at`, has.
fn used(held: &Value, at: &str) -> Vec<String> {
    (["use", "period"].iter())
        .filter(|member| held.get(member).is_some())
        .map(|member| format!("{at}.{member}"))
        .collect()
}

/// Whether `left` is about the one role of a doctor of the stay `resource` whom the record holds:
/// the function of the participation says it.
fn is_the_function(left: &OperationOutcomeIssue, resource: &Object) -> bool {
    let path = left
        .expression
        .first()
        .and_then(|path| path.value.as_deref());
    let types = path
        .and_then(|path| path.strip_prefix("Encounter.participant["))
        .and_then(|rest| rest.strip_suffix("].type")?.parse::<usize>().ok())
        .and_then(|place| {
            let doctor = resource.get("participant")?.as_array()?.get(place)?;
            doctor.get("type")?.as_array()
        });
    types.is_some_and(|types| types.len() == 1)
}

/// Returns the FHIRPath of the entry at `index` of the Bundle.
fn at_entry(index: usize) -> String {
    format!("{ENTRY}[{index}]")
}

/// Returns the paths of `reads` in the resource `named`, its type and id.
fn read_of<'d>(reads: &'d [Location], named: Option<&str>) -> Vec<&'d str> {
    reads
        .iter()
        .filter(|location| location.resource() == named)
        .filter_map(Location::fhir)
        .collect()
}

/// Returns what a clinician calls a resource of the type `kind`, or the type itself.
fn called(kind: &str) -> &str {
    match kind {
        "AllergyIntolerance" => "an allergy or intolerance",
        "CarePlan" => "a care plan",
        "Condition" => "a diagnosis or problem",
        "Device" => "a device",
        "DeviceUseStatement" => "a device or implant the patient has",
        "DiagnosticReport" => "a report of results",
        "Encounter" => "a visit or stay",
        "FamilyMemberHistory" => "an illness in the family",
        "Flag" => "an alert",
        "Immunization" => "a vaccination",
        "Location" => "a ward or place",
        "Medication" => "a medicine",
        "MedicationAdministration" => "a medicine that was given",
        "MedicationDispense" => "a medicine that was dispensed",
        "MedicationRequest" => "a medicine that was prescribed",
        "MedicationStatement" => "a medicine the patient takes or took",
        "Observation" => "a result or observation",
        "Organization" => "a hospital, department or other organisation",
        "Practitioner" => "a doctor or other professional",
        ROLE => "a professional in a role",
        "Procedure" => "an operation or procedure",
        "Provenance" => "a statement of who made the document",
        "ServiceRequest" => "an order",
        "Specimen" => "a specimen",
        other => other,
    }
}

/// Returns the issue that says once that a received document's statements about its patient are
/// not taken into the composition, naming each element the `Patient` holds and no value.
///
/// A contact person and `multipleBirth[x]` are named like every other element. There is none for
/// a Bundle that is no document, or whose patient the run read.
// NOTE: openEHR RM 1.1.0, Common IM, §Referring to Demographic Entities: a composition is about the
// subject of its EHR, whose identity a demographic service holds.
pub(super) fn of_the_patient(
    document: &Value,
    reads: &[Location],
) -> Option<OperationOutcomeIssue> {
    if document.get("type").and_then(Value::as_str) != Some("document") {
        return None;
    }
    let resolved = Resolved::new(document, reads);
    let (index, patient) = resolved
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.resource_type() == Some("Patient"))
        .find_map(|(index, entry)| Some((index, entry.resource?)))?;
    if resolved.is_read(index) {
        return None;
    }
    let held = SCHEMAS.type_named("Patient");
    let stated: BTreeSet<&str> = patient
        .keys()
        .map(|key| element_of(held, key).0)
        .filter(|name| !UNSAID.contains(name))
        .collect();
    if stated.is_empty() {
        return None;
    }
    let mut declared = issue(INFORMATION, INFORMATIONAL, OF_THE_PATIENT);
    declared.expression = stated
        .into_iter()
        .map(|name| primitives::String::from(format!("Patient.{name}")))
        .collect();
    declared.diagnostics = Some(primitives::String::from(at_entry(index)));
    Some(declared)
}

/// Returns the type and the id of `resource`, as a read names it.
fn name_of(resource: &Object) -> Option<String> {
    let text = |name: &str| resource.get(name).and_then(Value::as_str);
    Some(format!("{}/{}", text("resourceType")?, text("id")?))
}

/// Appends one issue per section of `held`, the sections at `path` of the `Composition` of the
/// entry at `holder`, of which the run read no entry, in it or in a section inside it.
///
/// Of a section it did carry, each inner one is looked at by itself, and a narrative that says
/// more than the entries is declared.
fn sections(
    resolved: &Resolved<'_>,
    (holder, path): (usize, &str),
    held: &[Value],
    read: &[&str],
    issues: &mut Vec<OperationOutcomeIssue>,
) {
    for (index, section) in held.iter().enumerate() {
        let at = format!("{path}[{index}]");
        if !is_carried(resolved, holder, section) {
            let mut declared = issue(WARNING, INCOMPLETE, NOT_CARRIED);
            declared.expression = vec![primitives::String::from(at)];
            issues.push(declared);
            continue;
        }
        // NOTE: R4 NarrativeStatus: an `additional` narrative "may contain additional information not
        // found in the structured data", and that of `extensions` holds what stands in extensions.
        let says_more = section
            .get("text")
            .and_then(|text| text.get("status")?.as_str())
            .is_some_and(|status| ["additional", "extensions"].contains(&status));
        let text = format!("{at}.text");
        if says_more
            && !read
                .iter()
                .any(|one| within(one, &text) || within(&text, one))
        {
            let mut declared = issue(WARNING, INCOMPLETE, NOT_CARRIED);
            declared.expression = vec![primitives::String::from(text)];
            issues.push(declared);
        }
        let inner = section.get("section").and_then(Value::as_array);
        let place = format!("{at}.section");
        let inner = inner.unwrap_or_default();
        sections(resolved, (holder, &place), inner, read, issues);
    }
}

/// Whether the run read an entry of `section`, or of a section inside it.
fn is_carried(resolved: &Resolved<'_>, holder: usize, section: &Value) -> bool {
    let list = |name: &str| {
        let held = section.get(name).and_then(Value::as_array);
        held.unwrap_or_default().iter()
    };
    list("entry").any(|entry| resolved.reaches_read(holder, entry))
        || list("section").any(|inner| is_carried(resolved, holder, inner))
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
