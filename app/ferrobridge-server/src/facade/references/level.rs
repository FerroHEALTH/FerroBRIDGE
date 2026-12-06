// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One level of the reference walk: the literals it fetches, and what their
//! fetches hold for the next level.

use std::collections::BTreeSet;

use fhir_types::codec::Value;

use crate::facade::Facade;
use crate::facade::references::literal::Target;
use crate::facade::references::literal::references_in;
use crate::facade::references::literal::target;
use crate::facade::references::literal::type_of;
use crate::facade::references::{Reason, Resolved, skip};

/// The literals of `frontier` one level of the walk fetches, each with its
/// target: a contained reference, one in `answered` and one already tried
/// are passed over, a type outside `wanted` too, and a wanted literal with
/// no target is recorded in `resolved` as skipped.
pub(super) fn pending(
    facade: &Facade,
    frontier: Vec<String>,
    answered: &BTreeSet<String>,
    wanted: &BTreeSet<String>,
    tried: &mut BTreeSet<String>,
    resolved: &mut Resolved,
) -> Vec<(String, Target)> {
    let mut pending = Vec::new();
    for literal in frontier {
        if literal.starts_with('#') || answered.contains(&literal) || !tried.insert(literal.clone())
        {
            continue;
        }
        let target = match target(&literal, facade.references(), &facade.settings().base_url) {
            Ok(target) => target,
            Err(reason) => {
                if type_of(&literal).is_some_and(|kind| wanted.contains(&kind)) {
                    skip(resolved, literal, reason, "-");
                }
                continue;
            }
        };
        let kind = match target {
            Target::Local {
                ref resource_type, ..
            }
            | Target::Remote {
                ref resource_type, ..
            } => resource_type.clone(),
        };
        if !wanted.contains(&kind) {
            continue;
        }
        pending.push((literal, target));
    }
    pending
}

/// Records each of `fetched` in `resolved`, held or skipped, and returns the
/// references the held resources make, the next level's frontier.
pub(super) fn hold(
    fetched: Vec<(String, Target, Result<Value, Reason>)>,
    resolved: &mut Resolved,
) -> Vec<String> {
    let mut next = Vec::new();
    for (literal, target, found) in fetched {
        match found {
            Ok(found) => {
                next.extend(references_in(&found));
                resolved.held.insert(literal, found);
            }
            Err(reason) => {
                let base = match target {
                    Target::Local { .. } => String::from("local"),
                    Target::Remote { base, .. } => base,
                };
                skip(resolved, literal, reason, &base);
            }
        }
    }
    next
}
