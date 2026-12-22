// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The structures a map reads and writes: what an element of a type is,
//! from the FHIR R4 element table or from a logical model's
//! `StructureDefinition`.
//!
//! A logical model is a `StructureDefinition` with `kind = logical`
//! (FHIR R4 structuredefinition.html); its elements are read from the
//! snapshot, or the differential when it has none, and an element that
//! defines children (a `BackboneElement`, an `Element` or no type) is a type
//! of its own named by its element path below the model's type.

use std::collections::BTreeMap;

use fhir_types::codec::Value;
use fhir_types::schema::Schemas;

/// What one element of a type is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementDef {
    /// The JSON member name the element is written as.
    pub member: String,
    /// Whether it repeats.
    pub many: bool,
    /// The type of a value of it, when it has exactly one.
    pub type_name: Option<String>,
}

/// The structures one map knows.
pub trait Structures: std::fmt::Debug + Send + Sync {
    /// Returns the element `element` of `type_name`, `None` when the type
    /// has no such element or is unknown.
    fn element(&self, type_name: &str, element: &str) -> Option<ElementDef>;

    /// Returns whether `type_name` is a resource type.
    fn is_resource(&self, type_name: &str) -> bool;

    /// Returns whether `type_name` is a primitive type.
    fn is_primitive(&self, type_name: &str) -> bool;

    /// Returns each typed form of the choice element `element` of
    /// `type_name`, none when it is no choice element.
    fn choices(&self, _type_name: &str, _element: &str) -> Vec<ElementDef> {
        Vec::new()
    }
}

/// The FHIR R4 element table.
#[derive(Debug, Clone, Copy)]
pub struct R4;

impl Structures for R4 {
    fn element(&self, type_name: &str, element: &str) -> Option<ElementDef> {
        let schemas: &Schemas = &fhir_types::r4::schema::SCHEMAS;
        let schema = schemas.type_of(type_name)?;
        if let Some(field) = schema.fields.iter().find(|field| field.name == element) {
            let type_name = match field.types {
                [single] => Some(child_type(single, field.path)),
                _ => field.content_reference.map(str::to_owned),
            };
            return Some(ElementDef {
                member: element.to_owned(),
                many: field.many,
                type_name,
            });
        }
        // NOTE: R4 json.html §2.6.2.1; a choice element is written as its stem and its type's name.
        schema.fields.iter().find_map(|field| {
            let suffix = element.strip_prefix(field.name)?;
            let chosen = field.types.iter().find(|ty| upper_first(ty) == suffix)?;
            Some(ElementDef {
                member: element.to_owned(),
                many: field.many,
                type_name: Some((*chosen).to_owned()),
            })
        })
    }

    fn is_resource(&self, type_name: &str) -> bool {
        fhir_types::r4::schema::SCHEMAS.is_resource(type_name)
    }

    fn is_primitive(&self, type_name: &str) -> bool {
        fhir_types::r4::schema::SCHEMAS
            .primitive_base_of(type_name)
            .is_some()
    }

    fn choices(&self, type_name: &str, element: &str) -> Vec<ElementDef> {
        // NOTE: R4 json.html §2.6.2.1; a choice element is written as its stem and its type's name.
        let schemas: &Schemas = &fhir_types::r4::schema::SCHEMAS;
        let Some(field) = schemas
            .type_of(type_name)
            .and_then(|schema| schema.fields.iter().find(|field| field.name == element))
        else {
            return Vec::new();
        };
        field
            .choices()
            .map(|form| ElementDef {
                member: format!("{element}{}", form.suffix),
                many: field.many,
                type_name: Some(form.code.to_owned()),
            })
            .collect()
    }
}

/// Returns the type a value of an element with the type code `code` at
/// `path` has: the element path for a backbone element.
fn child_type(code: &str, path: &str) -> String {
    if code == "BackboneElement" || code == "Element" {
        path.to_owned()
    } else {
        code.to_owned()
    }
}

/// Returns `text` with its first letter in upper case.
fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The FHIR primitive type codes, which a logical model may name by URL.
const PRIMITIVES: [&str; 20] = [
    "base64Binary",
    "boolean",
    "canonical",
    "code",
    "date",
    "dateTime",
    "decimal",
    "id",
    "instant",
    "integer",
    "markdown",
    "oid",
    "positiveInt",
    "string",
    "time",
    "unsignedInt",
    "uri",
    "url",
    "uuid",
    "xhtml",
];

/// One element of a logical model.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LogicalElement {
    many: bool,
    type_name: Option<String>,
}

/// Logical models, by the type name each defines.
///
/// A model with a canonical URL defines the type named by that URL, so a
/// model whose root path is also the name of a FHIR type (the HL7 FHIR to
/// OMOP guide's `Observation` table) stays apart from it; a model with no
/// URL defines the type named by its root path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Logical {
    /// The elements by their type and path below it.
    elements: BTreeMap<String, LogicalElement>,
    /// The type each model defines, by the model's canonical URL.
    types: BTreeMap<String, String>,
}

