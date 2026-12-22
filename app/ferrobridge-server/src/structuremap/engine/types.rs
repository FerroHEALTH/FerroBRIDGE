// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The type a map names in a group's parameters: an alias or a canonical
//! URL of its `uses` section resolved to the logical model it names, or to
//! the resource a source instance is (FHIR R5 §7.8.0.4).

use fhir_types::codec::Value;

use super::MapError;
use crate::structuremap::model::Logical;
use crate::structuremap::syntax::StructureMap;

/// The canonical URL of a core FHIR R4 type's `StructureDefinition`, which
/// ends in the type's name (FHIR R4 structuredefinition.html).
const CORE: &str = "http://hl7.org/fhir/StructureDefinition/";

/// Returns the canonical URL `name` stands for in `map`: the URL of the
/// `uses` entry whose alias or URL it is.
fn url_of<'m>(map: &'m StructureMap, name: &str) -> Option<&'m str> {
    // NOTE: R5 §7.8.0.4; an alias is "a name used for the type inside the mapping language".
    map.uses
        .iter()
        .find(|uses| uses.alias.as_deref() == Some(name) || uses.url == name)
        .map(|uses| uses.url.as_str())
}

/// Returns the type `name` names in `map`: the logical model its URL names,
/// the core type a core URL names, or `name` itself.
pub(super) fn declared(map: &StructureMap, logical: &Logical, name: &str) -> String {
    let url = url_of(map, name).unwrap_or(name);
    if let Some(model) = logical.type_of(url) {
        return model.to_owned();
    }
    url.strip_prefix(CORE)
        .filter(|_| url != name)
        .map_or_else(|| name.to_owned(), str::to_owned)
}

/// Returns the type of the source instance `value` that a group declares
/// as `declared`: a logical model's type, or for a resource the type its
/// `resourceType` names, which a core type's URL must match.
///
/// A profile constrains a resource type without renaming it (R5 §7.8.0.4,
/// "constraints on those"), so a profiled source is typed as the resource
/// it is; the profile's own rules are the validator's to hold.
pub(super) fn source(
    map: &StructureMap,
    logical: &Logical,
    declared_type: Option<&str>,
    value: &Value,
) -> Result<Option<String>, MapError> {
    let Some(name) = declared_type else {
        return Ok(None);
    };
    let resolved = declared(map, logical, name);
    if logical.defines(&resolved) {
        return Ok(Some(resolved));
    }
    let Some(found) = value.get("resourceType").and_then(Value::as_str) else {
        return Ok(Some(resolved));
    };
    let core = url_of(map, name)
        .and_then(|url| url.strip_prefix(CORE))
        .or_else(|| (url_of(map, name).is_none()).then_some(resolved.as_str()));
    match core {
        Some(expected) if expected != found => Err(MapError::SourceType {
            declared: expected.to_owned(),
            found: found.to_owned(),
        }),
        _ => Ok(Some(found.to_owned())),
    }
}
