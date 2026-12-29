// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What of a received Bundle a run into openEHR carried into no structured element (feature
//! `openehr`).
//!
//! FHIRconnect 1.0.0 is silent on an input element no mapping names, so a run that leaves one out
//! reports nothing; the engine lists instead every element a mapping read
//! (`fhirconnect::engine::outcome::Outcome::reads`). [`not_carried`] walks every member of every
//! resource, contained ones included, and names each that no read reached, whatever its type. No
//! list of elements decides what is named: the lists here only give a type its words
//! ([`called`]), and name the few members that are accounted for by something else ([`ITSELF`],
//! [`OF_A_PARTY`]). The element stays in the composition's `FEEDER_AUDIT.original_content`. No
//! specification governs this: our own design.
//!
//! A resource the run read nothing of is named whole, at its entry, and so is a section none of
//! whose entries it read. An element is named at the shallowest path below which no read lies.

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::operation_outcome::OperationOutcomeIssue;
use fhir_types::r4::primitives;
use fhir_types::r4::schema::SCHEMAS;
use fhir_types::schema::TypeSchema;
use fhirconnect::engine::member;
use fhirconnect::engine::outcome::Location;
use fhirconnect::operations::issues::INFORMATION;
use fhirconnect::operations::issues::WARNING;
use fhirconnect::operations::issues::issue;

use crate::receive::listed;
use crate::receive::listed::Listed;
use crate::receive::reference::Entry;
use crate::receive::reference::Target;
use crate::receive::resolved::PARTIES;
use crate::receive::resolved::Resolved;
use crate::receive::resolved::contained;
use crate::receive::resolved::element_of;
use crate::receive::resolved::within;
use crate::receive::telling::Original;

/// The `IssueType` code of an element the composition does not carry
/// (<https://hl7.org/fhir/R4/valueset-issue-type.html>), the code the engine
/// gives its own losses.
const INCOMPLETE: &str = "incomplete";

/// The sentence every issue about an element carries.
const NOT_CARRIED: &str = "the element is carried into no structured element of the composition";

/// What the answer adds for a document that is about another one.
const OF_ANOTHER_DOCUMENT: &str = "the document replaces or belongs to another one and the record \
                                   does not say so: look for the earlier one and take it back when \
                                   this one replaces it";

/// What the answer says of the patient a document states.
const OF_THE_PATIENT: &str = "the record is about the patient of its EHR, so what the document \
                              states of the patient is taken into no element of the composition \
                              and does not change the patient index";

/// The extension that says why an element has no value.
const ABSENT: &str = "http://hl7.org/fhir/StructureDefinition/data-absent-reason";

/// The `IssueType` code of what is told and is no loss of the record.
const INFORMATIONAL: &str = "informational";

/// The path of what a document says of another one.
pub(super) const RELATES_TO: &str = "Composition.relatesTo";

/// What the record holds of a party, or the engine names itself when the record does not.
const OF_A_PARTY: [&str; 6] = [
    "code",
    "deviceName",
    "identifier",
    "name",
    "organization",
    "practitioner",
];

/// The members that say which resource it is, and nothing of its content.
// NOTE: R4 resource.html: `id` is the logical id and `meta` is "maintained by the infrastructure";
// the engine names a security label that restricts, the one member of `meta` a reader acts on.
const ITSELF: [&str; 3] = ["id", "meta", "resourceType"];

/// What is read first of all that is not in the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Order {
    /// That the document replaces another one.
    Document,
    /// The allergies, the medicines and the implants that are not stored at all.
    Treatment,
    /// An element of one that is stored.
    OfTreatment,
    /// The rest of the care.
    Care,
    /// The persons, the organisations and the papers.
    Administration,
}

