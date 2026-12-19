// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A program as a graph for the flow view: its templates, one node per
//! mapping its steps belong to, the terminology its look-ups translate
//! through, and the targets it writes, with each node's count and the open
//! failures and load diagnostics against it.
//!
//! No specification governs the graph: our own design.

use std::collections::BTreeMap;

use ferrobridge_operator_api::programs::{
    Edge, Field, Graph, Health, Node, NodeKind, Operation, Step,
};
use openehr_mapping_core::diagnostic::Severity;

use super::{Counted, Described};
use crate::check::Report;
use crate::mappings::files::Language;

/// The load diagnostics raised about one file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Diagnosed {
    /// Its errors.
    errors: u64,
    /// Its warnings.
    warnings: u64,
}

impl Diagnosed {
    /// Returns the diagnostics `report` raised about the file at `path`.
    pub(super) fn of(report: &Report, path: &std::path::Path) -> Self {
        report
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.file() == path)
            .fold(Self::default(), |diagnosed, diagnostic| {
                if diagnostic.severity() == Severity::Error {
                    Self {
                        errors: diagnosed.errors.saturating_add(1),
                        ..diagnosed
                    }
                } else {
                    Self {
                        warnings: diagnosed.warnings.saturating_add(1),
                        ..diagnosed
                    }
                }
            })
    }
}

/// What the nodes' counts and issues are read from.
#[derive(Debug)]
pub(super) struct Records<'a> {
    /// Today's records per context and the newest run's rows per table.
    pub(super) counted: &'a Counted,
    /// The open failures per mapping.
    pub(super) open: &'a BTreeMap<String, u64>,
    /// The load diagnostics about the file.
    pub(super) diagnosed: Diagnosed,
}

/// The id of the terminology node.
const TERMINOLOGY: &str = "terminology";

/// Returns the graph of the file at `wire`, in `language`, that compiled to
/// `described`.
pub(super) fn graph(
    wire: &str,
    language: Language,
    described: &Described,
    records: &Records<'_>,
) -> Graph {
    let fhir = language == Language::Fhirconnect;
    let today = fhir.then(|| records.counted.records_today(&described.used_by));
    let groups = groups(&described.steps);
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let sources = sources(described);
    for source in &sources {
        nodes.push(Node {
            id: format!("source:{source}"),
            kind: NodeKind::Source,
            title: source.clone(),
            fields: Vec::new(),
            count: today,
            issues: 0,
            health: Health::Ok,
        });
    }
    let mut lookups = Vec::new();
    let mut charged: BTreeMap<&str, u64> = BTreeMap::new();
    for (name, steps) in &groups {
        let id = format!("mapping:{name}");
        let open = records.open.get(*name).copied().unwrap_or(0);
        let written = written(steps, &described.targets);
        nodes.push(mapping_node(
            name, steps, described, records, today, &written,
        ));
        for source in &sources {
            edges.push(Edge {
                from: format!("source:{source}"),
                to: id.clone(),
                issues: 0,
            });
        }
        let looked_up = fields(steps, Operation::LookUp);
        if !looked_up.is_empty() {
            lookups.extend(looked_up);
            edges.push(Edge {
                from: id.clone(),
                to: String::from(TERMINOLOGY),
                issues: 0,
            });
        }
        for target in written {
            let charge = charged.entry(target.as_str()).or_insert(0);
            *charge = charge.saturating_add(open);
            edges.push(Edge {
                from: id.clone(),
                to: format!("target:{target}"),
                issues: open,
            });
        }
    }
    if groups.is_empty() {
        for source in &sources {
            for target in &described.targets {
                edges.push(Edge {
                    from: format!("source:{source}"),
                    to: format!("target:{target}"),
                    issues: 0,
                });
            }
        }
    }
    if !lookups.is_empty() {
        nodes.push(Node {
            id: String::from(TERMINOLOGY),
            kind: NodeKind::Terminology,
            title: terminology_title(&described.steps, fhir),
            fields: lookups,
            count: None,
            issues: 0,
            health: Health::Ok,
        });
    }
    nodes.extend(target_nodes(described, fhir, today, records, &charged));
    Graph {
        path: wire.to_owned(),
        nodes,
        edges,
    }
}

