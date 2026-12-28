// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The running load as the operator API reports it: the compiled programs,
//! the files they came from, the templates and every diagnostic.
//!
//! A path in a document is a wire path (`fhirconnect/...`, `omocl/...`) when
//! the file is under a mapping root or is a console file, and the file name
//! alone otherwise, so a document never names a host directory. The documents are the
//! `ferrobridge_operator_api::operator` types the operator console reads. No
//! specification governs the operator surface: our own design.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

use ferrobridge_operator_api::operator::{
    EngineState, Extension, Listed, Model, Omocl, Program, Template,
};
use fhirconnect::model::load::MappingSet;
use openehr_mapping_core::diagnostic::Severity;

use crate::check::Report;
use crate::mappings::compile::TemplateOrigin;
use crate::mappings::compile::set_of;
use crate::mappings::files;
use crate::mappings::files::Language;
use crate::mappings::files::Owner;
use crate::mappings::files::Root;
use crate::mappings::revisions::Console;
use crate::mappings::shipped::SHIPPED_ROOT;

/// The running load: the check's report, the search declaration each context
/// answers searches with, and the console files it compiled.
#[derive(Debug)]
pub struct Snapshot {
    /// What the check loaded and raised.
    report: Report,
    /// The search declaration file of each context, by context name.
    searches: BTreeMap<String, PathBuf>,
    /// The running revision's console files.
    console: Console,
    /// The instant the load was made.
    loaded: jiff::Timestamp,
}

impl Snapshot {
    /// Returns the snapshot of `report`, with `searches` naming each
    /// context's search declaration and no console file.
    #[must_use]
    pub fn new(report: Report, searches: BTreeMap<String, PathBuf>) -> Self {
        Self {
            report,
            searches,
            console: Console::default(),
            loaded: jiff::Timestamp::now(),
        }
    }

    /// Returns this snapshot compiled with the console files `console`.
    #[must_use]
    pub fn with_console(self, console: Console) -> Self {
        Self { console, ..self }
    }

    /// Returns the console files this load compiled.
    #[must_use]
    pub const fn console(&self) -> &Console {
        &self.console
    }

    /// Returns the instant the load was made.
    #[must_use]
    pub const fn loaded(&self) -> jiff::Timestamp {
        self.loaded
    }

    /// Returns the check report of the running load.
    #[must_use]
    pub const fn report(&self) -> &Report {
        &self.report
    }

    /// Returns the `GET /operator/state` document over `roots`.
    #[must_use]
    pub fn document(&self, roots: &[Root]) -> EngineState {
        let shown = |path: &Path| shown(roots, path);
        let sets = self.report.fhirconnect_sets();
        let file_of =
            |program: &fhirconnect::resolve::program::Program,
             name: &openehr_mapping_core::header::metadata::MappingName| {
                set_of(sets, program.context())
                    .and_then(|set| set.file_of(name))
                    .map(shown)
            };
        let contexts = self
            .report
            .programs()
            .iter()
            .map(|program| Program {
                context: program.context().as_str().to_owned(),
                file: file_of(program, program.context()),
                template: program.template().id().as_str().to_owned(),
                profile: program.profile().url().as_str().to_owned(),
                profile_version: program.profile().version().to_string(),
                resource_type: program.resource().as_str().to_owned(),
                models: program
                    .models()
                    .iter()
                    .map(|model| Model {
                        name: model.name().as_str().to_owned(),
                        file: file_of(program, model.name()),
                        extensions: model
                            .extensions()
                            .iter()
                            .map(|name| Extension {
                                name: name.as_str().to_owned(),
                                file: file_of(program, name),
                            })
                            .collect(),
                    })
                    .collect(),
                search: self
                    .searches
                    .get(program.context().as_str())
                    .map(|path| shown(path)),
            })
            .collect();
        let templates = self
            .report
            .templates()
            .iter()
            .map(|template| match template.origin() {
                TemplateOrigin::File(path) => Template::Directory {
                    id: template.id().to_owned(),
                    file: shown(path),
                },
                TemplateOrigin::Cdr => Template::Cdr {
                    id: template.id().to_owned(),
                },
                TemplateOrigin::Shipped => Template::Shipped {
                    id: template.id().to_owned(),
                },
            })
            .collect();
        let omocl_files = self
            .report
            .omocl_files()
            .iter()
            .map(|path| shown(path))
            .collect();
        let omocl_valid = !self.report.diagnostics().iter().any(|diagnostic| {
            diagnostic.severity() == Severity::Error
                && self
                    .report
                    .omocl_files()
                    .iter()
                    .any(|file| file == diagnostic.file())
        });
        EngineState {
            contexts,
            templates,
            omocl: Omocl {
                files: omocl_files,
                valid: omocl_valid,
            },
            counts: self.report.counts(),
            diagnostics: self
                .report
                .diagnostics()
                .iter()
                .map(|diagnostic| {
                    crate::check::shown_diagnostic(diagnostic, &shown(diagnostic.file()))
                })
                .collect(),
        }
    }