/// Something of a received Bundle the composition carries into no structured element.
#[derive(Debug, Clone)]
pub(super) struct NotCarried {
    /// The place of the entry that holds it, `None` for a member of the Bundle itself.
    pub(super) entry: Option<usize>,
    /// Its FHIRPath: `Bundle.entry[7]` for a whole entry, or `Condition.severity`.
    pub(super) path: String,
    /// What the answer says of it, with no value of the document.
    text: String,
    /// What the answer adds behind the place where the sender finds it.
    more: Option<String>,
    order: Order,
}

impl NotCarried {
    /// Returns the issue that names it to the sender. The `diagnostics` of one about an element
    /// name the entry that holds it.
    pub(super) fn issue(&self, original: Original) -> OperationOutcomeIssue {
        let mut text = format!("{}; {}", self.text, original.words());
        if let Some(more) = &self.more {
            text.push_str("; ");
            text.push_str(more);
        }
        let mut declared = issue(WARNING, INCOMPLETE, &text);
        declared.expression = vec![primitives::String::from(self.path.as_str())];
        declared.diagnostics = (self.entry.map(at_entry))
            .filter(|place| *place != self.path)
            .map(primitives::String::from);
        declared
    }

    /// Returns the element at `path` that a mapping stored and another value took the place of.
    pub(super) fn displaced(path: &str) -> Self {
        Self {
            entry: None,
            path: path.to_owned(),
            text: String::from("another value of the document took the place of the element"),
            more: None,
            order: Order::Care,
        }
    }

    /// Whether it is an allergy, a medicine or an implant that is not stored at all.
    pub(super) fn is_treatment(&self) -> bool {
        self.order == Order::Treatment
    }

    /// Whether it is an element of an allergy, a medicine or an implant that is stored.
    pub(super) fn is_of_treatment(&self) -> bool {
        self.order == Order::OfTreatment
    }
}

/// Returns everything of the Bundle `document` that `reads` did not reach and nothing else
/// accounts for, what a doctor has to know first at the front.
///
/// An entry at a place `told` names was declared before.
pub(super) fn not_carried(
    document: &Value,
    reads: &[Location],
    told: &[String],
) -> Vec<NotCarried> {
    let Some(bundle) = document.as_object() else {
        return Vec::new();
    };
    let resolved = Resolved::new(document, reads);
    let listed = listed::listed(&resolved.entries);
    let mut found = Vec::new();
    for name in (bundle.keys().map(|key| element_of(None, key).0))
        .filter(|name| !ITSELF.contains(name) && !["type", "entry"].contains(name))
    {
        found.push(NotCarried {
            entry: None,
            path: format!("Bundle.{name}"),
            text: String::from(NOT_CARRIED),
            more: None,
            order: Order::Administration,
        });
    }
    for (index, entry) in resolved.entries.iter().enumerate() {
        if !told.contains(&at_entry(index)) {
            resolved.left_of(index, entry, &listed, &mut found);
        }
    }
    found.sort_by_key(|one| one.order);
    found
}

/// A party of the record.
#[derive(Clone, Copy)]
struct Party<'a> {
    /// The words of the reference that name it there, `None` for the name of its resource.
    shown: Option<&'a str>,
}

