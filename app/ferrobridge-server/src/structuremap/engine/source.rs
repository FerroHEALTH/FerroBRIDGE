// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The source statement of a rule: the occurrences it selects from its
//! context, filtered by type, cardinality, list option, `where` and `check`
//! (FHIR R5 §7.8.0.8.1).

use fhir_types::codec::Value;

use super::{Bound, Held, MapError, Run, Scope, Selected, System, of_type};
use crate::structuremap::expression::holds;
use crate::structuremap::model::Structures;
use crate::structuremap::syntax::{Source, SourceListMode};

impl Run<'_> {
    /// Selects the occurrences `source` reads in `scope`.
    pub(super) fn select(
        &self,
        source: &Source,
        scope: &Scope,
        rule: &str,
    ) -> Result<Vec<Selected>, MapError> {
        let bound = scope
            .get(&source.context)
            .ok_or_else(|| MapError::UnknownVariable(source.context.clone()))?;
        let held = match bound {
            Bound::Source(held) => held.clone(),
            Bound::Target(_) => {
                let (value, type_name) = self.value_of(bound);
                Held::of(value, type_name)
            }
        };
        // NOTE: R5 §7.8.0.8.1; `where` and `check` are evaluated on the context, the variable read.
        let context = (held.value.clone(), held.type_name.clone());
        let mut items = match &source.element {
            None => vec![held],
            Some(element) => self.children(&held, element),
        };
        if let Some(wanted) = &source.type_name {
            // NOTE: R5 §7.8.0.8.1; "only elements that have the specified type are selected".
            items.retain(|item| of_type(&item.value, item.type_name.as_deref(), wanted));
        }
        if let Some((min, max)) = source.cardinality {
            let count = u32::try_from(items.len()).unwrap_or(u32::MAX);
            if count < min || max.is_some_and(|max| count > max) {
                return Err(MapError::Cardinality(rule.to_owned()));
            }
        }
        if items.is_empty()
            && let Some(default) = &source.default
        {
            items = self
                .evaluate(&default.0, None, scope)?
                .into_iter()
                .take(1)
                .map(|value| Held::of(value, source.type_name.clone()))
                .collect();
        }
        let length = items.len();
        items = match source.list_mode {
            Some(SourceListMode::First) => items.into_iter().take(1).collect(),
            Some(SourceListMode::NotFirst) => items.into_iter().skip(1).collect(),
            Some(SourceListMode::Last) => {
                items.into_iter().skip(length.saturating_sub(1)).collect()
            }
            Some(SourceListMode::NotLast) => {
                items.into_iter().take(length.saturating_sub(1)).collect()
            }
            Some(SourceListMode::OnlyOne) if length > 1 => {
                return Err(MapError::OnlyOne(rule.to_owned()));
            }
            Some(SourceListMode::OnlyOne) | None => items,
        };
        let mut selected = Vec::new();
        for item in items {
            let scoped = match &source.variable {
                Some(variable) => scope.with(variable, Bound::Source(item.clone())),
                None => scope.clone(),
            };
            let focus = || Some((&context.0, context.1.clone()));
            if let Some(condition) = &source.condition
                && !holds(
                    &condition.0,
                    &self.evaluate(&condition.0, focus(), &scoped)?,
                )?
            {
                continue;
            }
            if let Some(check) = &source.check
                && !holds(&check.0, &self.evaluate(&check.0, focus(), &scoped)?)?
            {
                return Err(MapError::Check(rule.to_owned()));
            }
            selected.push((source.variable.clone(), item));
        }
        Ok(selected)
    }

    /// Returns the occurrences of the element `element` of `parent`, each
    /// with its type.
    fn children(&self, parent: &Held, element: &str) -> Vec<Held> {
        let structures = &self.engine.structures;
        let choices = parent
            .type_name
            .as_deref()
            .map_or_else(Vec::new, |type_name| structures.choices(type_name, element));
        if !choices.is_empty() {
            // NOTE: R5 §7.8.0.8.1 with R4 json.html §2.6.2.1; a choice element is read from each typed member.
            return choices
                .into_iter()
                .flat_map(|form| occurrences(parent.value.get(&form.member), form.type_name))
                .collect();
        }
        let child = parent
            .type_name
            .as_deref()
            .and_then(|type_name| structures.element(type_name, element))
            .and_then(|definition| definition.type_name);
        let system = system_of(parent, element);
        occurrences(parent.value.get(element), child)
            .into_iter()
            .map(|held| Held {
                system: system.clone(),
                ..held
            })
            .collect()
    }
}

/// Returns each value of `member`, an absent or null member none.
fn occurrences(member: Option<&Value>, type_name: Option<String>) -> Vec<Held> {
    match member {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| Held::of(value.clone(), type_name.clone()))
            .collect(),
        Some(value) => vec![Held::of(value.clone(), type_name)],
    }
}

/// Returns the code system of the `code` element of `parent`: the `system`
/// of a `Coding` (with its `version`) or of a `Quantity`.
fn system_of(parent: &Held, element: &str) -> Option<System> {
    // NOTE: R4 datatypes.html Coding and Quantity; `system` identifies the terminology a `code` belongs to.
    if element != "code" || !matches!(parent.type_name.as_deref(), Some("Coding" | "Quantity")) {
        return None;
    }
    let text = |name: &str| parent.value.get(name).and_then(Value::as_str);
    Some(System {
        uri: text("system")?.to_owned(),
        version: text("version").map(str::to_owned),
        selected: parent.value.get("userSelected") == Some(&Value::Bool(true)),
    })
}