/// Why a `StructureDefinition` is no logical model the engine reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LogicalError {
    /// The resource is no `StructureDefinition` of `kind` `logical`.
    #[error("the resource is no logical StructureDefinition")]
    NotLogical,
    /// An element has no path.
    #[error("an element of the logical model has no path")]
    NoPath,
}

impl Logical {
    /// Adds the logical model `definition`.
    ///
    /// # Errors
    /// Returns [`LogicalError`] for a resource that is no logical
    /// `StructureDefinition` or has an element without a path.
    pub fn add(&mut self, definition: &Value) -> Result<(), LogicalError> {
        if definition.get("resourceType").and_then(Value::as_str) != Some("StructureDefinition")
            || definition.get("kind").and_then(Value::as_str) != Some("logical")
        {
            return Err(LogicalError::NotLogical);
        }
        let elements = definition
            .get("snapshot")
            .or_else(|| definition.get("differential"))
            .and_then(|view| view.get("element"))
            .and_then(Value::as_array)
            .ok_or(LogicalError::NotLogical)?;
        // NOTE: R4 elementdefinition.html; the first element's path is the root, which names the type.
        let Some(first) = elements.first() else {
            return Ok(());
        };
        let root = first
            .get("path")
            .and_then(Value::as_str)
            .ok_or(LogicalError::NoPath)?;
        let url = definition.get("url").and_then(Value::as_str);
        let key = url.unwrap_or(root);
        for element in elements {
            let path = element
                .get("path")
                .and_then(Value::as_str)
                .ok_or(LogicalError::NoPath)?;
            let path = match path.strip_prefix(root) {
                Some(rest) if rest.is_empty() || rest.starts_with('.') => format!("{key}{rest}"),
                _ => path.to_owned(),
            };
            let many = element
                .get("max")
                .and_then(Value::as_str)
                .is_some_and(|max| max == "*" || max.parse::<u32>().is_ok_and(|max| max > 1));
            let codes: Vec<&str> = element
                .get("type")
                .and_then(Value::as_array)
                .unwrap_or(&[])
                .iter()
                .filter_map(|ty| ty.get("code").and_then(Value::as_str))
                .collect();
            let type_name = match codes.as_slice() {
                [] | ["BackboneElement" | "Element"] => Some(path.clone()),
                [single] => Some((*single).to_owned()),
                _ => None,
            };
            self.elements
                .insert(path, LogicalElement { many, type_name });
        }
        if let Some(url) = url {
            self.types.insert(url.to_owned(), url.to_owned());
        }
        Ok(())
    }

    /// Returns the type the model with the canonical URL `url` defines.
    #[must_use]
    pub fn type_of(&self, url: &str) -> Option<&str> {
        self.types.get(url).map(String::as_str)
    }

    /// Returns whether `type_name` is a type a model with a canonical URL
    /// defines, its own or one of its elements'.
    #[must_use]
    pub fn defines(&self, type_name: &str) -> bool {
        self.types.values().any(|defined| {
            type_name
                .strip_prefix(defined.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        })
    }
}

impl Structures for Logical {
    fn element(&self, type_name: &str, element: &str) -> Option<ElementDef> {
        let found = self.elements.get(&format!("{type_name}.{element}"))?;
        // NOTE: R4 elementdefinition.html; a type code is a URL relative to the FHIR base, or an absolute one.
        let type_name = found.type_name.as_deref().map(|code| {
            if self.defines(code) {
                code.to_owned()
            } else {
                code.rsplit('/').next().unwrap_or(code).to_owned()
            }
        });
        Some(ElementDef {
            member: element.to_owned(),
            many: found.many,
            type_name,
        })
    }

    fn is_resource(&self, _type_name: &str) -> bool {
        false
    }

    fn is_primitive(&self, type_name: &str) -> bool {
        PRIMITIVES.contains(&type_name)
    }
}

/// The logical models a map uses, then the FHIR R4 table.
#[derive(Debug, Clone, Default)]
pub struct Known {
    /// The logical models.
    pub logical: Logical,
}

impl Structures for Known {
    fn element(&self, type_name: &str, element: &str) -> Option<ElementDef> {
        self.logical
            .element(type_name, element)
            .or_else(|| R4.element(type_name, element))
    }

    fn is_resource(&self, type_name: &str) -> bool {
        R4.is_resource(type_name)
    }

    fn is_primitive(&self, type_name: &str) -> bool {
        R4.is_primitive(type_name) || PRIMITIVES.contains(&type_name)
    }

    fn choices(&self, type_name: &str, element: &str) -> Vec<ElementDef> {
        R4.choices(type_name, element)
    }
}
