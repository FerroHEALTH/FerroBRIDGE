// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a resource says that the composition a run built does not hold.
//!
//! FHIR R4 calls an element a modifier when "it cannot be safely ignored",
//! and lets an application that processes it reject "instances that contain
//! values outside those they support" (`conformance-rules.html` §2.1.0.4). A
//! resource whose modifier element reached no value of the composition would
//! be stored under another meaning, so [`missing`] tells it apart from an
//! element that is only left out. What the resource is about weighs the same:
//! what was observed or done, when, and the value. Which of them these are
//! comes from the definitions: `isModifier`, and the `FiveWs` mapping `what` and
//! `done` (`fivews.html`). The check asks what arrived and never why something
//! did not. An element whose value another one took the place of weighs as much,
//! whatever it is: of two doses or two notes that end in one place, the record
//! would hold one and look whole. A mapping may still give such an element back,
//! which [`settled::settled`] tells. No specification governs it: our own
//! design.

mod excluded;
pub mod labels;
pub mod settled;
pub mod told;
pub mod turned;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhir_types::schema::FieldSchema;
use fhir_types::schema::Kind;
use fhir_types::schema::Member;

use crate::engine::absent::DATA_ABSENT_REASON;
use crate::engine::arrival::Arrival;
use crate::engine::kept::excluded::Excluded;
use crate::engine::seam::ReferenceSource;
use crate::resolve::program::Program;
use crate::resolve::program::binding::ResourceType;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;

/// The elements each resource type maps to the `FiveWs` `what` or `done`, by
/// the definitions of R4 4.0.1 (`mapping` of identity `w5`).
///
/// `Condition.abatement[x]` is left out: that an illness has ended is what
/// `clinicalStatus` says, a modifier, and a time in words ("in childhood") must
/// not keep the diagnosis itself out of the record. It weighs only where no
/// `clinicalStatus` says so, which R4 invariant `con-4` asks for.
const ABOUT: [(&str, &[&str]); 16] = [
    ("AllergyIntolerance", &["code"]),
    (
        "BodyStructure",
        &[
            "morphology",
            "location",
            "locationQualifier",
            "image",
            "description",
        ],
    ),
    ("CarePlan", &["description"]),
    ("Condition", &["code"]),
    ("Consent", &[]),
    ("DeviceUseStatement", &["timing[x]"]),
    ("DiagnosticReport", &["code", "effective[x]"]),
    ("Encounter", &["period"]),
    ("Flag", &["code"]),
    ("Immunization", &["vaccineCode", "occurrence[x]"]),
    (
        "MedicationAdministration",
        &["medication[x]", "effective[x]"],
    ),
    ("MedicationStatement", &["medication[x]", "effective[x]"]),
    ("Observation", &["code", "effective[x]"]),
    ("Procedure", &["code", "performed[x]"]),
    ("ServiceRequest", &["code"]),
    ("Specimen", &["type", "receivedTime"]),
];

/// The values of a modifier whose loss leaves the meaning a missing one has, by
/// the type that holds it.
///
/// Four definitions state that meaning: a patient is active, a request is a
/// positive one and a dose is potent. `MedicationRequest.doNotPerform` states
/// it in its `comment`, the others in `meaningWhenMissing`. `use` is a
/// modifier "because applications should not mistake a temporary or old name
/// etc. for a current/permanent one", so a current one is told from no `use`
/// by its label alone.
const AS_MISSING: [(&str, &str, &[&str]); 8] = [
    ("Patient", "active", &["true"]),
    ("MedicationRequest", "doNotPerform", &["false"]),
    ("ServiceRequest", "doNotPerform", &["false"]),
    ("Immunization", "isSubpotent", &["false"]),
    ("HumanName", "use", &["usual", "official"]),
    ("Identifier", "use", &["usual", "official", "secondary"]),
    ("Address", "use", &["home", "work", "billing"]),
    ("ContactPoint", "use", &["home", "work", "mobile"]),
];

/// The members of a resource that say nothing about the patient: what it is,
/// where it came from, its rendering for a reader, and the patient, whom the
/// caller resolves before a run. The security labels in `meta` are judged on
/// their own ([`labels`]).
const APART: [&str; 8] = [
    "resourceType",
    "id",
    "meta",
    "language",
    "text",
    "contained",
    "subject",
    "patient",
];

