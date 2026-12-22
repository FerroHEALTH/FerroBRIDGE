// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One rule applied once per combination of its sources' selected
//! occurrences: its targets, then the rules or the group that depend on it
//! (FHIR R5 §7.8.0.8).

use std::collections::BTreeMap;

use fhir_types::codec::Value;

use super::{Bound, DEPTH, Held, MapError, Place, Run, Scope, product, transform};
use crate::structuremap::model::Structures;
use crate::structuremap::syntax::{Dependent, Param, Rule, TargetListMode};

impl Run<'_> {
    /// Applies `rule` in `scope`.
    pub(super) fn rule(
        &mut self,
        rule: &Rule,
        scope: &Scope,
        depth: usize,
    ) -> Result<(), MapError> {
        if depth > DEPTH {
            return Err(MapError::Depth);
        }
        let name = rule.name.clone().unwrap_or_default();
        let mut selections = Vec::new();
        for source in &rule.sources {
            selections.push(self.select(source, scope, &name)?);
        }
        let combinations = product(&selections);
        let simple = simple_form(rule);
        let mut shared: BTreeMap<usize, Place> = BTreeMap::new();
        let count = combinations.len();
        for (position, combination) in combinations.into_iter().enumerate() {
            let mut inner = scope.clone();
            for (variable, held) in &combination {
                if let Some(variable) = variable {
                    inner = inner.with(variable, Bound::Source(held.clone()));
                }
            }
            if let (true, Some((_, held))) = (simple, combination.first()) {
                self.simple(rule, &inner, &held.value, held.type_name.as_deref(), depth)?;
                continue;
            }
            let inner = self.targets(rule, inner, (position, count), &mut shared)?;
            self.dependent(rule, &inner, depth)?;
        }
        Ok(())
    }

    /// Applies the targets of `rule` to the source combination at `position`
    /// of `count`, binding each target variable in `inner`; a shared or
    /// collated target is created once and bound again from `shared`.
    fn targets(
        &mut self,
        rule: &Rule,
        mut inner: Scope,
        (position, count): (usize, usize),
        shared: &mut BTreeMap<usize, Place>,
    ) -> Result<Scope, MapError> {
        for (index, target) in rule.targets.iter().enumerate() {
            let applies = match target.list_mode {
                Some(TargetListMode::First) => position == 0,
                Some(TargetListMode::Last) => position + 1 == count,
                _ => true,
            };
            if !applies {
                continue;
            }
            let sharing = matches!(
                target.list_mode,
                Some(TargetListMode::Share | TargetListMode::Collate)
            );
            if let (true, Some(place), Some(variable)) =
                (sharing, shared.get(&index), target.variable.as_ref())
            {
                inner = inner.with(variable, Bound::Target(place.clone()));
                continue;
            }
            let bound = self.target(target, &inner)?;
            if let (true, Some(Bound::Target(place))) = (sharing, &bound) {
                shared.insert(index, place.clone());
            }
            if let (Some(variable), Some(bound)) = (&target.variable, bound) {
                inner = inner.with(variable, bound);
            }
        }
        Ok(inner)
    }

    /// Applies what depends on `rule` in `inner`: its nested rules, or the
    /// group it invokes with its parameters bound.
    fn dependent(&mut self, rule: &Rule, inner: &Scope, depth: usize) -> Result<(), MapError> {
        match &rule.dependent {
            Some(Dependent::Rules(rules)) => {
                for nested in rules {
                    self.rule(nested, inner, depth + 1)?;
                }
            }
            Some(Dependent::Invocation(invocation)) => {
                let group = self.engine.group_named(&invocation.name)?;
                let arguments = invocation
                    .params
                    .iter()
                    .map(|param| match param {
                        Param::Variable(variable) => inner
                            .get(variable)
                            .cloned()
                            .ok_or_else(|| MapError::UnknownVariable(variable.clone())),
                        Param::Literal(literal) => {
                            Ok(Bound::Source(Held::of(transform::literal(literal), None)))
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                self.group(group, arguments, depth + 1)?;
            }
            None => {}
        }
        Ok(())
    }

    /// Applies the simple form `src.a -> tgt.a` to one occurrence.
    fn simple(
        &mut self,
        rule: &Rule,
        scope: &Scope,
        value: &Value,
        source_type: Option<&str>,
        depth: usize,
    ) -> Result<(), MapError> {
        let (Some(target), Some(_)) = (rule.targets.first(), rule.sources.first()) else {
            return Ok(());
        };
        let (Some(context), Some(element)) = (&target.context, &target.element) else {
            return Ok(());
        };
        let Some(Bound::Target(place)) = scope.get(context).cloned() else {
            return Err(MapError::NotTarget(context.clone()));
        };
        let definition = place
            .type_name
            .as_deref()
            .and_then(|type_name| self.engine.structures.element(type_name, element));
        let many = definition
            .as_ref()
            .is_some_and(|definition| definition.many);
        let target_type = definition.and_then(|definition| definition.type_name);
        if !matches!(value, Value::Object(_)) {
            self.write(&place, element, value.clone(), many, target_type)?;
            return Ok(());
        }
        let (Some(source_type), Some(target_type)) = (source_type, target_type) else {
            return Err(MapError::NoDefaultGroup {
                source_type: source_type.unwrap_or("(untyped)").to_owned(),
                target_type: String::from("(untyped)"),
            });
        };
        let group = self
            .engine
            .default_group(source_type, &target_type)
            .ok_or_else(|| MapError::NoDefaultGroup {
                source_type: source_type.to_owned(),
                target_type: target_type.clone(),
            })?;
        let created = self.engine.instance(&target_type);
        let written = self.write(&place, element, created, many, Some(target_type))?;
        self.group(
            group,
            vec![
                Bound::Source(Held::of(value.clone(), Some(source_type.to_owned()))),
                Bound::Target(written),
            ],
            depth + 1,
        )
    }
}

/// Returns whether `rule` is the simple form: one source element with no
/// variable, one target element with no transform or variable, and no
/// dependent rules (§7.8.0.9).
fn simple_form(rule: &Rule) -> bool {
    matches!((rule.sources.as_slice(), rule.targets.as_slice()), ([source], [target])
        if source.element.is_some()
            && source.variable.is_none()
            && target.element.is_some()
            && target.transform.is_none()
            && target.variable.is_none())
        && rule.dependent.is_none()
}
