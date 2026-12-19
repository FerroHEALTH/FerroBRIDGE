// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/programs/{path}` and `GET /operator/programs/{path}/graph`:
//! what one mapping file compiled to in the running load, step by step and
//! as a graph from its source to its targets.
//!
//! A step names a path of the mapping and an operation, never a value a
//! record carried, so no document here holds a clinical value. The steps are
//! FHIRconnect v1.0.0's and OMOCL v1.0.0's constructs; their grouping into
//! six operations is our own design, as is the graph.

use serde::{Deserialize, Serialize};

use crate::operator::Language;

/// What one step of a program does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    /// Picks what the program runs on: a template and its archetype roots.
    Select,
    /// Reads a source path into a target path.
    Read,
    /// Translates a code through a concept map.
    LookUp,
    /// Writes a fixed value.
    Set,
    /// Holds a condition the record has to meet.
    Check,
    /// Writes the record into its target.
    Write,
}

/// One step of a compiled program, in the order the program runs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// What the step does.
    pub operation: Operation,
    /// What the step reads: an openEHR path, an archetype or a template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// What the step writes: a FHIR path, a CDM column or a target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// What the mapping file says beside the two paths: a concept map, a
    /// fixed value, a condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The mapping the step belongs to, by its name in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping: Option<String>,
}

/// How much a program reads, writes and looks up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Facts {
    /// The source paths it reads.
    pub reads: u64,
    /// The target paths or columns it writes.
    pub writes: u64,
    /// The codes it translates through a concept map.
    pub lookups: u64,
}

/// `GET /operator/programs/{path}`: one file's compiled program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    /// The file's wire path.
    pub path: String,
    /// The language of its root.
    pub language: Language,
    /// The `metadata.name` of the file.
    pub name: String,
    /// The templates the program runs on.
    pub templates: Vec<String>,
    /// What it writes: FHIR resource types or CDM tables.
    pub targets: Vec<String>,
    /// The contexts that run the file, for a FHIRconnect model or extension.
    pub used_by: Vec<String>,
    /// When the running load compiled it, RFC 3339 UTC.
    pub compiled: String,
    /// The steps, in the order the program runs them.
    pub steps: Vec<Step>,
    /// How much it reads, writes and looks up.
    pub facts: Facts,
}

/// What a node of a program's graph stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NodeKind {
    /// The openEHR template the program reads.
    Source,
    /// One mapping of the file.
    Mapping,
    /// The terminology the program's look-ups translate through.
    Terminology,
    /// A FHIR resource type the program writes.
    FhirTarget,
    /// A CDM table the program writes.
    OmopTarget,
}

/// How a node fared in the running bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Health {
    /// Nothing open against it.
    Ok,
    /// The load raised a warning, or a failure is open against it.
    Warning,
    /// The load raised an error about it.
    Error,
}

/// One node of a program's graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    /// The node's id, unique in its graph.
    pub id: String,
    /// What it stands for.
    pub kind: NodeKind,
    /// Its title: a template id, a mapping name, a resource type or a table.
    pub title: String,
    /// The pairs of source and target paths the node maps, for a mapping.
    pub fields: Vec<Field>,
    /// The records counted through it: today's for a FHIRconnect mapping,
    /// the last run's rows for an OMOP table; absent where the bridge keeps
    /// no count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// The open failures and load diagnostics against it.
    pub issues: u64,
    /// How it fared.
    pub health: Health,
}

/// One source path and the target path it maps to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    /// The source path.
    pub source: String,
    /// The target path or column.
    pub target: String,
}

/// One edge of a program's graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    /// The node it leaves.
    pub from: String,
    /// The node it reaches.
    pub to: String,
    /// The open failures charged to the mapping it carries.
    pub issues: u64,
}

/// `GET /operator/programs/{path}/graph`: one file's program as nodes and
/// edges, for the flow view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    /// The file's wire path.
    pub path: String,
    /// The nodes: the sources, the mappings, the terminology, the targets.
    pub nodes: Vec<Node>,
    /// The edges, from the sources through the mappings to the targets.
    pub edges: Vec<Edge>,
}