/// The range a result is read against.
const REFERENCE_RANGE: &str = "referenceRange";

/// The members of a range that say what it is a range of. A range whose limits
/// are kept without one of them reads as another range: that of women as the
/// normal one.
const FOR_WHOM: [&str; 3] = ["type", "appliesTo", "age"];

/// What the loss of an element means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Weight {
    /// The composition says something else than the resource does without it.
    Meaning,
    /// The composition says less than the resource does.
    Detail,
}

/// One element of a resource that the composition does not hold.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Missing {
    weight: Weight,
    path: String,
    code: Option<String>,
    excluded: bool,
}

impl Missing {
    /// Returns what its loss means.
    #[must_use]
    pub const fn weight(&self) -> Weight {
        self.weight
    }

    /// Returns its FHIRPath in the simple subset an `OperationOutcome` takes.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the code it holds when it is a modifier bound to a code, whose
    /// value a sender needs to read the refusal: `refuted`, `stopped`.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// Whether it holds a code the mapping keeps out of the element, since it says
    /// that there is none of what the element names, or that nothing is known.
    #[must_use]
    pub const fn is_excluded(&self) -> bool {
        self.excluded
    }
}

/// Returns each element of `document` that no value of the composition
/// `program` built of it came from, `arrived` naming those one did, and
/// `displaced` those whose value another one took the place of.
///
/// `references` is what the run read a resource through that `document` does not
/// hold: one that says there is none of what it is, or that nothing is known, is no
/// entry either, and is missing at the reference that names it.
///
/// A mapping may still give such an element back, as `final` where the
/// archetype has no status, which [`settled::settled`] tells from a run back out.
#[must_use]
pub fn missing(
    program: &Program,
    (document, references): (&Value, &dyn ReferenceSource),
    (arrived, displaced): (&[Arrival], &[Arrival]),
) -> Vec<Missing> {
    let entered = entered(program);
    let excluded =
        Excluded::of(program, contained(document)).beyond(document, (references, &entered));
    let mut found = Vec::new();
    if let Value::Object(resource) = document {
        let reached: Vec<&str> = arrived.iter().filter_map(Arrival::reference).collect();
        Walk {
            held: paths_of(arrived, None),
            displaced: paths_of(displaced, None),
            reached: &reached,
            excluded: &excluded,
        }
        .resource(resource, None, &mut found);
        for (index, inner) in contained(document).iter().enumerate() {
            let Value::Object(members) = inner else {
                continue;
            };
            let reference = local(inner);
            let held = paths_of(arrived, reference.as_deref());
            let shown = format!("{}.contained[{index}]", program.resource().as_str());
            let known = members
                .get("resourceType")
                .and_then(Value::as_str)
                .is_some_and(|name| entered.iter().any(|kind| kind.as_str() == name));
            // A resource no mapping enters is left out whole, so nothing of it is stored under
            // another meaning.
            if held.is_empty() && !known {
                found.push(Missing {
                    weight: Weight::Detail,
                    path: shown,
                    code: None,
                    excluded: false,
                });
                continue;
            }
            Walk {
                held,
                displaced: paths_of(displaced, reference.as_deref()),
                reached: &reached,
                excluded: &excluded,
            }
            .resource(members, Some(&shown), &mut found);
        }
    }
    labelled(document, found)
}

/// Returns each element of `resource` that no value of the composition `program`
/// built came from, as [`missing`] does, where the run took it through the
/// `literal` reference to it.
#[must_use]
pub fn missing_through(
    program: &Program,
    (literal, resource, references): (&str, &Value, &dyn ReferenceSource),
    (arrived, displaced): (&[Arrival], &[Arrival]),
) -> Vec<Missing> {
    let mut found = Vec::new();
    if let Value::Object(members) = resource {
        let reached: Vec<&str> = arrived.iter().filter_map(Arrival::reference).collect();
        Walk {
            held: paths_of(arrived, Some(literal)),
            displaced: paths_of(displaced, Some(literal)),
            reached: &reached,
            excluded: &Excluded::of(program, contained(resource))
                .beyond(resource, (references, &entered(program))),
        }
        .resource(members, None, &mut found);
    }
    labelled(resource, found)
}

