// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The FHIR R4 constraints a value and an element are held to before they
//! enter the Bundle.
//!
//! Two constraints decide whether a resource decodes: the lexical form of
//! each primitive (<https://hl7.org/fhir/R4/datatypes.html#primitive>, `url`
//! among them at <https://hl7.org/fhir/R4/datatypes.html#url>) and the
//! minimum cardinality of each element
//! (<https://hl7.org/fhir/R4/elementdefinition.html>, `ElementDefinition.min`).
//! Both are read from `fhir-types`: the lexical forms through its primitive checks, the
//! cardinalities from its element table. Nothing here names a resource or an
//! element.

use std::ops::Bound;

use fhir_types::codec::{DecodeErrorKind, Object, Value};
use fhir_types::r4::primitives::check_value;
use fhir_types::r4::schema::SCHEMAS;
use fhir_types::schema::{FieldSchema, Kind, TypeSchema};

use crate::map::Outcome;

/// The required element whose absence left the `MessageHeader` out, as a
/// clause of the message of [`crate::map::MapError::NoMessageHeader`].
pub(super) fn lacking(dropped: Option<&Outcome>) -> String {
    match dropped {
        Some(Outcome::MissingRequired { required, .. }) => format!(": it lacks {required}"),
        Some(Outcome::Undecodable { .. }) => String::from(": it does not decode as R4"),
        _ => String::new(),
    }
}

/// Checks `value` against the lexical form of the FHIR primitive `code`.
///
/// # Errors
///
/// Returns the decoder's refusal when the value is outside the primitive's
/// lexical form or of the wrong JSON kind.
pub(super) fn lexical(code: &str, value: &Value) -> Result<(), DecodeErrorKind> {
    // NOTE: R4 datatypes.html §Primitive Types: a code naming no primitive (a complex
    // type) states no lexical form, so there is nothing to hold the value to.
    match check_value(code, value) {
        Some(Err(error)) => Err(error.kind),
        Some(Ok(())) | None => Ok(()),
    }
}

/// An element dropped because it lacks an element its definition requires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Dropped {
    /// The instance path of the dropped element, for example
    /// `MessageHeader.destination[0]`.
    pub(super) element: String,
    /// The definition path of the required element it lacks, for example
    /// `MessageHeader.destination.endpoint`.
    pub(super) required: &'static str,
}

/// Drops from `object`, of the type `schema` and at the instance path `at`,
/// every element that lacks one its definition requires, innermost first.
///
/// An element emptied by what it lost is removed with it, since FHIR JSON
/// holds no empty object or array (<https://hl7.org/fhir/R4/json.html>).
/// Returns the definition path of the first required element `object` itself
/// lacks once its elements are pruned, `None` when it lacks none.
pub(super) fn prune(
    object: &mut Object,
    schema: &'static TypeSchema,
    at: &str,
    dropped: &mut Vec<Dropped>,
) -> Option<&'static str> {
    let siblings = object.keys().any(|key| key.starts_with('_'));
    for field in schema.fields {
        match field.kind {
            Kind::Complex(name) => descend(object, field.name, name, at, dropped),
            Kind::Primitive(_) if siblings => {
                descend(object, &format!("_{}", field.name), "Element", at, dropped);
            }
            Kind::Choice(_) if siblings || holds_choice(object, field) => {
                for form in field.choices() {
                    let key = format!("{}{}", field.name, form.suffix);
                    match form.kind {
                        Kind::Complex(name) => descend(object, &key, name, at, dropped),
                        Kind::Primitive(_) => {
                            descend(object, &format!("_{key}"), "Element", at, dropped);
                        }
                        _ => {}
                    }
                }
            }
            Kind::Primitive(_)
            | Kind::Choice(_)
            | Kind::Attribute
            | Kind::Resource
            | Kind::Xhtml => {}
        }
    }
    schema
        .fields
        .iter()
        .find(|field| field.min > 0 && !present(object, field))
        .map(|field| field.path)
}

/// Whether `object` holds a member whose name starts with that of the choice
/// `field`, as each of its forms does.
fn holds_choice(object: &Object, field: &FieldSchema) -> bool {
    object
        .range::<str, _>((Bound::Included(field.name), Bound::Unbounded))
        .next()
        .is_some_and(|(key, _)| key.starts_with(field.name))
}

