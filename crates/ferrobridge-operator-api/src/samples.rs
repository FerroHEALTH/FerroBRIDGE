// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `POST /operator/omop/transform` and `POST /operator/validate`: a sample
//! run through the OMOCL set as a dry run, and a sample validated against a
//! profile, both writing nothing.
//!
//! The dry run answers the rows the set would write for each CDM table and
//! the refusals it would record; the validation answers an R4
//! `OperationOutcome`, which [`Outcome`] reads as far as the console draws
//! it. No specification governs the operator surface: our own design.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What one column of a row holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "value")]
pub enum Cell {
    /// A value, as text.
    Value(String),
    /// A reference the writer resolves to an id when it commits.
    Reference(Referenced),
}

/// What a reference names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Referenced {
    /// The `PERSON` of the composition's EHR.
    Person,
    /// The derived visit.
    Visit,
    /// A `VISIT_DETAIL` of the derived visit.
    VisitDetail,
    /// A `PROVIDER` by its source.
    Provider,
    /// Another row of the run.
    Row,
}

/// One row the dry run would write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// The OMOCL mapping that wrote it, by `metadata.name`.
    pub mapping: String,
    /// Each column it sets, by name.
    pub cells: BTreeMap<String, Cell>,
}

/// The rows of one CDM table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    /// The CDM table, as the CDM spells it.
    pub table: String,
    /// Its rows, in the order the set wrote them.
    pub rows: Vec<Row>,
}

/// A row or a composition the dry run would refuse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refusal {
    /// The OMOCL mapping, when the refusal names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping: Option<String>,
    /// The CDM table, when the refusal names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    /// The CDM column, when the refusal names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// The composition element, when the refusal names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    /// Why, with the diagnostic code when the engine gave one.
    pub reason: String,
}

/// What `POST /operator/omop/transform` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DryRun {
    /// The template the composition names.
    pub template: String,
    /// The rows for each CDM table, in table order.
    pub tables: Vec<Table>,
    /// What the run would refuse; a composition refused whole is one
    /// refusal that names no table.
    pub refusals: Vec<Refusal>,
}

/// An R4 `OperationOutcome` as the console reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    /// `OperationOutcome`.
    pub resource_type: String,
    /// The issues.
    #[serde(default)]
    pub issue: Vec<Issue>,
}

/// One issue of an [`Outcome`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// `fatal`, `error`, `warning` or `information`.
    pub severity: String,
    /// The issue type.
    pub code: String,
    /// What the validator says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<String>,
    /// Where, as FHIRPath.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expression: Vec<String>,
}
