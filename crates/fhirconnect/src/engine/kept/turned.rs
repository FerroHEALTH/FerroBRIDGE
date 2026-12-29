// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The resources of a Bundle that the composition would hold under another
//! meaning.
//!
//! "Do not give this", a cancelled prescription, a refuted diagnosis, one that
//! is only considered and a vaccination that was not done each name a medicine,
//! a diagnosis or a vaccine, and a mapping with no place for the element that
//! says so stores the positive. R4 lets no receiver ignore such an element, nor a modifier
//! extension (`conformance-rules.html` §2.1.0.4, `isModifier`;
//! `extensibility.html` §2.4.1.2). [`turned`] names each one, whether the run
//! mapped the resource itself or reached it through a reference. No
//! specification says which codes a reader takes a resource to have when the
//! record states none: our own design.

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;

use super::REFERENCE_RANGE;
use super::Walk;
use super::Weight;
use super::codes::ASSUMED;
use super::codes::NEGATED;
use super::codes::PUBLISHED;
use super::codes::STANDING;
use super::contained;
use super::covers;
use super::excluded::Excluded;
use super::local;
use super::paths_of;
use crate::engine::absent::DATA_ABSENT_REASON;
use crate::engine::arrival::Arrival;

/// The element of a request that says "do not give this" or "do not do this".
const NOT_TO_BE_DONE: &str = "doNotPerform";

/// The status of a document.
const DOCUMENT_STATUS: &str = "Composition.status";

/// The status of a report.
const REPORT_STATUS: &str = "DiagnosticReport.status";

/// The member that holds extensions no reader may ignore.
const MODIFIER_EXTENSION: &str = "modifierExtension";

/// One element that says a resource is not what the composition would make of
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turned {
    entry: Option<usize>,
    path: String,
    is_withdrawn: bool,
    is_nameless: bool,
}

impl Turned {
    /// Creates the element at `path` of the resource at the place `entry` of the Bundle.
    pub(super) const fn new(entry: Option<usize>, path: String) -> Self {
        Self {
            entry,
            path,
            is_withdrawn: false,
            is_nameless: false,
        }
    }

    /// Creates the element at `path` that should name what the resource at the place `entry` of
    /// the Bundle is about, and names nothing.
    pub(super) const fn nameless(entry: Option<usize>, path: String) -> Self {
        Self {
            entry,
            path,
            is_withdrawn: false,
            is_nameless: true,
        }
    }

    /// Whether it is there for want of a name, and says nothing else of the resource.
    #[must_use]
    pub const fn is_nameless(&self) -> bool {
        self.is_nameless
    }

    /// Whether it says that the resource was entered in error, so that an earlier version of
    /// it should stand no more.
    #[must_use]
    pub const fn is_withdrawn(&self) -> bool {
        self.is_withdrawn
    }

    /// Returns the place in `Bundle.entry` of the resource the element is of,
    /// `None` for the resource the run mapped and for one that it or an entry
    /// contains.
    #[must_use]
    pub const fn entry(&self) -> Option<usize> {
        self.entry
    }

    /// Returns the element, its path starting at the type of its resource.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// Returns each element of a resource the composition would hold under
/// another meaning.
///
/// It asks of `document`, the resource the run mapped, of what that contains,
/// and of each entry of the Bundle the run reached: `entry` answers it, with
/// its place, for a literal reference.
#[must_use]
pub fn turned<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<(usize, &'a Value)>,
    (arrived, displaced): (&[Arrival], &[Arrival]),
) -> Vec<Turned> {
    let said = said_by_the_document(document, arrived);
    taken(document, entry, arrived)
        .iter()
        .flat_map(|one| {
            let mut paths =
                of_resource(one.resource, one.reference.as_deref(), (arrived, displaced));
            if said.is_some() && said == status_of(one.resource) {
                paths.retain(|path| path != REPORT_STATUS);
            }
            let is_in_error = status_of(one.resource) == Some("entered-in-error");
            paths.into_iter().map(move |path| Turned {
                is_withdrawn: is_in_error && path.ends_with(".status"),
                is_nameless: false,
                entry: one.entry,
                path,
            })
        })
        .collect()
}

/// Returns the status that `document`, a `Composition`, gave the record.
///
/// A laboratory document speaks for its report: the record has one place for the status of both,
/// so a report with the same status has it in the record.
fn said_by_the_document<'a>(document: &'a Value, arrived: &[Arrival]) -> Option<&'a str> {
    let is_held = paths_of(arrived, None)
        .iter()
        .any(|held| covers(held, DOCUMENT_STATUS));
    status_of(document).filter(|_| is_held)
}