/// Whether `object` carries `field`: its member, for a choice the member of
/// any alternative, and for a primitive also its `_` sibling with an
/// extension.
///
/// A primitive with extensions and no value is represented by the `_name`
/// property alone (<https://hl7.org/fhir/R4/json.html#primitive>), and it is
/// present for the element's cardinality.
fn present(object: &Object, field: &FieldSchema) -> bool {
    let carried = |key: &str, kind: Kind| {
        object.contains_key(key)
            || (matches!(kind, Kind::Primitive(_)) && extended(object.get(&format!("_{key}"))))
    };
    match field.kind {
        Kind::Choice(_) => field
            .choices()
            .any(|form| carried(&format!("{}{}", field.name, form.suffix), form.kind)),
        kind => carried(field.name, kind),
    }
}

/// Whether a primitive's `_` sibling, one object or an array of them, holds
/// at least one extension.
fn extended(sibling: Option<&Value>) -> bool {
    let holds = |value: &Value| {
        value
            .get("extension")
            .and_then(Value::as_array)
            .is_some_and(|extensions| !extensions.is_empty())
    };
    match sibling {
        Some(Value::Array(items)) => items.iter().any(holds),
        Some(value) => holds(value),
        None => false,
    }
}

/// Prunes the member `key` of `object`, of the complex type `type_name`,
/// dropping each occurrence that lacks a required element.
///
/// A dropped occurrence of a primitive's `_` sibling becomes `null`, so the
/// sibling array stays aligned with the values
/// (<https://hl7.org/fhir/R4/json.html>, §Primitive Types).
fn descend(object: &mut Object, key: &str, type_name: &str, at: &str, dropped: &mut Vec<Dropped>) {
    let Some(value) = object.get_mut(key) else {
        return;
    };
    let Some(schema) = SCHEMAS.type_named(type_name) else {
        return;
    };
    let remove = match value {
        Value::Object(child) => {
            let path = format!("{at}.{key}");
            match prune(child, schema, &path, dropped) {
                Some(required) => {
                    dropped.push(Dropped {
                        element: path,
                        required,
                    });
                    true
                }
                None => child.is_empty(),
            }
        }
        Value::Array(items) => {
            let taken = core::mem::take(items);
            for (index, mut item) in taken.into_iter().enumerate() {
                let keep = match &mut item {
                    Value::Object(child) => {
                        let path = format!("{at}.{key}[{index}]");
                        match prune(child, schema, &path, dropped) {
                            Some(required) => {
                                dropped.push(Dropped {
                                    element: path,
                                    required,
                                });
                                false
                            }
                            None => !child.is_empty(),
                        }
                    }
                    _ => true,
                };
                if keep {
                    items.push(item);
                } else if key.starts_with('_') {
                    items.push(Value::Null);
                }
            }
            items.iter().all(Value::is_null)
        }
        _ => false,
    };
    if remove {
        object.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::{Dropped, lexical, prune};
    use fhir_types::codec::{DecodeErrorKind, Json, Object, Path, Value};
    use fhir_types::r4::resource::Resource;
    use fhir_types::r4::schema::SCHEMAS;

    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn object(json: &serde_json::Value) -> Object {
        match Value::from_serde_json(json.clone()) {
            Value::Object(object) => object,
            other => panic!("not an object: {other:?}"),
        }
    }

    /// Prunes `json` as a resource and returns what it holds afterwards.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn pruned(json: &serde_json::Value) -> (Object, Vec<Dropped>, Option<&'static str>) {
        let mut document = object(json);
        let resource_type = document
            .get("resourceType")
            .and_then(Value::as_str)
            .map(String::from)
            .expect("a resource type");
        let schema = SCHEMAS.type_named(&resource_type).expect("a resource");
        let mut dropped = Vec::new();
        let incomplete = prune(&mut document, schema, &resource_type, &mut dropped);
        (document, dropped, incomplete)
    }

    fn decodes(document: &Object) -> bool {
        let resource_type = document
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Resource::from_json(document, &mut Path::root(resource_type)).is_ok()
    }

    fn text(value: &str) -> Value {
        Value::String(String::from(value))
    }

    #[test]
    fn an_application_name_with_spaces_is_no_url() {
        assert_eq!(
            lexical("url", &text("North Lab App")),
            Err(DecodeErrorKind::BadValue)
        );
        assert_eq!(lexical("url", &text("urn:oid:1.2.3")), Ok(()));
        assert_eq!(lexical("string", &text("North Lab App")), Ok(()));
        assert_eq!(
            lexical("date", &text("1980-00-00")),
            Err(DecodeErrorKind::BadValue)
        );
        assert_eq!(lexical("xhtml", &text("<div/>")), Ok(()));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_destination_without_its_endpoint_is_dropped() {
        let (document, dropped, incomplete) = pruned(&serde_json::json!({
            "resourceType": "MessageHeader",
            "eventCoding": {"code": "R01"},
            "source": {"endpoint": "urn:oid:1.2.3"},
            "destination": [{"name": "EHR"}, {"endpoint": "urn:oid:1.2.4"}],
        }));
        assert_eq!(incomplete, None);
        assert_eq!(
            dropped,
            vec![Dropped {
                element: String::from("MessageHeader.destination[0]"),
                required: "MessageHeader.destination.endpoint",
            }]
        );
        assert_eq!(
            document
                .get("destination")
                .and_then(Value::as_array)
                .map(<[Value]>::len),
            Some(1)
        );
        assert!(decodes(&document));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_address_extension_without_its_url_is_dropped() {
        let (document, dropped, incomplete) = pruned(&serde_json::json!({
            "resourceType": "Patient",
            "address": [{"city": "Northtown", "extension": [{"valueCode": "H"}]}],
        }));
        assert_eq!(incomplete, None);
        assert_eq!(
            dropped,
            vec![Dropped {
                element: String::from("Patient.address[0].extension[0]"),
                required: "Extension.url",
            }]
        );
        assert!(document.contains_key("address"));
        assert!(decodes(&document));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_provenance_agent_without_who_is_dropped_and_leaves_the_provenance_incomplete() {
        let (_, dropped, incomplete) = pruned(&serde_json::json!({
            "resourceType": "Provenance",
            "target": [{"reference": "urn:uuid:00000000-0000-0000-0000-000000000001"}],
            "recorded": "2026-09-25T14:30:00+02:00",
            "agent": [{"type": {"text": "author"}}],
        }));
        assert_eq!(
            dropped,
            vec![Dropped {
                element: String::from("Provenance.agent[0]"),
                required: "Provenance.agent.who",
            }]
        );
        assert_eq!(incomplete, Some("Provenance.agent"));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_message_header_without_its_source_is_incomplete() {
        let (_, dropped, incomplete) = pruned(&serde_json::json!({
            "resourceType": "MessageHeader",
            "eventCoding": {"code": "R01"},
            "source": {"name": "North Lab App"},
        }));
        assert_eq!(
            dropped,
            vec![Dropped {
                element: String::from("MessageHeader.source"),
                required: "MessageHeader.source.endpoint",
            }]
        );
        assert_eq!(incomplete, Some("MessageHeader.source"));
    }

    // NOTE: HL7 R4 JSON §Primitive Types: a primitive with extensions and no value is the
    // `_name` property alone, so `_endpoint` holding a data-absent-reason is the endpoint.
    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_endpoint_carried_only_by_its_extension_is_present() {
        let (document, dropped, incomplete) = pruned(&serde_json::json!({
            "resourceType": "MessageHeader",
            "eventCoding": {"code": "R01"},
            "source": {"_endpoint": {"extension": [{
                "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
                "valueCode": "unknown",
            }]}},
        }));
        assert_eq!(incomplete, None);
        assert_eq!(dropped, Vec::new());
        assert!(
            document
                .get("source")
                .and_then(|source| source.get("_endpoint"))
                .is_some(),
            "{document:?}"
        );
        assert!(decodes(&document));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn an_endpoint_sibling_with_no_extension_is_missing() {
        let (_, dropped, incomplete) = pruned(&serde_json::json!({
            "resourceType": "MessageHeader",
            "eventCoding": {"code": "R01"},
            "source": {"name": "North Lab App", "_endpoint": {"extension": []}},
        }));
        assert_eq!(
            dropped,
            vec![Dropped {
                element: String::from("MessageHeader.source"),
                required: "MessageHeader.source.endpoint",
            }]
        );
        assert_eq!(incomplete, Some("MessageHeader.source"));
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_dropped_primitive_extension_keeps_the_sibling_array_aligned() {
        let (document, dropped, incomplete) = pruned(&serde_json::json!({
            "resourceType": "Patient",
            "name": [{
                "given": ["Ann", "Bea"],
                "_given": [{"extension": [{"url": "urn:x", "valueCode": "A"}]}, {"extension": [{"valueCode": "B"}]}],
            }],
        }));
        assert_eq!(incomplete, None);
        assert_eq!(dropped.len(), 1);
        let siblings = document
            .get("name")
            .and_then(Value::as_array)
            .and_then(<[Value]>::first)
            .and_then(|name| name.get("_given"))
            .and_then(Value::as_array)
            .map(|items| items.iter().map(Value::is_null).collect::<Vec<_>>());
        assert_eq!(siblings, Some(vec![false, true]));
        assert!(decodes(&document));
    }
}