    /// Returns every mapping file under `roots`, then every console file a
    /// provisioned one does not hold, as `GET /operator/mappings` lists them.
    ///
    /// # Errors
    ///
    /// Returns [`crate::walk::Error`] when a directory or a file cannot be
    /// read.
    pub fn listing(&self, roots: &[Root]) -> Result<Vec<Listed>, crate::walk::Error> {
        let mut found = Vec::new();
        for located in files::list(roots)? {
            let bytes = std::fs::read(located.path()).map_err(|source| crate::walk::Error {
                path: located.path().to_path_buf(),
                source,
            })?;
            found.push((located, std::sync::Arc::from(bytes)));
        }
        for (wire, bytes) in self.console.files() {
            if found.iter().any(|(located, _bytes)| located.wire() == wire) {
                continue;
            }
            if let Some(located) = files::Located::console(wire) {
                found.push((located, std::sync::Arc::clone(bytes)));
            }
        }
        let mut listed = Vec::new();
        for (located, bytes) in found {
            let diagnostics = self
                .report
                .diagnostics()
                .iter()
                .filter(|diagnostic| diagnostic.file() == located.path())
                .map(|diagnostic| crate::check::shown_diagnostic(diagnostic, located.wire()))
                .collect();
            let described = crate::operator::programs::described(
                &self.report,
                located.language(),
                located.path(),
            );
            let state = crate::operator::programs::state_of(
                &self.report,
                located.path(),
                described.is_some(),
            );
            let described = described.unwrap_or_default();
            listed.push(Listed {
                path: located.wire().to_owned(),
                language: located.language().into(),
                kind: self.kind(&located).map(str::to_owned),
                sha256: files::sha256(&bytes),
                owner: located.owner().into(),
                read_only: located.owner() == Owner::Provisioned,
                diagnostics,
                name: (!described.name.is_empty()).then_some(described.name),
                state,
                templates: described.templates,
                targets: described.targets,
                used_by: described.used_by,
                records_today: None,
                rows_last_run: None,
            });
        }
        Ok(listed)
    }

    /// Returns the kind the running load read `located` as.
    fn kind(&self, located: &files::Located) -> Option<&'static str> {
        let path = located.path();
        match located.language() {
            Language::Omocl => self
                .report
                .omocl_files()
                .iter()
                .any(|file| file == path)
                .then_some("mapping"),
            Language::Structuremap => self
                .report
                .structuremap_files()
                .iter()
                .any(|file| file == path)
                .then(|| {
                    let logical = path
                        .extension()
                        .and_then(std::ffi::OsStr::to_str)
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
                    if logical { "logical-model" } else { "map" }
                }),
            Language::Fhirconnect => {
                if crate::walk::is_declaration(path) {
                    return Some("search");
                }
                let sets = self.report.fhirconnect_sets();
                if sets
                    .iter()
                    .flat_map(MappingSet::contexts)
                    .any(|context| context.file() == path)
                {
                    return Some("context");
                }
                sets.iter()
                    .flat_map(MappingSet::models)
                    .find(|model| model.file() == path)
                    .and_then(|model| model.header().mapping_type())
                    .map(|kind| kind.value().as_str())
            }
        }
    }
}

/// Returns how a document names `path`: its wire path under `roots`, the
/// wire path a console file is keyed by, the set and the file of a shipped one,
/// or its file name.
#[must_use]
pub fn shown(roots: &[Root], path: &Path) -> String {
    files::wire_path_in(roots, path)
        .or_else(|| {
            path.to_str()
                .and_then(files::Located::console)
                .map(|located| located.wire().to_owned())
        })
        .or_else(|| {
            path.starts_with(SHIPPED_ROOT)
                .then(|| path.display().to_string())
        })
        .unwrap_or_else(|| {
            path.file_name()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or_default()
                .to_owned()
        })
}