/// Returns `found` with the security labels of `document`, in order.
fn labelled(document: &Value, mut found: Vec<Missing>) -> Vec<Missing> {
    found.extend(labels::of(document).into_iter().map(|label| Missing {
        excluded: false,
        weight: if label.restricts() {
            Weight::Meaning
        } else {
            Weight::Detail
        },
        path: String::from(label.path()),
        code: None,
    }));
    found.sort_unstable();
    found.dedup();
    found
}

/// Returns the type of each resource `program` reads through a reference.
#[must_use]
pub fn entered(program: &Program) -> Vec<&ResourceType> {
    let mut entered = Vec::new();
    enters(program.mappings(), &mut entered);
    entered
}

/// Returns the path of each of `arrivals` in the resource the run reached
/// through `reference`.
fn paths_of<'a>(arrivals: &'a [Arrival], reference: Option<&str>) -> Vec<&'a str> {
    arrivals
        .iter()
        .filter(|arrival| arrival.reference() == reference)
        .filter_map(|arrival| arrival.location().fhir())
        .collect()
}

/// Returns the resources `document` contains.
fn contained(document: &Value) -> &[Value] {
    document
        .get("contained")
        .and_then(Value::as_array)
        .unwrap_or_default()
}

/// Returns the literal reference to the contained resource `resource`.
fn local(resource: &Value) -> Option<String> {
    Some(format!("#{}", resource.get("id")?.as_str()?))
}

/// Collects the types of the resources a `reference` mapping of `mappings`
/// enters.
fn enters<'a>(mappings: &'a [Mapping], found: &mut Vec<&'a ResourceType>) {
    for mapping in mappings {
        enters(mapping.followed_by(), found);
        match mapping.method() {
            Method::Slot { mappings, .. } | Method::SlotContext { mappings, .. } => {
                enters(mappings, found);
            }
            Method::Reference { resource, mappings } => {
                found.push(resource);
                enters(mappings, found);
            }
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => {}
        }
    }
}

/// Whether `outer` is `path` or an element above it.
pub(super) fn covers(outer: &str, path: &str) -> bool {
    path.strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
}

/// One resource held against what the composition holds of it.
struct Walk<'a> {
    /// The paths of the elements it holds.
    held: Vec<&'a str>,
    /// The paths of the elements whose value another one took the place of.
    displaced: Vec<&'a str>,
    /// The literal references whose resources it holds something of.
    reached: &'a [&'a str],
    /// What the mappings keep out of the elements they take.
    excluded: &'a Excluded<'a>,
}