/// Returns the sources of `described`: its templates, or the archetype it
/// selects when the running load holds no template with it.
fn sources(described: &Described) -> Vec<String> {
    if !described.templates.is_empty() {
        return described.templates.clone();
    }
    described
        .steps
        .iter()
        .find(|step| step.operation == Operation::Select)
        .and_then(|step| step.source.clone())
        .into_iter()
        .collect()
}

/// Returns the steps of each mapping, by mapping name, in name order.
fn groups(steps: &[Step]) -> BTreeMap<&str, Vec<&Step>> {
    let mut groups: BTreeMap<&str, Vec<&Step>> = BTreeMap::new();
    for step in steps {
        if let Some(mapping) = step.mapping.as_deref() {
            groups.entry(mapping).or_default().push(step);
        }
    }
    groups
}

/// Returns the targets the `Write` steps among `steps` name, or every one of
/// `targets` when they name none, as a FHIRconnect model's steps do.
fn written<'a>(steps: &[&'a Step], targets: &'a [String]) -> Vec<&'a String> {
    let named: Vec<&String> = steps
        .iter()
        .filter(|step| step.operation == Operation::Write)
        .filter_map(|step| step.target.as_ref())
        .collect();
    if named.is_empty() {
        targets.iter().collect()
    } else {
        let mut named = named;
        named.sort();
        named.dedup();
        named
    }
}

/// Returns the source and target pairs of the `operation` steps among
/// `steps`.
fn fields(steps: &[&Step], operation: Operation) -> Vec<Field> {
    steps
        .iter()
        .filter(|step| step.operation == operation)
        .filter_map(|step| {
            Some(Field {
                source: step.source.clone()?,
                target: step.target.clone()?,
            })
        })
        .collect()
}

/// Returns the title of the terminology node: the concept maps a FHIRconnect
/// program translates through, or the OMOP vocabulary an OMOCL concept map
/// resolves in.
fn terminology_title(steps: &[Step], fhir: bool) -> String {
    if !fhir {
        return String::from("OMOP vocabulary");
    }
    let mut maps: Vec<&str> = steps
        .iter()
        .filter(|step| step.operation == Operation::LookUp)
        .filter_map(|step| step.detail.as_deref())
        .collect();
    maps.sort_unstable();
    maps.dedup();
    maps.join(", ")
}

/// Returns the node of the mapping `name`, whose `steps` write `written`:
/// its read fields, its count, and the open failures and, for the file's
/// own mapping, the load diagnostics against it.
fn mapping_node(
    name: &str,
    steps: &[&Step],
    described: &Described,
    records: &Records<'_>,
    today: Option<u64>,
    written: &[&String],
) -> Node {
    let own = name == described.name;
    let open = records.open.get(name).copied().unwrap_or(0);
    let diagnosed = if own {
        records
            .diagnosed
            .errors
            .saturating_add(records.diagnosed.warnings)
    } else {
        0
    };
    let issues = open.saturating_add(diagnosed);
    let health = if own && records.diagnosed.errors > 0 {
        Health::Error
    } else if issues > 0 {
        Health::Warning
    } else {
        Health::Ok
    };
    Node {
        id: format!("mapping:{name}"),
        kind: NodeKind::Mapping,
        title: name.to_owned(),
        fields: fields(steps, Operation::Read),
        count: today.or_else(|| records.counted.rows_of(written.iter().copied())),
        issues,
        health,
    }
}

/// Returns the node of each target of `described`, each charged with the
/// open failures `charged` holds against it.
fn target_nodes(
    described: &Described,
    fhir: bool,
    today: Option<u64>,
    records: &Records<'_>,
    charged: &BTreeMap<&str, u64>,
) -> Vec<Node> {
    described
        .targets
        .iter()
        .map(|target| {
            let issues = charged.get(target.as_str()).copied().unwrap_or(0);
            Node {
                id: format!("target:{target}"),
                kind: if fhir {
                    NodeKind::FhirTarget
                } else {
                    NodeKind::OmopTarget
                },
                title: target.clone(),
                fields: Vec::new(),
                count: today.or_else(|| records.counted.rows_of([target])),
                issues,
                health: if issues > 0 {
                    Health::Warning
                } else {
                    Health::Ok
                },
            }
        })
        .collect()
}
