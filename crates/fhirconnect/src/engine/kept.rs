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
//! did not. No specification governs it: our own design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhir_types::schema::Kind;
use fhir_types::schema::Member;

use crate::engine::arrival::Arrival;
use crate::model::ast::keyword::ConditionOperator;
use crate::resolve::program::Program;
use crate::resolve::program::manual::ManualValue;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;
use crate::resolve::program::target::Target;
use crate::tree::Occurrence;
use crate::tree::locate::locate;

/// The elements each resource type maps to the `FiveWs` `what` or `done`, by
/// the definitions of R4 4.0.1 (`mapping` of identity `w5`).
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
    ("Condition", &["code", "abatement[x]"]),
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

/// The members of a resource that say nothing about the patient: what it is,
/// where it came from, its rendering for a reader, and the patient, whom the
/// caller resolves before a run.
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
}

/// Returns each element of `document` that the composition `program` built of
/// it does not hold, `arrived` naming those it does.
///
/// An element with the one value the program writes back for every resource,
/// with no condition, counts as held: `final` where the archetype has no
/// status is what every reader gets.
#[must_use]
pub fn missing(program: &Program, document: &Value, arrived: &[Arrival]) -> Vec<Missing> {
    let mut fixed = Constants::default();
    constants(program.mappings(), false, false, &mut fixed);
    let mut found = Vec::new();
    if let Value::Object(resource) = document {
        let held = |reference: Option<&str>| {
            arrived
                .iter()
                .filter(|arrival| arrival.reference() == reference)
                .filter_map(|arrival| arrival.location().fhir())
                .collect::<Vec<&str>>()
        };
        Walk {
            held: held(None),
            fixed: &fixed.own,
        }
        .resource(resource, None, &mut found);
        for (index, contained) in resource
            .get("contained")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Value::Object(inner) = contained else {
                continue;
            };
            let reference = inner
                .get("id")
                .and_then(Value::as_str)
                .map(|id| format!("#{id}"));
            let held = held(reference.as_deref());
            let shown = format!("{}.contained[{index}]", program.resource().as_str());
            let entered = inner
                .get("resourceType")
                .and_then(Value::as_str)
                .is_some_and(|name| fixed.entered.contains(&name));
            // A resource no mapping enters is left out whole, so nothing of it is stored under
            // another meaning.
            if held.is_empty() && !entered {
                found.push(Missing {
                    weight: Weight::Detail,
                    path: shown,
                    code: None,
                });
                continue;
            }
            Walk {
                held,
                fixed: &fixed.entries,
            }
            .resource(inner, Some(&shown), &mut found);
        }
        followed(resource, arrived, &mut found);
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Takes each reference out of `found` whose resource the run reached: what
/// it points at is in the composition.
fn followed(resource: &Object, arrived: &[Arrival], found: &mut Vec<Missing>) {
    let mut literals = Vec::new();
    references(
        &Value::Object(resource.clone()),
        resource
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        &mut literals,
    );
    found.retain(|missing| {
        !literals.iter().any(|(path, literal)| {
            missing.path.starts_with(path.as_str())
                && arrived
                    .iter()
                    .any(|arrival| arrival.reference() == Some(literal.as_str()))
        })
    });
}

/// Collects the path and the literal of every reference below `value`.
fn references(value: &Value, path: &str, found: &mut Vec<(String, String)>) {
    match value {
        Value::Object(members) => {
            if let Some(literal) = members.get("reference").and_then(Value::as_str) {
                found.push((path.to_owned(), literal.to_owned()));
            }
            for (name, member) in members.iter().filter(|(name, _)| *name != "contained") {
                references(member, &format!("{path}.{name}"), found);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                references(item, &format!("{path}[{index}]"), found);
            }
        }
        _ => {}
    }
}

/// The literals a program writes into FHIR whatever the composition holds,
/// each with its path.
#[derive(Debug, Default)]
struct Constants<'a> {
    /// Those of the resource the program is of.
    own: Vec<(String, String)>,
    /// Those of the resources a `reference` mapping enters.
    entries: Vec<(String, String)>,
    /// The types of the resources a `reference` mapping enters.
    entered: Vec<&'a str>,
}

