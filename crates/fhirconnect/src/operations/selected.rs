// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The program one `$toopenehr` call runs, and the resource of the Bundle that it maps.

use fhir_types::codec::Object;
use fhir_types::codec::Value;

use crate::operations::error::OperationError;
use crate::operations::programs::ProgramSet;
use crate::resolve::program::Program;
use crate::resolve::program::binding::TemplateId;
use crate::resolve::select::select_by_profile;
use crate::resolve::select::select_by_template;

/// Records `value` in `seen` when it is not there already.
fn record(seen: &mut Vec<String>, value: String) {
    if !seen.contains(&value) {
        seen.push(value);
    }
}

/// Returns the program one `$toopenehr` call runs.
pub(super) fn select<'set>(
    programs: &'set ProgramSet,
    entries: &[Object],
    template: Option<&TemplateId>,
) -> Result<&'set Program, OperationError> {
    let claimed = profiles(entries);
    if claimed.is_empty() {
        let pinned = template.ok_or(OperationError::Select {
            source: crate::resolve::select::SelectError::NoMatch {
                wanted: String::from("a bundle that claims no profile and pins no template"),
            },
        })?;
        return select_by_template(programs.programs(), pinned)
            .map(AsRef::as_ref)
            .map_err(|source| OperationError::Select { source });
    }
    select_by_profile(programs.programs(), &claimed, template)
        .map(AsRef::as_ref)
        .map_err(|source| OperationError::Select { source })
}

/// Returns every profile the Bundle's resources claim, in entry order.
///
/// A FHIR instance names the profiles it claims in `meta.profile`
/// (<https://hl7.org/fhir/R4/resource.html#Meta>); a Bundle carries its
/// resources, so the claimed set is the union over its entries.
fn profiles(entries: &[Object]) -> Vec<String> {
    let mut claimed: Vec<String> = Vec::new();
    for object in entries {
        let Some(Value::Array(listed)) = object.get("meta").and_then(|meta| meta.get("profile"))
        else {
            continue;
        };
        for entry in listed {
            if let Value::String(url) = entry {
                record(&mut claimed, url.clone());
            }
        }
    }
    claimed
}

/// Returns the one resource of the mapped type the Bundle carries.
pub(super) fn mapped_resource(
    entries: &[Object],
    program: &Program,
) -> Result<Value, OperationError> {
    let wanted = program.resource().as_str();
    let found: Vec<&Object> = entries
        .iter()
        .filter(|object| {
            matches!(object.get("resourceType"), Some(Value::String(name)) if name == wanted)
        })
        .collect();
    match *found.as_slice() {
        [only] => Ok(Value::Object(only.clone())),
        [] => Err(OperationError::NoSubjectResource {
            resource: String::from(wanted),
            context: String::from(program.context().as_str()),
        }),
        // NOTE: rest/input/fsh/operations/ToOpenEhr.fsh gives the `composition` output
        // `max = "1"`, so a Bundle that splits into several compositions is refused here.
        ref several => Err(OperationError::SeveralSubjectResources {
            resource: String::from(wanted),
            count: several.len(),
        }),
    }
}