impl Walk<'_> {
    /// Collects what is missing of `resource`, naming each element below
    /// `shown` when the resource is contained in another.
    fn resource(&self, resource: &Object, shown: Option<&str>, found: &mut Vec<Missing>) {
        let Some(name) = resource.get("resourceType").and_then(Value::as_str) else {
            return;
        };
        let start = found.len();
        self.members(resource, name, name, found);
        if let Some(shown) = shown {
            for missing in found.iter_mut().skip(start) {
                if let Some(rest) = missing.path.strip_prefix(name) {
                    missing.path = format!("{shown}{rest}");
                }
            }
        }
    }

    /// Collects what is missing of the object `members` of the type `name` at
    /// `path`.
    fn members(&self, members: &Object, name: &str, path: &str, found: &mut Vec<Missing>) {
        let Some(schema) = SCHEMAS.type_named(name) else {
            return;
        };
        let top = path == name;
        let states = |name: &str| members.iter().any(|(key, _)| key.starts_with(name));
        // One element stands for another: a request that names no time to act is dated by its
        // making, and an illness with no status has ended when an abatement says so.
        let alone = |key: &str| {
            key == "authoredOn" && !states("occurrence")
                || key.starts_with("abatement") && !states("clinicalStatus")
        };
        for (key, value) in members {
            if top && APART.contains(&key.as_str()) {
                continue;
            }
            let Some(member) = schema.member(key) else {
                continue;
            };
            let below = format!("{path}.{}", member.field.name);
            if member.sibling {
                if member.field.is_modifier
                    && members.get(member.field.name).is_none()
                    && says_more(value, member.field)
                {
                    self.modifier_beside(below, found);
                }
                continue;
            }
            let items: Vec<(&Value, String)> = match value {
                Value::Array(items) => items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| (item, format!("{below}[{index}]")))
                    .collect(),
                other => vec![(other, below)],
            };
            for (item, at) in items {
                let start = found.len();
                self.element(item, (name, &member), &at, found);
                if top && alone(key) {
                    for missing in found.iter_mut().skip(start) {
                        missing.weight = Weight::Meaning;
                    }
                }
            }
        }
    }

    /// Collects the modifier element at `path`, which has no code and says in an
    /// extension what it is, when nothing of it is held: without it the
    /// resource reads as one that names no value there.
    fn modifier_beside(&self, path: String, found: &mut Vec<Missing>) {
        if !self.held.iter().any(|held| covers(&path, held)) {
            found.push(Missing {
                weight: Weight::Meaning,
                path,
                code: None,
                excluded: false,
            });
        }
    }

    /// Collects what is missing of one element `member` of the type `owner`.
    fn element(
        &self,
        value: &Value,
        (owner, member): (&str, &Member),
        path: &str,
        found: &mut Vec<Missing>,
    ) {
        if self.excluded.is_elsewhere(value) {
            found.push(Missing {
                weight: Weight::Meaning,
                path: path.to_owned(),
                code: None,
                excluded: true,
            });
            return;
        }
        let arrived = |path: &str| self.held.iter().any(|held| covers(held, path));
        let followed = value
            .get("reference")
            .and_then(Value::as_str)
            .is_some_and(|literal| self.reached.contains(&literal));
        if arrived(path) || followed {
            return;
        }
        let mut leaves = Vec::new();
        primitives(value, member.kind, path, &mut leaves);
        if leaves.iter().all(|leaf| arrived(leaf)) {
            return;
        }
        let reached = self.held.iter().any(|held| covers(path, held));
        let excluded = self.excluded.holds(value);
        if (weighs(member, path) || limits_substitution(value, path) || excluded)
            && !as_missing(owner, member, value)
            && (!reached || half_a_quantity(value, member.kind, path, &arrived))
        {
            found.push(Missing {
                weight: Weight::Meaning,
                path: path.to_owned(),
                code: member.field.is_modifier.then(|| code_of(value)).flatten(),
                excluded,
            });
            return;
        }
        // An identifier left out whole says nothing by its `use`.
        let whole = matches!(member.kind, Kind::Complex("Identifier")) && !reached;
        if let Kind::Complex(name) = member.kind
            && !whole
        {
            if let Value::Object(members) = value {
                let start = found.len();
                self.members(members, name, path, found);
                if reached && member.field.name == REFERENCE_RANGE {
                    for missing in found.iter_mut().skip(start) {
                        if FOR_WHOM
                            .iter()
                            .any(|name| covers(&format!("{path}.{name}"), &missing.path))
                        {
                            missing.weight = Weight::Meaning;
                        }
                    }
                }
            }
            return;
        }
        // A row may take a part of it, such as `identifier.value`, so a part counts as well.
        let displaced = self
            .displaced
            .iter()
            .any(|gone| covers(gone, path) || covers(path, gone));
        found.push(Missing {
            weight: if displaced {
                Weight::Meaning
            } else {
                Weight::Detail
            },
            path: path.to_owned(),
            code: None,
            excluded: false,
        });
    }
}

/// Whether a quantity at `path` lost its number, or both its unit and the code
/// of it: the number alone is another value.
fn half_a_quantity(value: &Value, kind: Kind, path: &str, arrived: &dyn Fn(&str) -> bool) -> bool {
    if !matches!(kind, Kind::Complex("Quantity")) {
        return false;
    }
    let lost = |name: &str| value.get(name).is_some() && !arrived(&format!("{path}.{name}"));
    let unit = ["unit", "code"].map(|name| value.get(name).is_some());
    let units = ["unit", "code"].map(lost);
    lost("value") || lost("comparator") || (unit.contains(&true) && units == unit)
}