/// Collects the [`Constants`] of `mappings`; `inside` says whether a
/// `reference` mapping encloses them, and `conditional` whether a mapping
/// above them has a condition.
fn constants<'a>(
    mappings: &'a [Mapping],
    inside: bool,
    conditional: bool,
    found: &mut Constants<'a>,
) {
    for mapping in mappings {
        // NOTE: no specification governs this: our own design; a literal written where the record holds
        // nothing is what a resource reads back with when its own value did not arrive.
        let conditional = conditional
            || mapping
                .openehr_condition()
                .is_some_and(|condition| condition.operator() != ConditionOperator::Empty);
        if !conditional {
            for entry in mapping
                .manual()
                .iter()
                .filter(|entry| entry.openehr_condition().is_none())
            {
                for written in entry.fhir() {
                    if let (Target::Fhir(target), ManualValue::Literal(value)) =
                        (written.target(), written.value())
                    {
                        let place = if inside {
                            &mut found.entries
                        } else {
                            &mut found.own
                        };
                        place.push((
                            locate(&Value::Null, target.resolved(), &Occurrence::default()),
                            value.clone(),
                        ));
                    }
                }
            }
        }
        constants(mapping.followed_by(), inside, conditional, found);
        match mapping.method() {
            Method::Slot { mappings, .. } | Method::SlotContext { mappings, .. } => {
                constants(mappings, inside, conditional, found);
            }
            Method::Reference { resource, mappings } => {
                found.entered.push(resource.as_str());
                constants(mappings, true, conditional, found);
            }
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => {}
        }
    }
}

/// `path` with no index.
fn unindexed(path: &str) -> String {
    let mut plain = String::with_capacity(path.len());
    let mut inside = false;
    for character in path.chars() {
        match character {
            '[' => inside = true,
            ']' => inside = false,
            other if !inside => plain.push(other),
            _ => {}
        }
    }
    plain
}

/// Whether `outer` is `path` or an element above it.
fn covers(outer: &str, path: &str) -> bool {
    path.strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
}

/// One resource held against what the composition holds of it.
struct Walk<'a> {
    /// The paths of the elements it holds.
    held: Vec<&'a str>,
    /// The literals every resource reads back with.
    fixed: &'a [(String, String)],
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
        for (key, value) in members {
            if top && APART.contains(&key.as_str()) {
                continue;
            }
            let Some(member) = schema.member(key).filter(|member| !member.sibling) else {
                continue;
            };
            let below = format!("{path}.{}", member.field.name);
            let items: Vec<(&Value, String)> = match value {
                Value::Array(items) => items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| (item, format!("{below}[{index}]")))
                    .collect(),
                other => vec![(other, below)],
            };
            for (item, at) in items {
                self.element(item, &member, &at, found);
            }
        }
    }

    /// Collects what is missing of one element.
    fn element(&self, value: &Value, member: &Member, path: &str, found: &mut Vec<Missing>) {
        if self.held.iter().any(|held| covers(held, path)) {
            return;
        }
        let lost = self.leaves(value, member, path);
        if lost.is_empty() {
            return;
        }
        let reached = self.held.iter().any(|held| covers(path, held));
        let about = weighs(member, path);
        // An element that reached nothing, and one that reads back with another fixed value, both
        // leave the composition saying something the resource does not.
        if about && (!reached && !self.is_fixed(path) || self.differs(value, member, path)) {
            found.push(Missing {
                weight: Weight::Meaning,
                path: path.to_owned(),
                code: member.field.is_modifier.then(|| code_of(value)).flatten(),
            });
            return;
        }
        if matches!(member.kind, Kind::Complex(_)) {
            if let (Value::Object(members), Kind::Complex(name)) = (value, member.kind) {
                self.members(members, name, path, found);
            }
            return;
        }
        found.push(Missing {
            weight: Weight::Detail,
            path: path.to_owned(),
            code: None,
        });
    }

    /// Returns the path of each primitive below `value` that is not held.
    fn leaves(&self, value: &Value, member: &Member, path: &str) -> Vec<String> {
        let mut leaves = Vec::new();
        primitives(value, member.kind, path, &mut leaves);
        leaves
            .into_iter()
            .filter(|(leaf, text)| {
                !self.held.iter().any(|held| covers(held, leaf))
                    && self.constant(leaf) != Some(text.as_str())
            })
            .map(|(leaf, _)| leaf)
            .collect()
    }

    /// Returns the literal every resource reads back with at `path`.
    fn constant(&self, path: &str) -> Option<&str> {
        let plain = unindexed(path);
        self.fixed
            .iter()
            .find(|(at, _)| *at == plain)
            .map(|(_, value)| value.as_str())
    }

    /// Whether the program writes a literal at `path` or below it.
    fn is_fixed(&self, path: &str) -> bool {
        let plain = unindexed(path);
        self.fixed.iter().any(|(at, _)| covers(&plain, at))
    }

    /// Whether a primitive below `value` reads back as another literal.
    fn differs(&self, value: &Value, member: &Member, path: &str) -> bool {
        let mut leaves = Vec::new();
        primitives(value, member.kind, path, &mut leaves);
        leaves.iter().any(|(leaf, text)| {
            !matches!(leaf.rsplit('.').next(), Some("display" | "text"))
                && self
                    .constant(leaf)
                    .is_some_and(|constant| constant != text.as_str())
        })
    }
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
    nested.is_none()
        && ABOUT
            .iter()
            .any(|(about, elements)| *about == resource && elements.contains(&name.as_str()))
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

