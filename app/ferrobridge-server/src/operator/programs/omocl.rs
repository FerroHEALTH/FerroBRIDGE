// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An OMOCL file's program as steps: the archetype it selects, each column
//! of each record with the path it reads, the concept map it looks up or the
//! concept it sets, the columns a record requires, and the row it writes.
//!
//! The steps are read from the file as the running load validated it
//! (`omocl::model::load`); the ETL binds them to a template at its run, so
//! the templates named are the ones of the running load that hold the
//! file's archetype. OMOCL v1.0.0 constructs: `Record`, `Include`,
//! `CustomMapping`, `alternatives` (a path, a code, a concept map, a
//! multiplication) and `optional`.

use std::path::Path;

use ferrobridge_operator_api::programs::{Operation, Step};
use omocl::model::ast::{Alternative, Column, Entity, Factor, MappingFile, Record};

use super::Described;
use crate::check::Report;

/// Returns what the OMOCL file at `path` loaded into in `report`, or `None`
/// when the running load holds no OMOCL file there.
pub(super) fn describe(report: &Report, path: &Path) -> Option<Described> {
    let set = report.omocl_set()?;
    let file = set.files().find(|file| file.file == path)?;
    let name = file.header.name().value().as_str().to_owned();
    let archetype = file.archetype.value().to_string();
    let mut templates: Vec<String> = report
        .indexes()
        .iter()
        .filter(|(_, index)| {
            index
                .nodes()
                .any(|node| node.node_id().is_some_and(|id| id == archetype))
        })
        .map(|(id, _)| id.clone())
        .collect();
    templates.sort();
    let mut used_by: Vec<String> = set
        .files()
        .filter(|other| {
            other.entities.iter().any(|entity| match entity {
                Entity::Include(include) => include.archetype_id.value().to_string() == archetype,
                _ => false,
            })
        })
        .map(|other| other.header.name().value().as_str().to_owned())
        .collect();
    used_by.sort();
    let mut targets: Vec<String> = file
        .entities
        .iter()
        .filter_map(|entity| match entity {
            Entity::Record(record) => Some(record.target.value().table().to_owned()),
            _ => None,
        })
        .collect();
    targets.sort();
    targets.dedup();
    Some(Described {
        steps: steps(file, &name),
        name,
        templates,
        targets,
        used_by,
    })
}

/// Returns the steps of `file`, each owned by the mapping `name`.
fn steps(file: &MappingFile, name: &str) -> Vec<Step> {
    let owner = Some(name.to_owned());
    let mut steps = vec![Step {
        operation: Operation::Select,
        source: Some(file.archetype.value().to_string()),
        target: None,
        detail: None,
        mapping: owner.clone(),
    }];
    for entity in &file.entities {
        match entity {
            Entity::Record(record) => record_steps(record, owner.as_ref(), &mut steps),
            Entity::Include(include) => steps.push(Step {
                operation: Operation::Select,
                source: Some(include.archetype_id.value().to_string()),
                target: None,
                detail: include
                    .base_path
                    .as_ref()
                    .map(|path| path.value().to_string()),
                mapping: owner.clone(),
            }),
            Entity::CustomMapping(custom) => steps.push(Step {
                operation: Operation::Set,
                source: None,
                target: None,
                detail: Some(custom.name.value().clone()),
                mapping: owner.clone(),
            }),
            _ => {}
        }
    }
    steps
}

/// Appends the steps of one record: each column's alternatives, the columns
/// it requires, and the row it writes.
fn record_steps(record: &Record, owner: Option<&String>, steps: &mut Vec<Step>) {
    let table = record.target.value().table();
    for column in &record.columns {
        let columns = columns_of(column);
        for alternative in &column.alternatives {
            let (operation, source, detail) = match alternative {
                Alternative::Path(path) => (Operation::Read, Some(path.value().to_string()), None),
                Alternative::Code(code) => (Operation::Set, None, Some(code.value().to_string())),
                Alternative::ConceptMap(map) => (
                    Operation::LookUp,
                    Some(map.path.value().to_string()),
                    Some(format!("{} codes", map.mapping.len())),
                ),
                Alternative::Multiplication(product) => (
                    Operation::Read,
                    Some(
                        product
                            .factors
                            .iter()
                            .filter_map(|factor| match factor {
                                Factor::Path(path) => Some(path.value().to_string()),
                                Factor::Code(code) => Some(code.value().to_string()),
                                _ => None,
                            })
                            .collect::<Vec<String>>()
                            .join(" * "),
                    ),
                    None,
                ),
                _ => continue,
            };
            steps.push(Step {
                operation,
                source,
                target: Some(columns.clone()),
                detail,
                mapping: owner.cloned(),
            });
        }
    }
    let required: Vec<&str> = record
        .columns
        .iter()
        .filter(|column| !column.is_optional())
        .map(Column::key)
        .collect();
    if !required.is_empty() {
        steps.push(Step {
            operation: Operation::Check,
            source: None,
            target: Some(required.join(", ")),
            detail: Some(String::from("required")),
            mapping: owner.cloned(),
        });
    }
    steps.push(Step {
        operation: Operation::Write,
        source: record
            .base_path
            .as_ref()
            .map(|path| path.value().to_string()),
        target: Some(table.to_owned()),
        detail: None,
        mapping: owner.cloned(),
    });
}

/// Returns the CDM columns `column` writes, joined by commas.
fn columns_of(column: &Column) -> String {
    column
        .projection
        .columns
        .iter()
        .map(|projected| projected.column)
        .collect::<Vec<&str>>()
        .join(", ")
}