/// Whether `value` of the element `member` of the type `owner` says what a
/// missing one says.
fn as_missing(owner: &str, member: &Member, value: &Value) -> bool {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Bool(truth) => truth.to_string(),
        _ => return false,
    };
    AS_MISSING.iter().any(|(kind, element, values)| {
        *kind == owner && *element == member.field.name && values.contains(&text.as_str())
    })
}

/// Whether the extensions of `sibling`, the primitive `field` without its
/// value, say more than leaving it out does.
///
/// A reason why the value is absent says no more of an optional element. R4
/// has a required one stated, so its sender says that nobody knows it.
fn says_more(sibling: &Value, field: &FieldSchema) -> bool {
    sibling
        .get("extension")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|extension| {
            field.min > 0
                || extension.get("url").and_then(Value::as_str) != Some(DATA_ABSENT_REASON)
        })
}

/// Whether the loss of the element `member` at `path` changes what the
/// resource says.
fn weighs(member: &Member, path: &str) -> bool {
    if member.field.is_modifier || member.field.name == "modifierExtension" {
        return true;
    }
    let mut steps = path.split('.');
    let (Some(resource), Some(_), nested) = (steps.next(), steps.next(), steps.next()) else {
        return false;
    };
    let name = element_name(member);
    if name == "value[x]" {
        return resource == "Observation";
    }
    if resource == "Consent" {
        // NOTE: no specification governs this: our own design; `FiveWs` maps no element of `Consent`
        // to `what`, and a kind (`dnr`) or a rule that is lost makes it another consent.
        return covers("Consent.provision", path) && name != "display"
            || nested.is_none() && name == "category";
    }
    nested.is_none()
        && ABOUT
            .iter()
            .any(|(about, elements)| *about == resource && elements.contains(&name.as_str()))
}

/// Whether `value` at `path` limits what may be dispensed in place of the
/// medicine.
///
/// R4 labels `substitution.allowed[x]` a modifier "because whether
/// substitution is allow or not, it cannot be ignored", though its definition
/// carries no `isModifier`, and says "If nothing is specified substitution may
/// be done". So a plain permission alone says what a missing one says.
fn limits_substitution(value: &Value, path: &str) -> bool {
    path == "MedicationRequest.substitution.allowed" && *value != Value::Bool(true)
}

/// Returns the name the definition gives the element `member` names, a choice
/// with its `[x]`.
fn element_name(member: &Member) -> String {
    match member.choice {
        Some(_) => format!("{}[x]", member.field.name),
        None => member.field.name.to_owned(),
    }
}

/// Returns the code `value` holds: itself, or the first of its codings.
fn code_of(value: &Value) -> Option<String> {
    value
        .as_str()
        .or_else(|| {
            value
                .get("coding")?
                .as_array()?
                .iter()
                .find_map(|coding| coding.get("code")?.as_str())
        })
        .map(str::to_owned)
}