impl Resolved<'_> {
    /// Returns the party at `place`, an entry and the place of a resource it contains.
    fn party_at(&self, place: (usize, Option<usize>)) -> Party<'_> {
        Party {
            shown: self.shown.get(&place).copied(),
        }
    }

    /// Appends what the record does not hold of `entry`, the one at `index`: the whole of it when
    /// the run read nothing of its resource, or else each element it did not read.
    fn left_of(
        &self,
        index: usize,
        entry: &Entry<'_>,
        listed: &Listed,
        found: &mut Vec<NotCarried>,
    ) {
        let Some((resource, kind)) = entry.resource.zip(entry.resource_type()) else {
            found.push(NotCarried {
                entry: Some(index),
                path: at_entry(index),
                text: String::from("the entry holds no resource, so nothing of it is stored"),
                more: None,
                order: Order::Administration,
            });
            return;
        };
        // What a document states of its patient is told apart (`of_the_patient`).
        if kind == "Patient" {
            return;
        }
        let is_party = self.parties.contains(&index);
        let order = order_of(kind, is_party || self.is_a_tool(index));
        if !is_party && kind != "Composition" && self.read_in(index).is_empty() {
            let sections = listed.get(&index).map_or(&[][..], Vec::as_slice);
            found.push(NotCarried {
                entry: Some(index),
                path: at_entry(index),
                text: format!(
                    "{}: the {kind} of this entry is carried into no structured element of the \
                     composition",
                    called(kind)
                ),
                more: listed::to_the_sender(sections, resource),
                order,
            });
            return;
        }
        let mut left = Vec::new();
        self.elements(
            (index, resource, kind),
            self.read_in(index),
            is_party.then(|| self.party_at((index, None))),
            &mut left,
        );
        for (place, held) in contained(resource).enumerate() {
            let at = format!("{kind}.contained[{place}]");
            let read = self.contained.get(&(index, place));
            let is_party = self.contained_parties.contains(&(index, place));
            let inner = held.get("resourceType").and_then(Value::as_str);
            let Some(inner) = inner.filter(|_| read.is_some() || is_party) else {
                left.push(at);
                continue;
            };
            let read = read.map_or(&[][..], Vec::as_slice);
            let mut inside = Vec::new();
            let party = is_party.then(|| self.party_at((index, Some(place))));
            self.elements((index, held, inner), read, party, &mut inside);
            left.extend(
                (inside.iter())
                    .map(|path| format!("{at}{}", path.strip_prefix(inner).unwrap_or_default())),
            );
        }
        for path in left {
            let is_of_another = path.starts_with(RELATES_TO);
            found.push(NotCarried {
                entry: Some(index),
                text: String::from(NOT_CARRIED),
                more: is_of_another.then(|| String::from(OF_ANOTHER_DOCUMENT)),
                order: match order {
                    _ if is_of_another => Order::Document,
                    // What a section tells is care, and the rest of the document its papers.
                    _ if path.starts_with("Composition.section[") => Order::Care,
                    // An order whose medicine is not stored leaves the medicine out of the record.
                    Order::Treatment if path == format!("{kind}.medication") => Order::Treatment,
                    Order::Treatment => Order::OfTreatment,
                    order => order,
                },
                path,
            });
        }
    }

    /// Appends the path of each element of `resource`, of the type `kind` and held by the entry at
    /// `holder`, that `read` leaves unreached and nothing else accounts for.
    ///
    /// `party` is there for a party of the record, with the words that name it there when they
    /// are of the reference to it.
    fn elements(
        &self,
        (holder, resource, kind): (usize, &Object, &str),
        read: &[&str],
        party: Option<Party<'_>>,
        left: &mut Vec<String>,
    ) {
        let held = SCHEMAS.type_named(kind);
        let mut own = Vec::new();
        for (key, member) in resource {
            let (name, inner) = element_of(held, key);
            let path = format!("{kind}.{name}");
            match name {
                _ if ITSELF.contains(&name) || name == "contained" => {}
                "section" if kind == "Composition" => {
                    let sections = member.as_array().unwrap_or_default();
                    self.sections((holder, &path), sections, read, &mut own);
                }
                "text"
                    if member
                        .as_object()
                        .is_some_and(|text| text.contains_key("div")) =>
                {
                    narrative(member, path, read, &mut own);
                }
                "subject" | "patient" if self.is_of_the_patient(holder, member) => {}
                "effective"
                    if kind == "Observation" && self.is_the_time_of_a_report(key, member) => {}
                // The stay of the document, which the context of the composition is about.
                "encounter" | "context" if self.reaches_read(holder, member) => {}
                _ if party.is_some() && OF_A_PARTY.contains(&name) => {
                    let shown = party.and_then(|party| party.shown);
                    beside_the_name((resource, shown), (kind, name), member, &mut own);
                }
                _ => report(&path, member, inner, read, &mut own),
            }
        }
        // A primitive and its extensions are two members of one element.
        for path in own {
            if !left.contains(&path) && !is_the_function(&path, resource) {
                left.push(path);
            }
        }
    }

    /// Whether the Device at `index` made something of the document, such as its author, one who
    /// attests it, the scanner of a study or the analyser of a result, and is no implant of the
    /// patient.
    fn is_a_tool(&self, index: usize) -> bool {
        self.entries.iter().enumerate().any(|(holder, entry)| {
            let Some(resource) = entry.resource else {
                return false;
            };
            let makers: &[&[&str]] = match entry.resource_type() {
                Some("Observation") => &[&["performer"], &["device"]],
                Some("Provenance") => &[&["agent", "who"]],
                Some("ImagingStudy") => &[&["series", "performer", "actor"]],
                Some("Procedure") => &[&["performer", "actor"]],
                _ => &[
                    &["author"],
                    &["custodian"],
                    &["performer"],
                    &["attester", "party"],
                ],
            };
            let mut named = Vec::new();
            for steps in makers {
                if let Some((first, rest)) = steps.split_first()
                    && let Some(held) = resource.get(*first)
                {
                    held_at(held, rest, &mut named);
                }
            }
            (named.into_iter()).any(
                |held| matches!(self.target(holder, held), Some(Target::Entry(at)) if at == index),
            )
        })
    }

    /// Whether `time`, the member `key` of a result, is the time of a report the run read, which
    /// the event of the report holds for each of its results.
    fn is_the_time_of_a_report(&self, key: &str, time: &Value) -> bool {
        self.entries.iter().enumerate().any(|(index, entry)| {
            entry.resource_type() == Some("DiagnosticReport")
                && (entry.resource).is_some_and(|report| report.get(key) == Some(time))
                && self.read_in(index).contains(&"DiagnosticReport.effective")
        })
    }

    /// Whether `value`, the subject of the resource of the entry at `holder`, is the patient of
    /// the record. One about something else, such as a donor or a device, is not.
    fn is_of_the_patient(&self, holder: usize, value: &Value) -> bool {
        let kind = match self.target(holder, value) {
            Some(Target::Entry(index)) => self.entries.get(index).and_then(Entry::resource_type),
            Some(Target::Contained { .. }) => return false,
            None => {
                let literal = value.get("reference").and_then(Value::as_str);
                let named = literal.and_then(|literal| literal.rsplit('/').nth(1));
                // NOTE: a document refuses a reference that could name another patient, so one that
                // resolves to nothing and names no type is the patient of the call.
                value.get("type").and_then(Value::as_str).or(named)
            }
        };
        kind.is_none_or(|kind| kind == "Patient")
    }

    /// Appends the path of each section of `held`, the sections at `path` of the document of the
    /// entry at `holder`, of which the run read no entry, in it or in a section inside it.
    ///
    /// Of a section it did carry, each inner one is looked at by itself, and each other member
    /// that was not read is named. Its entries are named at their own place.
    fn sections(
        &self,
        (holder, path): (usize, &str),
        held: &[Value],
        read: &[&str],
        left: &mut Vec<String>,
    ) {
        for (index, section) in held.iter().enumerate() {
            let at = format!("{path}[{index}]");
            let Some(members) = section
                .as_object()
                .filter(|_| self.is_carried(holder, section))
            else {
                left.push(at);
                continue;
            };
            for (key, member) in members {
                let inner = format!("{at}.{key}");
                match key.as_str() {
                    "entry" => {}
                    "section" => {
                        let sections = member.as_array().unwrap_or_default();
                        self.sections((holder, &inner), sections, read, left);
                    }
                    "text" => narrative(member, inner, read, left),
                    _ => report(
                        &format!("{at}.{}", element_of(None, key).0),
                        member,
                        None,
                        read,
                        left,
                    ),
                }
            }
        }
    }

    /// Whether the run read an entry of `section`, or of a section inside it.
    fn is_carried(&self, holder: usize, section: &Value) -> bool {
        let list = |name: &str| {
            let held = section.get(name).and_then(Value::as_array);
            held.unwrap_or_default().iter()
        };
        list("entry").any(|entry| self.reaches_read(holder, entry))
            || list("section").any(|inner| self.is_carried(holder, inner))
    }
}

