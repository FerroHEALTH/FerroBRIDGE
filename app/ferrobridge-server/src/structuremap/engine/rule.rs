// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One rule applied once per combination of its sources' selected
//! occurrences: its targets, then the rules or the group that depend on it
//! (FHIR R4 §7.7.0.7).

use std::collections::BTreeMap;

use super::{Bound, DEPTH, MapError, Place, Run, Scope, product, simple_form, transform};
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
            for (variable, value, type_name) in &combination {
                if let Some(variable) = variable {
                    inner = inner.with(variable, Bound::Source(value.clone(), type_name.clone()));
                }
            }
            if let (true, Some((_, value, type_name))) = (simple, combination.first()) {
                self.simple(rule, &inner, value, type_name.as_deref(), depth)?;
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
                            Ok(Bound::Source(transform::literal(literal), None))
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                self.group(group, arguments, depth + 1)?;
            }
            None => {}
        }
        Ok(())
    }
}