/// Collects the path of each primitive of `value`, an element of the kind
/// `kind`.
fn primitives(value: &Value, kind: Kind, path: &str, found: &mut Vec<String>) {
    match (value, kind) {
        (Value::Object(members), Kind::Complex(name)) => {
            let Some(schema) = SCHEMAS.type_named(name) else {
                return;
            };
            for (key, member) in members {
                let Some(named) = schema.member(key).filter(|named| !named.sibling) else {
                    continue;
                };
                primitives(
                    member,
                    named.kind,
                    &format!("{path}.{}", named.field.name),
                    found,
                );
            }
        }
        (Value::Array(items), _) => {
            for (index, item) in items.iter().enumerate() {
                primitives(item, kind, &format!("{path}[{index}]"), found);
            }
        }
        (Value::Null | Value::Object(_), _) => {}
        _ => found.push(path.to_owned()),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use fhir_types::codec::Value;

    use super::excluded::Excluded;
    use super::{AS_MISSING, Missing, Walk, Weight, covers};

    /// Reads one JSON document.
    pub(super) fn read(text: &str) -> Value {
        serde_json::from_str(text).expect("the document parses")
    }

    /// What `resource` misses when `held` arrived.
    pub(super) fn found(resource: &str, held: &[&str]) -> Vec<Missing> {
        found_beside(resource, held, &[])
    }

    /// What `resource` misses when `held` arrived and another value took the
    /// place of each of `displaced`.
    fn found_beside(resource: &str, held: &[&str], displaced: &[&str]) -> Vec<Missing> {
        let Value::Object(members) = read(resource) else {
            panic!("the resource is an object");
        };
        let mut found = Vec::new();
        Walk {
            held: held.to_vec(),
            displaced: displaced.to_vec(),
            reached: &["#medicine"],
            excluded: &Excluded::default(),
        }
        .resource(&members, None, &mut found);
        found.sort_unstable();
        found
    }

    /// The weight and the path of each of `found`.
    pub(super) fn paths(found: &[Missing]) -> Vec<(Weight, &str)> {
        found
            .iter()
            .map(|missing| (missing.weight(), missing.path()))
            .collect()
    }

    #[test]
    fn a_refuted_diagnosis_that_reached_nothing_is_another_meaning() {
        let found = found(
            r#"{"resourceType":"Condition","subject":{"reference":"Patient/1"},
                "code":{"text":"Asthma"},
                "verificationStatus":{"coding":[{"code":"refuted"}]}}"#,
            &["Condition.code"],
        );
        assert_eq!(
            vec![(Weight::Meaning, "Condition.verificationStatus")],
            paths(&found)
        );
        assert_eq!(Some("refuted"), found.first().and_then(Missing::code));
    }

    #[test]
    fn a_time_in_words_leaves_the_diagnosis_and_the_one_time_of_a_request_does_not() {
        assert_eq!(
            vec![
                (Weight::Detail, "Condition.abatement"),
                (Weight::Detail, "Condition.onset"),
            ],
            paths(&found(
                r#"{"resourceType":"Condition","code":{"text":"Asthma"},
                    "clinicalStatus":{"coding":[{"code":"resolved"}]},
                    "onsetString":"in childhood","abatementString":"around April"}"#,
                &["Condition.code", "Condition.clinicalStatus"],
            ))
        );
        assert_eq!(
            vec![(Weight::Meaning, "Condition.abatement")],
            paths(&found(
                r#"{"resourceType":"Condition","code":{"text":"Asthma"},
                    "abatementString":"around April"}"#,
                &["Condition.code"],
            )),
            "nothing else says that the illness has ended"
        );
        let request = |due: &str| {
            format!(
                r#"{{"resourceType":"ServiceRequest","code":{{"text":"Blood count"}},
                    "authoredOn":"2026-03-01"{due}}}"#
            )
        };
        assert_eq!(
            vec![(Weight::Meaning, "ServiceRequest.authoredOn")],
            paths(&found(&request(""), &["ServiceRequest.code"]))
        );
        assert_eq!(
            vec![(Weight::Detail, "ServiceRequest.authoredOn")],
            paths(&found(
                &request(r#","occurrenceDateTime":"2026-03-02""#),
                &["ServiceRequest.code", "ServiceRequest.occurrence"]
            ))
        );
    }

    #[test]
    fn a_forbidden_substitution_that_reached_nothing_is_another_meaning() {
        let missing = |allowed: &str| {
            let sent = format!(
                r#"{{"resourceType":"MedicationRequest","medicationCodeableConcept":{{"text":"a"}},
                    "substitution":{{{allowed}}}}}"#
            );
            found(&sent, &["MedicationRequest.medication"])
        };
        let element = "MedicationRequest.substitution.allowed";
        for limits in [
            r#""allowedBoolean":false"#,
            r#""allowedCodeableConcept":{"coding":[{"code":"N"}]}"#,
        ] {
            assert_eq!(
                vec![(Weight::Meaning, element)],
                paths(&missing(limits)),
                "{limits}"
            );
        }
        assert_eq!(
            vec![(Weight::Detail, element)],
            paths(&missing(r#""allowedBoolean":true"#)),
            "a missing one permits it too"
        );
    }

    #[test]
    fn a_consent_that_loses_its_kind_or_a_rule_is_another_consent() {
        let sent = r#"{"resourceType":"Consent",
            "category":[{"coding":[{"code":"42348-3"}]},
                {"coding":[{"code":"dnr","display":"Do Not Resuscitate"}]}],
            "organization":[{"display":"The practice"}],
            "provision":{"period":{"start":"2026-02-01"},
                "actor":[{"reference":{"display":"The daughter"}}]}}"#;
        assert_eq!(
            vec![
                (Weight::Meaning, "Consent.category[1]"),
                (Weight::Meaning, "Consent.provision.actor[0]"),
                (Weight::Detail, "Consent.organization[0].display"),
            ],
            paths(&found(
                sent,
                &["Consent.category[0]", "Consent.provision.period.start"]
            ))
        );
        assert_eq!(
            vec![
                (Weight::Meaning, "Consent.provision"),
                (Weight::Detail, "Consent.category[1].coding[0].display"),
                (Weight::Detail, "Consent.organization[0].display"),
            ],
            paths(&found(
                sent,
                &["Consent.category[0]", "Consent.category[1].coding[0].code"]
            )),
            "the label of a stored code is a detail"
        );
    }

    #[test]
    fn a_modifier_that_says_why_it_has_no_value_is_not_left_out() {
        let sent = |resource: &str, element: &str, extension: &str| {
            format!(r#"{{"resourceType":"{resource}","_{element}":{{"extension":[{extension}]}}}}"#)
        };
        let absent = r#"{"url":"http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode":"unknown"}"#;
        let words = r#"{"url":"https://example.org/words","valueString":"Revoked"}"#;
        for extensions in [words, absent, &format!("{absent},{words}")] {
            assert_eq!(
                vec![(Weight::Meaning, "Consent.status")],
                paths(&found(&sent("Consent", "status", extensions), &[])),
                "R4 requires the status: {extensions}"
            );
        }
        assert_eq!(
            vec![(Weight::Meaning, "Patient.active")],
            paths(&found(&sent("Patient", "active", words), &[]))
        );
        assert_eq!(
            Vec::<(Weight, &str)>::new(),
            paths(&found(&sent("Patient", "active", absent), &[])),
            "an optional value that is absent for a reason is absent"
        );
        assert_eq!(
            Vec::<(Weight, &str)>::new(),
            paths(&found(
                &sent("Consent", "status", words),
                &["Consent.status.extension"]
            )),
            "what is stored is not lost"
        );
    }

    #[test]
    fn a_value_without_its_unit_is_another_value() {
        let sent = r#"{"resourceType":"Observation",
            "valueQuantity":{"value":72.5,"unit":"kg","code":"kg"}}"#;
        assert_eq!(
            vec![(Weight::Meaning, "Observation.value")],
            paths(&found(sent, &["Observation.value.value"]))
        );
        assert_eq!(
            vec![(Weight::Detail, "Observation.value.unit")],
            paths(&found(
                sent,
                &["Observation.value.value", "Observation.value.code"]
            ))
        );
    }

    #[test]
    fn an_identifier_left_out_whole_is_a_detail_unless_another_took_its_place() {
        let sent = r#"{"resourceType":"DiagnosticReport","identifier":[
            {"use":"old","value":"synthetic-1"},{"value":"synthetic-2"}]}"#;
        let held = ["DiagnosticReport.identifier[1].value"];
        assert_eq!(
            vec![(Weight::Detail, "DiagnosticReport.identifier[0]")],
            paths(&found(sent, &held)),
            "its use says nothing of a report that does not have it"
        );
        for gone in [
            "DiagnosticReport.identifier[0]",
            "DiagnosticReport.identifier[0].value",
        ] {
            assert_eq!(
                vec![(Weight::Meaning, "DiagnosticReport.identifier[0]")],
                paths(&found_beside(sent, &held, &[gone])),
                "{gone}"
            );
        }
        assert_eq!(
            vec![(Weight::Meaning, "DiagnosticReport.identifier[0].use")],
            paths(&found(
                sent,
                &[held[0], "DiagnosticReport.identifier[0].value"]
            )),
            "one that is stored without its use reads as a current one"
        );
    }

    #[test]
    fn a_reference_whose_resource_was_reached_is_kept() {
        assert_eq!(
            Vec::<Missing>::new(),
            found(
                r##"{"resourceType":"MedicationStatement",
                    "medicationReference":{"reference":"#medicine"}}"##,
                &[],
            )
        );
    }

    #[test]
    fn an_element_that_is_only_left_out_is_named_as_a_detail() {
        let found = found(
            r#"{"resourceType":"Condition","code":{"text":"Asthma"},
                "note":[{"text":"seen at home"}],
                "modifierExtension":[{"url":"http://example.org/m","valueBoolean":true}]}"#,
            &["Condition.code"],
        );
        assert_eq!(
            vec![
                (Weight::Meaning, "Condition.modifierExtension[0]"),
                (Weight::Detail, "Condition.note[0].text"),
            ],
            paths(&found)
        );
    }

    #[test]
    fn what_a_missing_modifier_means_is_what_the_pinned_definitions_say() {
        for (kind, element, values) in AS_MISSING {
            let definition = definition(kind);
            let found = elements(&definition)
                .into_iter()
                .find(|found| {
                    found.get("path").and_then(Value::as_str)
                        == Some(format!("{kind}.{element}").as_str())
                })
                .expect("the element is defined");
            assert_eq!(Some(&Value::Bool(true)), found.get("isModifier"), "{kind}");
            if element == "use" {
                let reason = found.get("isModifierReason").and_then(Value::as_str);
                assert!(
                    reason.is_some_and(|reason| reason.contains("should not mistake a temporary")),
                    "{kind}: {reason:?}"
                );
                assert!(
                    !values.contains(&"old") && !values.contains(&"temp"),
                    "{kind}"
                );
            } else {
                // R4 4.0.1 says it of MedicationRequest.doNotPerform in the `comment` alone.
                let commented =
                    found
                        .get("comment")
                        .and_then(Value::as_str)
                        .is_some_and(|comment| {
                            comment.contains("is not specified, the request is a positive request")
                        });
                assert!(
                    found.get("meaningWhenMissing").is_some() || commented,
                    "{kind}.{element}"
                );
            }
        }
    }

    /// Reads the pinned definition of the type `name`.
    fn definition(name: &str) -> Value {
        let path = format!(
            "{}/../../tools/fhir-codegen/vendor/hl7.fhir.r4.core/package/StructureDefinition-{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        read(&std::fs::read_to_string(&path).expect("the pinned definition is there"))
    }

    /// Returns the elements of the snapshot of `definition`.
    fn elements(definition: &Value) -> Vec<&Value> {
        definition
            .get("snapshot")
            .and_then(|snapshot| snapshot.get("element")?.as_array())
            .into_iter()
            .flatten()
            .collect()
    }

    #[test]
    fn what_a_resource_is_about_is_what_the_pinned_definitions_say() {
        for (resource, about) in super::ABOUT {
            let definition = definition(resource);
            let told = |element: &Value| {
                element
                    .get("mapping")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|mapping| mapping.get("identity").and_then(Value::as_str) == Some("w5"))
                    .filter_map(|mapping| mapping.get("map")?.as_str())
                    .any(|map| {
                        map.strip_prefix("FiveWs.").is_some_and(|which| {
                            which.starts_with("what") || which.starts_with("done")
                        })
                    })
            };
            let mut stated: Vec<&str> = elements(&definition)
                .into_iter()
                .filter(|element| told(element))
                .filter_map(|element| {
                    let (root, name) = element.get("path")?.as_str()?.split_once('.')?;
                    let ended = resource == "Condition" && name == "abatement[x]";
                    (root == resource && !name.contains('.') && !ended).then_some(name)
                })
                .collect();
            let mut ours = about.to_vec();
            stated.sort_unstable();
            ours.sort_unstable();
            assert_eq!(stated, ours, "{resource}");
        }
    }

    #[test]
    fn a_path_covers_what_is_below_it_and_no_longer_name() {
        assert!(covers("Condition.code", "Condition.code.coding[0].code"));
        assert!(!covers("Condition.code", "Condition.codeable"));
    }
}