/// Appends each value `steps` lead to from `held`, through every entry of a list.
fn held_at<'v>(held: &'v Value, steps: &[&str], found: &mut Vec<&'v Value>) {
    for one in held.as_array().unwrap_or(core::slice::from_ref(held)) {
        match steps.split_first() {
            None => found.push(one),
            Some((step, rest)) => {
                if let Some(inner) = one.get(step) {
                    held_at(inner, rest, found);
                }
            }
        }
    }
}

/// Appends `path`, the one of the narrative `text`, when it says more than the data and was not
/// read.
// NOTE: R4 NarrativeStatus: an `additional` narrative "may contain additional information not
// found in the structured data", and that of `extensions` holds what stands in extensions.
fn narrative(text: &Value, path: String, read: &[&str], left: &mut Vec<String>) {
    let status = text.get("status").and_then(Value::as_str);
    let says_more = status.is_some_and(|status| ["additional", "extensions"].contains(&status));
    let is_read = (read.iter()).any(|one| within(one, &path) || within(&path, one));
    if says_more && !is_read {
        left.push(path);
    }
}

/// Whether a resource of the type `kind` is an allergy, a medicine or an implant.
pub(super) fn is_treatment(kind: &str) -> bool {
    ["AllergyIntolerance", "Device", "DeviceUseStatement"].contains(&kind)
        || kind.starts_with("Medication")
}