/// Returns the status of `resource`.
fn status_of(resource: &Value) -> Option<&str> {
    resource.get("status").and_then(Value::as_str)
}

/// A resource a run took into the composition.
pub(super) struct Taken<'a> {
    /// The resource.
    pub(super) resource: &'a Value,
    /// The literal reference the run took it through, `None` for the one it mapped.
    pub(super) reference: Option<String>,
    /// Its place in the Bundle, when it is an entry the run reached.
    pub(super) entry: Option<usize>,
}

/// Returns `document`, the resource a run mapped, and each one the run reached: those
/// that `document` contains and the entries `entry` answers.
pub(super) fn taken<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<(usize, &'a Value)>,
    arrived: &[Arrival],
) -> Vec<Taken<'a>> {
    let mut found = vec![Taken {
        resource: document,
        reference: None,
        entry: None,
    }];
    let reached: BTreeSet<&str> = arrived.iter().filter_map(Arrival::reference).collect();
    for resource in contained(document) {
        let reference = local(resource).filter(|one| reached.contains(one.as_str()));
        if reference.is_some() {
            found.push(Taken {
                resource,
                reference,
                entry: None,
            });
        }
    }
    for literal in reached.iter().filter(|literal| !literal.starts_with('#')) {
        if let Some((place, resource)) = entry(literal) {
            found.push(Taken {
                resource,
                reference: Some((*literal).to_owned()),
                entry: Some(place),
            });
        }
    }
    found
}

/// Returns the path of each such element of `resource`, which the run reached
/// through `reference`.
fn of_resource(
    resource: &Value,
    reference: Option<&str>,
    (arrived, displaced): (&[Arrival], &[Arrival]),
) -> Vec<String> {
    let Value::Object(members) = resource else {
        return Vec::new();
    };
    let kind = members
        .get("resourceType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let known = ASSUMED
        .iter()
        .chain(&NEGATED)
        .any(|(path, _)| path.split('.').next() == Some(kind));
    if !known || is_panel(members) {
        return Vec::new();
    }
    let mut missing = Vec::new();
    // What is asked is which way an element turns, and a code for "none known" turns none.
    let excluded = Excluded::default();
    Walk {
        held: paths_of(arrived, reference),
        displaced: paths_of(displaced, reference),
        reached: &[],
        excluded: &excluded,
    }
    .resource(members, None, &mut missing);
    // NOTE: R4 BackboneElement.modifierExtension "modifies the understanding of the element in which
    // it is contained", so one of a range says how to read the range and leaves the result as it is.
    let range = format!("Observation.{REFERENCE_RANGE}");
    missing
        .into_iter()
        .filter(|missing| missing.weight() == Weight::Meaning)
        .filter(|missing| !covers(&range, missing.path()))
        .filter(|missing| {
            let name = missing
                .path()
                .strip_prefix(kind)
                .and_then(|rest| rest.strip_prefix('.'))
                .unwrap_or_default();
            // An element that is `false` is not missing, so what is left says "do not", or says
            // in an extension what no reader here understands.
            name == NOT_TO_BE_DONE
                || name
                    .split(['.', '['])
                    .any(|step| step == MODIFIER_EXTENSION)
                || members.get(name).map_or_else(
                    || says_in_an_extension(members, name),
                    |value| turns(missing.path(), value),
                )
        })
        .map(|missing| missing.path().to_owned())
        .collect()
}

/// Whether `members` are those of a panel, an `Observation` that lists results and has
/// no value of its own.
///
/// Its status is of the group. The run holds it against the results it lists, each of
/// which has a status itself, and tells of it where the record has no place for it.
pub(super) fn is_panel(members: &Object) -> bool {
    members.get("resourceType").and_then(Value::as_str) == Some("Observation")
        && members.get("hasMember").is_some()
        && !members.keys().any(|name| name.starts_with("value"))
}

/// Whether the element `name` of `members`, which has no value, says in an extension
/// what it is: the words of a record that no code of FHIR says.
///
/// A sender that says why it knows no status says no more than `unknown`.
fn says_in_an_extension(members: &Object, name: &str) -> bool {
    members
        .get(&format!("_{name}"))
        .and_then(|sibling| sibling.get("extension")?.as_array())
        .into_iter()
        .flatten()
        .any(|extension| extension.get("url").and_then(Value::as_str) != Some(DATA_ABSENT_REASON))
}

/// Whether what `value` holds, the element at `path`, turns its resource.
///
/// Of several codings, one that turns is enough. Words may say "refuted" as well as
/// anything else, and so may a code of another system, which R4 does not let a sender put in
/// place of its own. So one of its own codes has to say that the resource stands ([`STANDING`]).
fn turns(path: &str, value: &Value) -> bool {
    let codes = value.as_str().into_iter().chain(
        value
            .get("coding")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|coding| coding.get("code")?.as_str()),
    );
    let of = |table: &[(&str, &'static [&'static str])]| {
        table
            .iter()
            .find(|(held, _)| *held == path)
            .map(|(_, codes)| *codes)
    };
    match (of(&ASSUMED), of(&NEGATED)) {
        (Some(assumed), _) => codes.into_iter().any(|code| !assumed.contains(&code)),
        (None, Some(negated)) => {
            is_unsettled(path, value) || codes.into_iter().any(|code| negated.contains(&code))
        }
        (None, None) => false,
    }
}

