// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The mappings' props: the running set's files with the last load, one
//! file with its source, its compiled program or its graph, the editor's
//! draft with its check, and the revisions of the set.
//!
//! A mapping file holds paths and codes of the mapping, never a value a
//! record carried, so its text is a prop; a diagnostic names a file, a line
//! and a code of the mapping foundation. No specification governs the shape:
//! our own design.

use ferrobridge_operator_api::operator::{Counts, Listed, LoadReport};
use ferrobridge_operator_api::programs::{Graph, Program};
use ferrobridge_operator_api::revisions::{FileChange, FileDiff, RevisionSummary};
use openehr_mapping_core::diagnostic::Diagnostic;
use serde::{Deserialize, Serialize};

/// The tab of the mappings page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tab {
    /// Every mapping the running load read, in both languages.
    Mappings,
    /// The OMOCL mappings with the tables they write.
    Omocl,
    /// Every file of the mapping roots.
    Files,
    /// What the last load raised.
    Diagnostics,
}

/// The last load of the running set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Load {
    /// Whether the set compiled with no error.
    pub clean: bool,
    /// How much the load read and compiled.
    pub counts: Counts,
    /// Every diagnostic the load raised.
    pub diagnostics: Vec<Diagnostic>,
    /// The revision of the console's files that runs, when the bridge keeps
    /// revisions.
    pub revision: Option<String>,
}

/// The mappings page: one tab over the running set's files.
#[derive(Debug, Clone, Serialize)]
pub struct MappingsPage {
    /// The tab.
    pub tab: Tab,
    /// Every file of the mapping roots, as `GET /operator/mappings` lists it.
    pub files: Vec<Listed>,
    /// The last load.
    pub load: Load,
}

/// One mapping file with its text, for the Source tab and the editor.
#[derive(Debug, Clone, Serialize)]
pub struct MappingSource {
    /// The file as the listing names it.
    pub file: Listed,
    /// Its text.
    pub source: String,
    /// The revision of the console's files that runs, when the bridge keeps
    /// revisions.
    pub revision: Option<String>,
}

/// One mapping file with what the running load compiled it to.
#[derive(Debug, Clone, Serialize)]
pub struct MappingProgram {
    /// The file as the listing names it.
    pub file: Listed,
    /// Its program; `None` when the load compiled no program from it.
    pub program: Option<Program>,
    /// The revision of the console's files that runs, when the bridge keeps
    /// revisions.
    pub revision: Option<String>,
}

/// One mapping file with its program as a graph, for the Flow tab.
#[derive(Debug, Clone, Serialize)]
pub struct MappingFlow {
    /// The file as the listing names it.
    pub file: Listed,
    /// Its graph; `None` when the load compiled no program from it.
    pub graph: Option<Graph>,
}

/// The editor's draft: the file it edits, or a new one, and the result of
/// the last check or refused save.
#[derive(Debug, Clone, Serialize)]
pub struct Draft {
    /// The file, `None` for a new one.
    pub file: Option<Listed>,
    /// The text the editor opens with.
    pub source: String,
    /// The report of the last check, or of a save the set refused.
    pub check: Option<LoadReport>,
}

/// The versions page: every revision, and the one the operator picked.
#[derive(Debug, Clone, Serialize)]
pub struct VersionsPage {
    /// The revision that runs.
    pub running: Option<String>,
    /// Every revision, newest first.
    pub revisions: Vec<RevisionSummary>,
    /// The revision shown beside the list.
    pub selected: Option<Selected>,
}

/// One revision with how it differs from the running one.
#[derive(Debug, Clone, Serialize)]
pub struct Selected {
    /// The revision.
    pub revision: RevisionSummary,
    /// The revision an apply restored, for an apply.
    pub source: Option<String>,
    /// Every file that differs from the running revision.
    pub changes: Vec<ChangedFile>,
}

/// How one file differs from the running revision: its change and how many
/// lines it adds and removes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangedFile {
    /// The file's wire path.
    pub path: String,
    /// What changed.
    pub change: FileChange,
    /// The lines it adds.
    pub added: usize,
    /// The lines it removes.
    pub removed: usize,
}

impl From<&FileDiff> for ChangedFile {
    fn from(diff: &FileDiff) -> Self {
        let lines = || diff.unified.lines();
        Self {
            path: diff.path.clone(),
            change: diff.change,
            added: lines()
                .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
                .count(),
            removed: lines()
                .filter(|line| line.starts_with('-') && !line.starts_with("---"))
                .count(),
        }
    }
}

/// The wire path of the file whose `metadata.name` is `mapping`, or the head
/// of a dotted mapping name such as `context.mapping`; `None` when no file
/// of `files` carries the name.
#[must_use]
pub fn file_of(files: &[Listed], mapping: &str) -> Option<String> {
    let head = mapping.split('.').next().unwrap_or(mapping);
    [mapping, head].into_iter().find_map(|name| {
        files
            .iter()
            .find(|file| file.name.as_deref() == Some(name))
            .map(|file| file.path.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_counts_the_lines_its_unified_diff_adds_and_removes() {
        let diff = FileDiff {
            path: String::from("omocl/a.yml"),
            change: FileChange::Changed,
            from_sha256: Some(String::from("00")),
            to_sha256: Some(String::from("11")),
            unified: String::from("--- a\n+++ b\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n+d\n"),
        };
        let change = ChangedFile::from(&diff);
        assert_eq!((2, 1), (change.added, change.removed));
    }
}
