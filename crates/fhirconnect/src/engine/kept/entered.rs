// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The types of the resources a program reads through a reference.

use crate::resolve::program::Program;
use crate::resolve::program::binding::ResourceType;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;

/// Returns the type of each resource `program` reads through a reference.
#[must_use]
pub fn entered(program: &Program) -> Vec<&ResourceType> {
    let mut entered = Vec::new();
    enters(program.mappings(), &mut entered);
    entered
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