/// Returns when a doctor reads of a resource of the type `kind` that is not stored.
fn order_of(kind: &str, is_party: bool) -> Order {
    match kind {
        "Device" if is_party => Order::Administration,
        _ if is_treatment(kind) => Order::Treatment,
        "Composition" | "Endpoint" | "Location" | "Provenance" => Order::Administration,
        _ if PARTIES.contains(&kind) => Order::Administration,
        _ => Order::Care,
    }
}

/// Appends the path of what the record does not hold of `held`, the element `name` of `resource`, a
/// party of the type `kind` that it keeps by one name and an identifier: each other name, and the
/// use and the period of one it keeps. With `shown` the record has these words as the name.
fn beside_the_name(
    (resource, shown): (&Object, Option<&str>),
    (kind, name): (&str, &str),
    held: &Value,
    left: &mut Vec<String>,
) {
    let kept = member::name_of(&Value::Object(resource.clone()));
    let is_another = shown.is_some_and(|shown| kept.as_deref() != Some(shown));
    if is_another && ["name", "deviceName"].contains(&name) {
        match held {
            Value::Array(names) => {
                left.extend((0..names.len()).map(|place| format!("{kind}.{name}[{place}]")));
            }
            _ => left.push(format!("{kind}.{name}")),
        }
        return;
    }
    let mut is_kept = false;
    for (place, one) in held.as_array().unwrap_or_default().iter().enumerate() {
        let at = format!("{kind}.{name}[{place}]");
        if ["name", "deviceName"].contains(&name) {
            let mut alone = Object::new();
            alone.insert(String::from(name), Value::Array(vec![one.clone()]));
            let is_this = !is_kept && member::name_of(&Value::Object(alone)) == kept;
            is_kept |= is_this;
            if is_this {
                left.extend(used(one, &at));
            } else {
                left.push(at);
            }
        } else {
            left.extend(used(one, &at));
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

/// Whether `path` is the one role of a doctor of the stay `resource` whom the record holds, a code
/// the function of the participation says and nothing beside it.
fn is_the_function(path: &str, resource: &Object) -> bool {
    let types = path
        .strip_prefix("Encounter.participant[")
        .and_then(|rest| rest.strip_suffix("].type[0]")?.parse::<usize>().ok())
        .and_then(|place| {
            let doctor = resource.get("participant")?.as_array()?.get(place)?;
            doctor.get("type")?.as_array()
        });
    types.is_some_and(|types| {
        let [ref one] = *types else {
            return false;
        };
        let codings = one.get("coding").and_then(Value::as_array);
        one.get("text").is_none() && codings.is_some_and(|codings| codings.len() == 1)
    })
}

/// Returns the FHIRPath of the entry at `index` of the Bundle.
fn at_entry(index: usize) -> String {
    format!("Bundle.entry[{index}]")
}

/// Returns what a clinician calls a resource of the type `kind`, or the type itself.
pub(super) fn called(kind: &str) -> &str {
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
        "PractitionerRole" => "a professional in a role",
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
    original: Original,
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
    if !resolved.read_in(index).is_empty() {
        return None;
    }
    let held = SCHEMAS.type_named("Patient");
    let stated: BTreeSet<&str> = patient
        .keys()
        .map(|key| element_of(held, key).0)
        .filter(|name| !ITSELF.contains(name) && *name != "text")
        .collect();
    if stated.is_empty() {
        return None;
    }
    let text = format!("{OF_THE_PATIENT}; {}", original.words());
    let mut declared = issue(INFORMATION, INFORMATIONAL, &text);
    declared.expression = stated
        .into_iter()
        .map(|name| primitives::String::from(format!("Patient.{name}")))
        .collect();
    declared.diagnostics = Some(primitives::String::from(at_entry(index)));
    Some(declared)
}

/// Appends the path of each extension inside `value`, the element at `path` that a mapping read
/// whole: a value of the record has no place for one, so none is carried unless it was read itself.
fn extensions(
    path: &str,
    value: &Value,
    held: Option<&'static TypeSchema>,
    read: &[&str],
    left: &mut Vec<String>,
) {
    match value {
        Value::Object(members) => {
            for (key, member) in members {
                let (name, inner) = element_of(held, key);
                let at = format!("{path}.{name}");
                if !["extension", "modifierExtension"].contains(&name) {
                    extensions(&at, member, inner, read, left);
                    continue;
                }
                for (at, one) in placed(&at, member.as_array().unwrap_or_default()) {
                    let is_read = read.iter().any(|reached| within(reached, &at));
                    // The engine writes this one as the null flavour of the element.
                    let is_absence = one.get("url").and_then(Value::as_str) == Some(ABSENT);
                    if !is_read && !is_absence {
                        left.push(at);
                    }
                }
            }
        }
        Value::Array(items) => {
            for (at, item) in placed(path, items) {
                extensions(&at, item, held, read, left);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Returns each of `items`, the repetitions of the element at `path`, with its own path.
fn placed<'a>(path: &str, items: &'a [Value]) -> impl Iterator<Item = (String, &'a Value)> {
    (items.iter().enumerate()).map(move |(index, item)| (format!("{path}[{index}]"), item))
}

/// Appends the paths of the instance `value` at `path`, of the type `held`,
/// that `read` leaves unreached.
fn report(
    path: &str,
    value: &Value,
    held: Option<&'static TypeSchema>,
    read: &[&str],
    left: &mut Vec<String>,
) {
    if read.iter().any(|reached| within(path, reached)) {
        extensions(path, value, held, read, left);
        return;
    }
    if !read.iter().any(|reached| within(reached, path)) {
        match value {
            Value::Array(items) => {
                left.extend(placed(path, items).map(|(at, _)| at));
            }
            _ => left.push(path.to_owned()),
        }
        return;
    }
    match value {
        Value::Object(members) => {
            for (key, member) in members {
                let (name, inner) = element_of(held, key);
                report(&format!("{path}.{name}"), member, inner, read, left);
            }
        }
        Value::Array(items) => {
            for (at, item) in placed(path, items) {
                report(&at, item, held, read, left);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}
