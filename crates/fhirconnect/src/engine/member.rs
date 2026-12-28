// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a resource of a request says of the party it is.
//!
//! A `urn:uuid` or a `#id` names a resource that travels with the request
//! (<https://hl7.org/fhir/R4/bundle.html#references>), and nobody can ask for
//! it once the request is gone. The record then holds what the resource says
//! of the party, its name and its identifier, which are what a logical
//! reference of FHIR R4 carries
//! (<https://hl7.org/fhir/R4/references.html#logical>). No specification
//! governs the choice of either: our own design.

use fhir_types::codec::Value;

/// The parts of a `HumanName`, in the order they are read out.
const NAME_PARTS: [&str; 4] = ["prefix", "given", "family", "suffix"];

/// The uses of a `HumanName`, the one a person is named by first. A name of
/// another use, or of none stated, stands at [`UNRANKED`]. R4 holds a maiden
/// name under `old` (<https://hl7.org/fhir/R4/valueset-name-use.html>).
const NAME_USES: [(&str, u8); 7] = [
    ("official", 0),
    ("usual", 1),
    ("temp", 3),
    ("nickname", 4),
    ("anonymous", 5),
    ("maiden", 6),
    ("old", 7),
];

/// Where a name that states no use stands among [`NAME_USES`].
const UNRANKED: u8 = 2;

/// The uses of an identifier that is not the current one (R4 `Identifier.use`).
const NOT_CURRENT: [&str; 2] = ["old", "temp"];

/// Whether `literal` names a resource of the request and none of a server.
#[must_use]
pub fn is_of_request(literal: &str) -> bool {
    ["#", "urn:uuid:", "urn:oid:"]
        .iter()
        .any(|start| literal.starts_with(start))
}

/// Returns the name `resource` gives the party it is: the name of an
/// organisation, the first name of a device, or the name of a person in full, the
/// official one first and a maiden or an old one last.
#[must_use]
pub fn name_of(resource: &Value) -> Option<String> {
    if let Some(names) = resource.get("deviceName").and_then(Value::as_array) {
        return names
            .iter()
            .filter_map(|one| one.get("name").and_then(Value::as_str))
            .find_map(filled)
            .map(String::from);
    }
    match resource.get("name")? {
        Value::String(name) => filled(name).map(String::from),
        Value::Array(names) => names
            .iter()
            .filter_map(|name| Some((standing(name), whole(name)?)))
            .min_by_key(|&(standing, _)| standing)
            .map(|(_, name)| name),
        _ => None,
    }
}

/// Returns where `name`, a `HumanName`, stands among the names of a person.
fn standing(name: &Value) -> u8 {
    let used = name.get("use").and_then(Value::as_str);
    NAME_USES
        .iter()
        .find(|&&(one, _)| Some(one) == used)
        .map_or(UNRANKED, |&(_, standing)| standing)
}

/// Returns the first identifier in use that `resource` gives the party it is,
/// or the first one when none is.
#[must_use]
pub fn identifier_of(resource: &Value) -> Option<&Value> {
    let valued = || {
        resource
            .get("identifier")
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .filter(|one| {
                one.get("value")
                    .and_then(Value::as_str)
                    .and_then(filled)
                    .is_some()
            })
    };
    valued()
        .find(|one| {
            one.get("use")
                .and_then(Value::as_str)
                .is_none_or(|used| !NOT_CURRENT.contains(&used))
        })
        .or_else(|| valued().next())
}

/// Returns `name`, a `HumanName`, in full: its `text`, or else its parts.
fn whole(name: &Value) -> Option<String> {
    if let Some(text) = name.get("text").and_then(Value::as_str).and_then(filled) {
        return Some(String::from(text));
    }
    let parts: Vec<&str> = NAME_PARTS
        .iter()
        .filter_map(|part| name.get(part))
        .flat_map(|part| match part {
            Value::Array(entries) => entries.as_slice(),
            single => core::slice::from_ref(single),
        })
        .filter_map(|part| part.as_str().and_then(filled))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Returns `text` without the space around it, `None` when nothing is left.
fn filled(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty())
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
mod tests {
    use fhir_types::codec::Value;

    use super::identifier_of;
    use super::name_of;

    fn resource(value: serde_json::Value) -> Value {
        Value::from_serde_json(value)
    }

    #[test]
    fn a_person_is_named_in_full_and_by_a_maiden_or_old_name_only_where_no_other_stands() {
        for (name, named) in [
            (
                serde_json::json!([
                    { "use": "old", "family": "Former" },
                    { "prefix": ["Dr"], "given": ["Dana", "Eva"], "family": "Synthetic" }
                ]),
                Some("Dr Dana Eva Synthetic"),
            ),
            (
                serde_json::json!([{ "text": "D. Synthetic", "family": "Synthetic" }]),
                Some("D. Synthetic"),
            ),
            (
                serde_json::json!("Synthetic Laboratory"),
                Some("Synthetic Laboratory"),
            ),
            (
                serde_json::json!([
                    { "use": "maiden", "family": "Former" },
                    { "use": "nickname", "text": "Dee" },
                    { "use": "official", "family": "Synthetic" }
                ]),
                Some("Synthetic"),
            ),
            (
                serde_json::json!([
                    { "use": "nickname", "text": "Dee" },
                    { "family": "Synthetic" }
                ]),
                Some("Synthetic"),
            ),
            (
                serde_json::json!([{ "use": "maiden", "family": "Former" }]),
                Some("Former"),
            ),
            (serde_json::json!([{ "use": "official" }]), None),
        ] {
            let party = resource(serde_json::json!({ "name": name }));
            assert_eq!(named, name_of(&party).as_deref());
        }
    }

    #[test]
    fn a_device_is_named_by_the_first_name_it_has() {
        let device = resource(serde_json::json!({
            "resourceType": "Device",
            "deviceName": [
                { "name": " ", "type": "model-name" },
                { "name": "Synthetic Generator", "type": "user-friendly-name" }
            ]
        }));
        assert_eq!(Some("Synthetic Generator"), name_of(&device).as_deref());
    }

    #[test]
    fn an_identifier_in_use_goes_before_an_old_one_and_one_without_a_value_is_none() {
        let party = resource(serde_json::json!({ "identifier": [
            { "system": "urn:oid:2.999.1" },
            { "use": "old", "value": "N-0" },
            { "value": "N-1" }
        ] }));
        assert_eq!(
            Some("N-1"),
            identifier_of(&party)
                .and_then(|one| one.get("value"))
                .and_then(Value::as_str)
        );
    }
}