/// Whether `value`, a `CodeableConcept` at `path`, says something and none of the codes
/// that [`STANDING`] names for it.
fn is_unsettled(path: &str, value: &Value) -> bool {
    let codings = value.get("coding").and_then(Value::as_array);
    let codings = codings.unwrap_or_default();
    let says_something = value.get("text").is_some()
        || (codings.iter()).any(|one| one.get("code").or_else(|| one.get("display")).is_some());
    let stands = STANDING
        .iter()
        .find(|(held, _)| *held == path)
        .is_none_or(|(_, standing)| {
            codings.iter().any(|coding| {
                coding
                    .get("code")
                    .and_then(Value::as_str)
                    .is_some_and(|code| standing.contains(&code))
                    && coding
                        .get("system")
                        .and_then(Value::as_str)
                        .is_none_or(|system| system.starts_with(PUBLISHED))
            })
        });
    says_something && !stands
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Object;
    use fhir_types::codec::Value;

    use super::turned;
    use crate::engine::arrival::Arrival;

    /// A resource of the type `kind` that names a medicine and holds `members`.
    fn medicine(kind: &str, members: &[(&str, Value)]) -> Value {
        let mut resource = Object::new();
        resource.insert(String::from("resourceType"), Value::String(kind.to_owned()));
        for (name, value) in members {
            resource.insert((*name).to_owned(), value.clone());
        }
        let mut concept = Object::new();
        concept.insert(
            String::from("text"),
            Value::String(String::from("invented")),
        );
        resource.insert(
            String::from("medicationCodeableConcept"),
            Value::Object(concept),
        );
        Value::Object(resource)
    }

    /// The elements of `resource` a run turns that stored `stored` of it.
    fn turns(resource: &Value, stored: &[&str]) -> Vec<String> {
        let arrived: Vec<Arrival> = stored.iter().map(|path| Arrival::of_own(path)).collect();
        turned(resource, &|_| None, (&arrived, &[]))
            .iter()
            .map(|one| one.path().to_owned())
            .collect()
    }

    /// A code.
    fn code(code: &str) -> Value {
        Value::String(code.to_owned())
    }

    #[test]
    fn a_medicine_not_to_be_given_is_named() {
        let members = [
            ("status", code("active")),
            ("intent", code("order")),
            ("doNotPerform", Value::Bool(true)),
        ];
        let resource = medicine("MedicationRequest", &members);
        assert_eq!(
            turns(&resource, &["MedicationRequest.medication"]),
            ["MedicationRequest.doNotPerform"]
        );
    }

    /// The elements of the resource `text` holds in JSON that turn it when
    /// `stored` of it arrived.
    fn turns_of(text: &str, stored: &[&str]) -> Vec<String> {
        turns(
            &serde_json::from_str(text).expect("the resource should be JSON"),
            stored,
        )
    }

    #[test]
    fn a_medicine_with_an_extension_that_cannot_be_ignored_is_named() {
        let extension = r#"[{"url":"https://example.org/unless","valueString":"synthetic"}]"#;
        for (member, named) in [
            (
                format!(r#""modifierExtension":{extension}"#),
                "MedicationRequest.modifierExtension[0]",
            ),
            (
                format!(r#""_doNotPerform":{{"extension":{extension}}}"#),
                "MedicationRequest.doNotPerform",
            ),
            (
                format!(r#""dosageInstruction":[{{"text":"a","modifierExtension":{extension}}}]"#),
                "MedicationRequest.dosageInstruction[0].modifierExtension[0]",
            ),
        ] {
            let text = format!(
                r#"{{"resourceType":"MedicationRequest","status":"active","intent":"order",
                    "medicationCodeableConcept":{{"text":"invented"}},{member}}}"#
            );
            let stored = [
                "MedicationRequest.medication",
                "MedicationRequest.dosageInstruction[0].text",
            ];
            assert_eq!(turns_of(&text, &stored), [named], "{text}");
        }
    }

    #[test]
    fn a_resource_that_denies_what_it_names_is_named() {
        let verified = |kind: &str, code: &str| {
            format!(
                r#"{{"resourceType":"{kind}","code":{{"text":"invented"}},
                    "verificationStatus":{{"coding":[{{"system":"urn:local","code":"x"}},
                                                     {{"code":"{code}"}}]}}}}"#
            )
        };
        for (text, stored, named) in [
            (
                verified("Condition", "refuted"),
                "Condition.code",
                "Condition.verificationStatus",
            ),
            (
                verified("AllergyIntolerance", "entered-in-error"),
                "AllergyIntolerance.code",
                "AllergyIntolerance.verificationStatus",
            ),
            (
                String::from(
                    r#"{"resourceType":"Immunization","status":"not-done",
                        "vaccineCode":{"text":"invented"}}"#,
                ),
                "Immunization.vaccineCode",
                "Immunization.status",
            ),
            (
                String::from(
                    r#"{"resourceType":"ServiceRequest","status":"active","intent":"order",
                        "doNotPerform":true,"code":{"text":"invented"}}"#,
                ),
                "ServiceRequest.code",
                "ServiceRequest.doNotPerform",
            ),
        ] {
            assert_eq!(turns_of(&text, &[stored]), [named], "{text}");
            assert!(
                turns_of(&text, &[stored, named]).is_empty(),
                "the record holds the element: {text}"
            );
        }
        assert!(
            turns_of(&verified("Condition", "confirmed"), &["Condition.code"]).is_empty(),
            "a diagnosis with no status says as much"
        );
    }

    #[test]
    fn a_diagnosis_that_is_not_established_is_named() {
        for code in ["unconfirmed", "provisional", "differential"] {
            let text = format!(
                r#"{{"resourceType":"Condition","code":{{"text":"invented"}},
                    "verificationStatus":{{"coding":[{{"code":"{code}"}}]}}}}"#
            );
            assert_eq!(
                turns_of(&text, &["Condition.code"]),
                ["Condition.verificationStatus"],
                "{code}"
            );
            assert!(
                turns_of(
                    &text,
                    &["Condition.code", "Condition.verificationStatus.coding"]
                )
                .is_empty(),
                "the record holds the element: {code}"
            );
        }
    }

    #[test]
    fn a_plain_order_turns_nothing() {
        let members = [
            ("status", code("active")),
            ("intent", code("order")),
            ("doNotPerform", Value::Bool(false)),
        ];
        let resource = medicine("MedicationRequest", &members);
        assert!(
            turns(&resource, &["MedicationRequest.medication"]).is_empty(),
            "an active order says what an order with no status says"
        );
    }

    #[test]
    fn an_order_that_does_not_stand_is_named() {
        for status in [
            "cancelled",
            "entered-in-error",
            "stopped",
            "on-hold",
            "draft",
        ] {
            let resource = medicine("MedicationRequest", &[("status", code(status))]);
            assert_eq!(
                turns(&resource, &["MedicationRequest.medication"]),
                ["MedicationRequest.status"],
                "{status}"
            );
        }
    }

    #[test]
    fn a_proposal_is_no_order() {
        let resource = medicine("MedicationRequest", &[("intent", code("proposal"))]);
        assert_eq!(
            turns(&resource, &["MedicationRequest.medication"]),
            ["MedicationRequest.intent"]
        );
    }

    #[test]
    fn a_medicine_not_taken_is_named() {
        for status in ["not-taken", "entered-in-error", "stopped", "intended"] {
            let resource = medicine("MedicationStatement", &[("status", code(status))]);
            assert_eq!(
                turns(&resource, &["MedicationStatement.medication"]),
                ["MedicationStatement.status"],
                "{status}"
            );
        }
    }

    #[test]
    fn a_status_the_composition_holds_is_not_named() {
        let resource = medicine("MedicationStatement", &[("status", code("stopped"))]);
        let stored = [
            "MedicationStatement.medication",
            "MedicationStatement.status",
        ];
        assert!(
            turns(&resource, &stored).is_empty(),
            "the record holds the status"
        );
    }

    #[test]
    fn an_observation_that_was_not_made_or_not_verified_is_named() {
        let stored = ["Observation.code", "Observation.value"];
        for (status, value, named) in [
            ("final", r#""valueString":"a""#, false),
            ("entered-in-error", r#""valueString":"a""#, true),
            ("cancelled", r#""valueString":"a""#, true),
            ("preliminary", r#""valueString":"a""#, true),
            ("registered", r#""valueString":"a""#, true),
            ("unknown", r#""valueString":"a""#, true),
            ("amended", r#""valueString":"a""#, false),
            ("corrected", r#""valueString":"a""#, false),
            // The results of a panel say themselves what they are.
            (
                "preliminary",
                r#""hasMember":[{"reference":"Observation/a"}]"#,
                false,
            ),
            (
                "entered-in-error",
                r#""hasMember":[{"reference":"Observation/a"}],"valueString":"a""#,
                true,
            ),
        ] {
            let text = format!(
                r#"{{"resourceType":"Observation","status":"{status}",
                    "code":{{"text":"invented"}},{value}}}"#
            );
            let turned = turns_of(&text, &stored);
            assert_eq!(
                turned == ["Observation.status"],
                named,
                "{text}: {turned:?}"
            );
            assert_eq!(turned.is_empty(), !named, "{text}: {turned:?}");
            assert!(
                turns_of(&text, &["Observation.value", "Observation.status"]).is_empty(),
                "the record holds the status: {text}"
            );
        }
    }

    #[test]
    fn a_modifier_of_a_range_leaves_the_result_and_one_of_the_result_does_not() {
        let modifier =
            r#""modifierExtension":[{"url":"https://example.org/limit","valueCode":"<"}]"#;
        let range = r#""referenceRange":[{"high":{"value":5}"#;
        for (more, named) in [
            (format!("{range},{modifier}}}]"), None),
            (
                format!("{range}}}],{modifier}"),
                Some("Observation.modifierExtension[0]"),
            ),
        ] {
            let text = format!(
                r#"{{"resourceType":"Observation","status":"final",
                    "code":{{"text":"invented"}},"valueString":"a",{more}}}"#
            );
            let stored = [
                "Observation.status",
                "Observation.code",
                "Observation.value",
                "Observation.referenceRange[0].high",
            ];
            assert_eq!(turns_of(&text, &stored), Vec::from_iter(named), "{text}");
        }
    }

    #[test]
    fn an_alert_a_device_and_a_directive_that_do_not_stand_are_named() {
        for (kind, status, named) in [
            ("Flag", "active", false),
            ("Flag", "inactive", true),
            ("Flag", "entered-in-error", true),
            ("DeviceUseStatement", "active", false),
            ("DeviceUseStatement", "completed", true),
            ("DeviceUseStatement", "entered-in-error", true),
            ("DeviceUseStatement", "intended", true),
            ("DeviceUseStatement", "stopped", true),
            ("DeviceUseStatement", "on-hold", true),
            ("Consent", "active", false),
            ("Consent", "rejected", true),
            ("Consent", "entered-in-error", true),
        ] {
            let path = format!("{kind}.status");
            let resource = medicine(kind, &[("status", code(status))]);
            let turned = turns(&resource, &[]);
            assert_eq!(turned.contains(&path), named, "{kind} {status}: {turned:?}");
            assert!(
                !turns(&resource, &[&path]).contains(&path),
                "the record holds it: {kind} {status}"
            );
        }
    }

    #[test]
    fn a_report_a_visit_a_plan_and_a_specimen_that_do_not_stand_are_named() {
        let every: [(&str, &[&str], &[&str]); 4] = [
            (
                "DiagnosticReport",
                &["cancelled", "entered-in-error"],
                &[
                    "registered",
                    "partial",
                    "preliminary",
                    "final",
                    "amended",
                    "corrected",
                    "appended",
                    "unknown",
                ],
            ),
            (
                "Encounter",
                &["planned", "cancelled", "entered-in-error"],
                &[
                    "arrived",
                    "triaged",
                    "in-progress",
                    "onleave",
                    "finished",
                    "unknown",
                ],
            ),
            (
                "CarePlan",
                &[
                    "draft",
                    "on-hold",
                    "revoked",
                    "completed",
                    "entered-in-error",
                ],
                &["active", "unknown"],
            ),
            (
                "Specimen",
                &["unsatisfactory", "entered-in-error"],
                &["available", "unavailable"],
            ),
        ];
        let extension =
            r#""modifierExtension":[{"url":"https://example.org/unless","valueCode":"a"}]"#;
        for (kind, turning, standing) in every {
            let path = format!("{kind}.status");
            let sent = |status: &str| format!(r#"{{"resourceType":"{kind}","status":"{status}"}}"#);
            for status in turning {
                assert_eq!(
                    [path.as_str()],
                    turns_of(&sent(status), &[]).as_slice(),
                    "{kind} {status}"
                );
                assert!(
                    turns_of(&sent(status), &[&path]).is_empty(),
                    "the record holds it: {kind} {status}"
                );
            }
            for status in standing {
                assert!(turns_of(&sent(status), &[]).is_empty(), "{kind} {status}");
            }
            assert_eq!(
                [format!("{kind}.modifierExtension[0]")],
                turns_of(&format!(r#"{{"resourceType":"{kind}",{extension}}}"#), &[]).as_slice(),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_plan_that_is_only_proposed_is_named() {
        for (intent, named) in [
            ("plan", false),
            ("order", false),
            ("proposal", true),
            ("option", true),
        ] {
            let text = format!(r#"{{"resourceType":"CarePlan","intent":"{intent}"}}"#);
            assert_eq!(
                turns_of(&text, &[]) == ["CarePlan.intent"],
                named,
                "{intent}"
            );
        }
    }

    // The record has one place for the status of a document and of its report.
    #[test]
    fn a_report_whose_status_its_document_gave_the_record_is_not_named() {
        let read = |text: &str| -> Value { serde_json::from_str(text).expect("JSON") };
        let report = read(r#"{"resourceType":"DiagnosticReport","status":"cancelled"}"#);
        for (status, stored, named) in [
            ("cancelled", "Composition.status", 0),
            ("cancelled", "Composition.title", 1),
            ("final", "Composition.status", 1),
        ] {
            let document = read(&format!(
                r#"{{"resourceType":"Composition","status":"{status}"}}"#
            ));
            let entry = |_: &str| Some((1, &report));
            let arrived = [
                Arrival::of_own(stored),
                Arrival::of_another("DiagnosticReport/1", "DiagnosticReport.code"),
            ];
            let found = turned(&document, &entry, (&arrived, &[]));
            assert_eq!(named, found.len(), "{status}, {stored}: {found:?}");
        }
    }

    #[test]
    fn a_status_in_words_is_named_and_a_reason_for_none_is_not() {
        for (extension, named) in [
            (
                r#"{"url":"https://ferrobridge.eu/fhir/StructureDefinition/recorded-value",
                    "valueCodeableConcept":{"text":"Over"}}"#,
                true,
            ),
            (
                r#"{"url":"http://hl7.org/fhir/StructureDefinition/data-absent-reason",
                    "valueCode":"unknown"}"#,
                false,
            ),
        ] {
            let text = format!(
                r#"{{"resourceType":"Flag","_status":{{"extension":[{extension}]}},
                    "code":{{"text":"invented"}}}}"#
            );
            let turned = turns_of(&text, &["Flag.code"]);
            assert_eq!(turned == ["Flag.status"], named, "{text}: {turned:?}");
        }
    }

    #[test]
    fn an_illness_that_ended_is_named() {
        for (kind, status, named) in [
            ("Condition", r#""coding":[{"code":"resolved"}]"#, true),
            ("Condition", r#""coding":[{"code":"inactive"}]"#, true),
            ("Condition", r#""coding":[{"code":"remission"}]"#, true),
            ("Condition", r#""coding":[{"code":"active"}]"#, false),
            ("Condition", r#""coding":[{"code":"relapse"}]"#, false),
            ("Condition", r#""text":"Over""#, true),
            (
                "AllergyIntolerance",
                r#""coding":[{"code":"resolved"}]"#,
                true,
            ),
            (
                "AllergyIntolerance",
                r#""coding":[{"code":"active"}]"#,
                false,
            ),
        ] {
            let text = format!(
                r#"{{"resourceType":"{kind}","code":{{"text":"invented"}},
                    "clinicalStatus":{{{status}}}}}"#
            );
            let turned = turns_of(&text, &[&format!("{kind}.code")]);
            let path = format!("{kind}.clinicalStatus");
            assert_eq!(turned == [path], named, "{text}: {turned:?}");
        }
    }

    #[test]
    fn a_code_of_another_system_never_says_that_an_entry_stands() {
        let ours = "http://terminology.hl7.org/CodeSystem/condition-clinical";
        let foreign = r#"{"system":"urn:local","code":"R"}"#;
        for (status, named) in [
            (format!(r#""coding":[{foreign}],"text":"Resolved""#), true),
            (format!(r#""coding":[{foreign}]"#), true),
            (r#""coding":[{"display":"Resolved"}]"#.to_owned(), true),
            (
                r#""coding":[{"system":"urn:local","code":"active"}],"text":"Over""#.to_owned(),
                true,
            ),
            (
                format!(r#""coding":[{foreign},{{"system":"{ours}","code":"active"}}]"#),
                false,
            ),
            (
                format!(r#""coding":[{{"system":"{ours}","code":"recurrence"}}],"text":"Back""#),
                false,
            ),
            (
                format!(r#""coding":[{foreign},{{"system":"{ours}","code":"resolved"}}]"#),
                true,
            ),
        ] {
            let text = format!(
                r#"{{"resourceType":"Condition","code":{{"text":"invented"}},
                    "clinicalStatus":{{{status}}}}}"#
            );
            let turned = turns_of(&text, &["Condition.code"]);
            assert_eq!(
                turned == ["Condition.clinicalStatus"],
                named,
                "{text}: {turned:?}"
            );
        }
        for (kind, status, named) in [
            ("Condition", "confirmed", false),
            ("Condition", "unconfirmed", true),
            ("AllergyIntolerance", "confirmed", false),
            ("AllergyIntolerance", "unconfirmed", false),
            ("AllergyIntolerance", "SYNTHETIC-7", true),
        ] {
            let text = format!(
                r#"{{"resourceType":"{kind}","code":{{"text":"invented"}},
                    "verificationStatus":{{"coding":[{{"code":"{status}"}}]}}}}"#
            );
            let turned = turns_of(&text, &[&format!("{kind}.code")]);
            let path = format!("{kind}.verificationStatus");
            assert_eq!(turned == [path], named, "{text}: {turned:?}");
        }
    }
}