/// Collects the path and the text of each primitive of `value`, an element of
/// the kind `kind`; the text of a number and a Boolean is its JSON form.
fn primitives(value: &Value, kind: Kind, path: &str, found: &mut Vec<(String, String)>) {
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
        (Value::String(text), _) => found.push((path.to_owned(), text.clone())),
        (Value::Bool(truth), _) => found.push((path.to_owned(), truth.to_string())),
        (Value::Number(number), _) => found.push((path.to_owned(), number.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::{Missing, Walk, Weight, covers, unindexed};

    /// What `resource` misses when `held` arrived and `fixed` reads back.
    fn found(resource: &str, held: &[&str], fixed: &[(&str, &str)]) -> Vec<Missing> {
        let document: Value = serde_json::from_str(resource).expect("the resource parses");
        let Value::Object(members) = document else {
            panic!("the resource is an object");
        };
        let fixed: Vec<(String, String)> = fixed
            .iter()
            .map(|(path, value)| ((*path).to_owned(), (*value).to_owned()))
            .collect();
        let mut found = Vec::new();
        Walk {
            held: held.to_vec(),
            fixed: &fixed,
        }
        .resource(&members, None, &mut found);
        found
    }

    /// The weight and the path of each of `found`.
    fn paths(found: &[Missing]) -> Vec<(Weight, &str)> {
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
            &[],
        );
        assert_eq!(
            vec![(Weight::Meaning, "Condition.verificationStatus")],
            paths(&found)
        );
        assert_eq!(Some("refuted"), found.first().and_then(Missing::code));
    }

    #[test]
    fn the_status_every_resource_reads_back_with_is_held_and_another_is_not() {
        let weight = |status: &str| {
            format!(
                r#"{{"resourceType":"Observation","status":"{status}",
                    "valueQuantity":{{"value":72.5,"unit":"kg"}}}}"#
            )
        };
        let held = ["Observation.value"];
        let fixed = [("Observation.status", "final")];
        assert_eq!(
            Vec::<Missing>::new(),
            found(&weight("final"), &held, &fixed)
        );
        assert_eq!(
            vec![(Weight::Meaning, "Observation.status")],
            paths(&found(&weight("entered-in-error"), &held, &fixed))
        );
    }

    #[test]
    fn an_element_that_is_only_left_out_is_named_as_a_detail() {
        let found = found(
            r#"{"resourceType":"Condition","code":{"text":"Asthma"},
                "note":[{"text":"seen at home"}],
                "modifierExtension":[{"url":"http://example.org/m","valueBoolean":true}]}"#,
            &["Condition.code"],
            &[],
        );
        assert_eq!(
            vec![
                (Weight::Detail, "Condition.note[0].text"),
                (Weight::Meaning, "Condition.modifierExtension[0]"),
            ],
            paths(&found)
        );
    }

    #[test]
    fn what_a_resource_is_about_is_what_the_pinned_definitions_say() {
        for (resource, elements) in super::ABOUT {
            let path = format!(
                "{}/../../tools/fhir-codegen/vendor/hl7.fhir.r4.core/package/StructureDefinition-{resource}.json",
                env!("CARGO_MANIFEST_DIR")
            );
            let text = std::fs::read_to_string(&path).expect("the pinned definition is there");
            let definition: Value = serde_json::from_str(&text).expect("the definition parses");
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
            let mut stated: Vec<&str> = definition
                .get("snapshot")
                .and_then(|snapshot| snapshot.get("element")?.as_array())
                .into_iter()
                .flatten()
                .filter(|element| told(element))
                .filter_map(|element| {
                    let (root, name) = element.get("path")?.as_str()?.split_once('.')?;
                    (root == resource && !name.contains('.')).then_some(name)
                })
                .collect();
            let mut ours = elements.to_vec();
            stated.sort_unstable();
            ours.sort_unstable();
            assert_eq!(stated, ours, "{resource}");
        }
    }

    #[test]
    fn a_path_covers_what_is_below_it_and_no_longer_name() {
        assert!(covers("Condition.code", "Condition.code.coding[0].code"));
        assert!(!covers("Condition.code", "Condition.codeable"));
        assert_eq!("A.b.c", unindexed("A.b[1].c[0]"));
    }
}
