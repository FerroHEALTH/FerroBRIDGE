// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/templates`: the operational templates of the running set,
//! where each came from, the archetypes it holds, the contexts and OMOCL
//! files that map it, and how the load took it.
//!
//! No specification governs the operator surface: our own design.

use serde::{Deserialize, Serialize};

/// Where a template of the running set came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TemplateSource {
    /// Fetched from the CDR at the load.
    Cdr,
    /// Read from the configured template directory.
    Directory,
    /// Shipped with the server, for a mapping set it ships.
    Shipped,
}

/// How the load took a template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TemplateState {
    /// Every context that names it compiled against it.
    Compiled,
    /// It loaded, and the load raised a warning about a context that names
    /// it.
    Warnings,
    /// It loaded, and a context that names it did not compile.
    Errors,
    /// A context names it and the load could not read it.
    Unavailable,
    /// The server ships it and the CDR does not serve it as shipped yet, so
    /// the contexts that name it wait.
    Waiting,
}

/// What keeps a shipped template from use in the CDR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeldReason {
    /// The CDR lacks it, and the server may not store it.
    Missing,
    /// The CDR holds another template under its id.
    Differs,
    /// The CDR did not take it.
    Refused,
}

/// Why a shipped template waits, and since when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Held {
    /// The reason.
    pub reason: HeldReason,
    /// What was found and what to do.
    pub detail: String,
    /// When it was first found, RFC 3339.
    pub since: String,
}

/// One template of the running set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationalTemplate {
    /// The template id.
    pub id: String,
    /// Where it came from; absent for a template the load could not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<TemplateSource>,
    /// The template file, by its name, for a template of the directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The archetypes it holds, by id, sorted.
    pub archetypes: Vec<String>,
    /// The FHIRconnect contexts that name it.
    pub contexts: Vec<String>,
    /// The OMOCL files whose archetype it holds.
    pub mappings: Vec<String>,
    /// How the load took it.
    pub state: TemplateState,
    /// Why it waits, for a template that does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
}
