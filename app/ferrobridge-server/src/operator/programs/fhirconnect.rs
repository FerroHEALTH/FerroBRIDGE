// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A FHIRconnect file's compiled program as steps: a context's whole
//! program, or the methods a model or an extension contributes to the
//! programs that run it.
//!
//! Each step is read from the compiled `fhirconnect::resolve` program, so it
//! names the paths the compiler resolved (FHIRconnect v1.0.0, `with.fhir`,
//! `with.openehr`, `with.value`, `fhirCondition`, `openehrCondition`,
//! `conceptmap` and `followedBy`). A step carries the mapping file's own
//! literals and paths, never a value of a record.

use std::path::Path;
use std::sync::Arc;

use ferrobridge_operator_api::programs::{Operation, Step};
use fhirconnect::model::load::MappingSet;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::condition::Condition;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::target::Target;

use super::Described;
use crate::check::Report;
use crate::mappings::compile::set_of;

/// Returns what the FHIRconnect file at `path` compiled to in `report`, or
/// `None` when the running load compiled it into no program.
pub(super) fn describe(report: &Report, path: &Path) -> Option<Described> {
    let sets = report.fhirconnect_sets();
    if let Some(context) = sets
        .iter()
        .flat_map(MappingSet::contexts)
        .find(|context| context.file() == path)
    {
        let name = context.header().name().value().as_str().to_owned();
        let program = report
            .programs()
            .iter()
            .find(|program| program.context().as_str() == name)?;
        return Some(Described {
            name: name.clone(),
            templates: vec![program.template().id().as_str().to_owned()],
            targets: vec![program.resource().as_str().to_owned()],
            used_by: vec![name],
            steps: context_steps(program),
        });
    }
    let (set, model) = sets
        .iter()
        .flat_map(|set| set.models().map(move |model| (set, model)))
        .find(|(_, model)| model.file() == path)?;
    let name = model.header().name().value().as_str().to_owned();
    let running: Vec<&Arc<Program>> = report
        .programs()
        .iter()
        .filter(|program| {
            runs(program, &name)
                && set_of(sets, program.context()).is_some_and(|of| std::ptr::eq(of, set))
        })
        .collect();
    let first = running.first()?;
    let mut steps = Vec::new();
    for mapping in first.mappings() {
        mapping_steps(mapping, Some(&name), &mut steps);
    }
    Some(Described {
        name,
        templates: sorted(
            running
                .iter()
                .map(|program| program.template().id().as_str().to_owned()),
        ),
        targets: sorted(
            running
                .iter()
                .map(|program| program.resource().as_str().to_owned()),
        ),
        used_by: sorted(
            running
                .iter()
                .map(|program| program.context().as_str().to_owned()),
        ),
        steps,
    })
}

/// Returns whether `program` runs the model or extension named `name`.
fn runs(program: &Program, name: &str) -> bool {
    program.models().iter().any(|model| {
        model.name().as_str() == name
            || model
                .extensions()
                .iter()
                .any(|extension| extension.as_str() == name)
    })
}

/// Returns `names` sorted, each once.
fn sorted(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = names.collect();
    names.sort();
    names.dedup();
    names
}

/// Returns the steps of a context's whole program: the selection of its
/// template, its two conditions, every method of every model, and the
/// resource it writes.
fn context_steps(program: &Program) -> Vec<Step> {
    let mut steps = vec![Step {
        operation: Operation::Select,
        source: Some(program.template().id().as_str().to_owned()),
        target: Some(program.resource().as_str().to_owned()),
        detail: Some(program.profile().url().as_str().to_owned()),
        mapping: None,
    }];
    for condition in [program.fhir_condition(), program.openehr_condition()]
        .into_iter()
        .flatten()
    {
        steps.push(check(condition, None));
    }
    for mapping in program.mappings() {
        mapping_steps(mapping, None, &mut steps);
    }
    steps.push(Step {
        operation: Operation::Write,
        source: None,
        target: Some(program.resource().as_str().to_owned()),
        detail: None,
        mapping: None,
    });
    steps
}

/// Appends the steps of `mapping` and of every mapping that follows it,
/// keeping only the methods read from the file `only` names, when it names
/// one.
fn mapping_steps(mapping: &Mapping, only: Option<&str>, steps: &mut Vec<Step>) {
    let model = mapping.model().as_str();
    if only.is_none_or(|only| only == model) {
        let source = mapping.openehr().map(|target| target.path().to_string());
        let target = mapping.fhir().map(|target| target.expression().to_string());
        let owner = Some(model.to_owned());
        for condition in [mapping.fhir_condition(), mapping.openehr_condition()]
            .into_iter()
            .flatten()
        {
            steps.push(check(condition, owner.clone()));
        }
        match mapping.value() {
            Some(value) => steps.push(Step {
                operation: Operation::Set,
                source: None,
                target: target.clone().or_else(|| source.clone()),
                detail: Some(value.to_owned()),
                mapping: owner.clone(),
            }),
            None if source.is_some() || target.is_some() => steps.push(Step {
                operation: Operation::Read,
                source: source.clone(),
                target: target.clone(),
                detail: None,
                mapping: owner.clone(),
            }),
            None => {}
        }
        if let Some(conceptmap) = mapping.conceptmap() {
            steps.push(Step {
                operation: Operation::LookUp,
                source,
                target,
                detail: Some(conceptmap.to_owned()),
                mapping: owner.clone(),
            });
        }
        for manual in mapping.manual() {
            steps.push(Step {
                operation: Operation::Set,
                source: None,
                target: None,
                detail: Some(manual.name().to_owned()),
                mapping: owner.clone(),
            });
        }
    }
    for followed in mapping.followed_by() {
        mapping_steps(followed, only, steps);
    }
}

/// Returns the step that checks `condition`: its path, its operator and its
/// criteria, which the mapping file writes.
fn check(condition: &Condition, mapping: Option<String>) -> Step {
    let path = match condition.target() {
        Target::Fhir(target) => target.expression().to_string(),
        Target::Openehr(target) => target.path().to_string(),
    };
    Step {
        operation: Operation::Check,
        source: Some(path),
        target: None,
        detail: Some(format!(
            "{} {}",
            condition.operator(),
            condition.criteria().join(", ")
        )),
        mapping,
    }
}
