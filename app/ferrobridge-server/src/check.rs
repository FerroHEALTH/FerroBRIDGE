// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The mapping checker: every diagnostic a mapping set raises, without
//! starting a lane.
//!
//! `ferrobridge mapping check` and the operator API run the same check. It
//! loads the FHIRconnect tree, compiles every context against the template
//! it names, and loads the OMOCL files, collecting every
//! [`Diagnostic`] instead of stopping at the first refusal. A diagnostic is
//! about the content of a file; a directory that cannot be read or a CDR that
//! does not answer is an [`Error`], because the check did not run. No
//! specification governs the checker: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "this module handles JSON documents whose members take any JSON type at its wire"
)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use ferrobridge_operator_api::operator::Counts;
use fhirconnect::model::load::MappingSet;
use fhirconnect::resolve::program::Program;
use openehr_mapping_core::diagnostic::Diagnostic;
use openehr_mapping_core::diagnostic::Severity;
use openehr_mapping_core::index::WebTemplateIndex;

use crate::config::Settings;
use crate::mappings::compile;
use crate::mappings::compile::TemplateEntry;
use crate::mappings::shipped::Library;
use crate::mappings::shipped::Shipped;
use crate::mappings::shipped::omop;
use crate::mappings::shipped::omop::OmoclSet;
use crate::mappings::tree::Tree;

/// The extensions an OMOCL file carries.
const OMOCL_EXTENSIONS: [&str; 2] = ["yml", "yaml"];

/// Why a check did not run.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// `--vocabulary` is asked for without `[cdm]` or `[mappings] omocl`.
    #[error(
        "checking against the vocabulary needs a [cdm] section and [mappings] omocl or shipped_omocl"
    )]
    NoVocabulary,
    /// None of `[mappings] directory`, `shipped`, `omocl` and `shipped_omocl` is set.
    #[error("there is nothing to check: set [mappings] directory, shipped, omocl or shipped_omocl")]
    NothingConfigured,
    /// The FHIRconnect tree is set with nowhere to take its templates from.
    #[error(
        "[mappings] directory {} is set with no [mappings] templates and no [cdr]: the contexts have no template to compile against",
        directory.display()
    )]
    NoTemplateSource {
        /// The FHIRconnect directory that was configured.
        directory: PathBuf,
    },
    /// A mapping set the server ships did not load.
    #[error("a shipped mapping set did not load")]
    Shipped {
        /// What its load reported.
        #[source]
        source: Box<crate::mappings::Error>,
    },
    /// A configured directory or a file in it could not be read.
    #[error("cannot read {}", path.display())]
    Read {
        /// The path that could not be read.
        path: PathBuf,
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// The CDR did not answer a template fetch with a template or a `404`.
    #[error("the CDR did not serve the template `{template}`")]
    Template {
        /// The template identifier that was asked for.
        template: String,
        /// What the fetch reported, the upstream status included.
        #[source]
        source: Box<crate::mappings::Error>,
    },
}

/// Where the operational templates the contexts compile against come from.
#[derive(Debug, Clone, Copy)]
pub enum Templates<'a> {
    /// Every `.opt` file under a directory, as OPT 1.4 XML.
    Directory(&'a Path),
    /// The CDR, one fetch per template identifier a context names.
    Cdr(&'a crate::cdr::CdrClient),
}

/// What one check reads.
#[derive(Debug, Clone, Copy, Default)]
pub struct Inputs<'a> {
    /// The FHIRconnect tree, when one is checked.
    pub fhirconnect: Option<&'a Path>,
    /// The sets the server ships that this deployment runs.
    pub shipped: &'a [Shipped],
    /// Where the FHIRconnect contexts take their templates from.
    pub templates: Option<Templates<'a>>,
    /// The OMOCL directory, when one is checked.
    pub omocl: Option<&'a Path>,
    /// The shipped OMOCL sets below it.
    pub shipped_omocl: &'a [OmoclSet],
}

/// Every diagnostic one check raised, in the order it raised them.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// The diagnostics, FHIRconnect first, then OMOCL.
    diagnostics: Vec<Diagnostic>,
    /// What was read.
    counts: Counts,
    /// The FHIRconnect sets, each on its own, when they loaded.
    sets: Vec<MappingSet>,
    /// The programs the contexts compiled into, in context-name order.
    programs: Vec<Arc<Program>>,
    /// The templates the contexts compiled against.
    templates: Vec<TemplateEntry>,
    /// The OMOCL files read.
    omocl_files: Vec<PathBuf>,
    /// The OMOCL set, when it loaded.
    omocl_set: Option<Arc<omocl::model::load::MappingSet>>,
    /// The FHIR Mapping Language files read.
    structuremap_files: Vec<PathBuf>,
    /// The maps and logical models they read into, when every one read.
    structuremaps: crate::structuremap::Set,
    /// The Web Template indices the contexts compiled against, by identifier.
    indexes: BTreeMap<String, Arc<WebTemplateIndex>>,
}

impl Report {
    /// Returns every diagnostic, errors and warnings, in the order raised.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Returns how much the check read and compiled.
    #[must_use]
    pub const fn counts(&self) -> Counts {
        self.counts
    }

    /// Returns the FHIRconnect sets, the shipped ones first, or none when one
    /// did not load.
    #[must_use]
    pub fn fhirconnect_sets(&self) -> &[MappingSet] {
        &self.sets
    }

    /// Returns the programs the contexts compiled into.
    #[must_use]
    pub fn programs(&self) -> &[Arc<Program>] {
        &self.programs
    }

    /// Returns the templates the contexts compiled against, by identifier.
    #[must_use]
    pub fn templates(&self) -> &[TemplateEntry] {
        &self.templates
    }

    /// Returns the Web Template indices the contexts compiled against.
    #[must_use]
    pub const fn indexes(&self) -> &BTreeMap<String, Arc<WebTemplateIndex>> {
        &self.indexes
    }

    /// Returns the OMOCL files read.
    #[must_use]
    pub fn omocl_files(&self) -> &[PathBuf] {
        &self.omocl_files
    }

    /// Returns the OMOCL set, when it loaded.
    #[must_use]
    pub fn omocl_set(&self) -> Option<&omocl::model::load::MappingSet> {
        self.omocl_set.as_deref()
    }

    /// Returns the FHIR Mapping Language files read.
    #[must_use]
    pub fn structuremap_files(&self) -> &[PathBuf] {
        &self.structuremap_files
    }

    /// Returns the maps and logical models the FHIR Mapping Language files
    /// read into, empty when one did not read.
    #[must_use]
    pub const fn structuremaps(&self) -> &crate::structuremap::Set {
        &self.structuremaps
    }

    /// Returns the report with `diagnostic` raised after every other.
    #[must_use]
    pub fn with_diagnostic(mut self, diagnostic: Diagnostic) -> Self {
        self.diagnostics.push(diagnostic);
        self
    }

    /// Returns how many diagnostics carry `severity`.
    #[must_use]
    pub fn count(&self, severity: Severity) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity() == severity)
            .count()
    }

    /// Whether the set loads: no diagnostic is an error.
    ///
    /// A warning is a disagreement the compiler accepted, so a set with
    /// warnings and no error is clean, the same rule `serve` starts by.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.count(Severity::Error) == 0
    }

    /// Returns the report as JSON: `clean`, `counts` and one object per
    /// diagnostic.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "clean": self.is_clean(),
            "counts": self.counts,
            "diagnostics": self.diagnostics.iter().map(|diagnostic| diagnostic_json(diagnostic, &diagnostic.file().display().to_string())).collect::<Vec<serde_json::Value>>(),
        })
    }
}

impl fmt::Display for Report {
    /// Renders one line per diagnostic, then a summary line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for diagnostic in &self.diagnostics {
            writeln!(f, "{diagnostic}")?;
        }
        let counts = self.counts;
        write!(
            f,
            "checked {} FHIRconnect files ({} contexts, {} programs over {} templates) and {} OMOCL files: {} errors, {} warnings",
            counts.fhirconnect_files,
            counts.contexts,
            counts.programs,
            counts.templates,
            counts.omocl_files,
            self.count(Severity::Error),
            self.count(Severity::Warning),
        )
    }
}

/// Returns one diagnostic in the serde form of [`Diagnostic`], its file named
/// `file`, so a wire answer never names a host directory.
///
/// # Panics
///
/// Never in practice: the serde form of a [`Diagnostic`] is a flat object of
/// strings, numbers and a string array, which `serde_json` always renders.
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "the serde form of a Diagnostic is a flat object of strings, numbers and a string array, which serde_json always renders"
)]
pub fn diagnostic_json(diagnostic: &Diagnostic, file: &str) -> serde_json::Value {
    let mut value =
        serde_json::to_value(diagnostic).expect("a diagnostic should render as a JSON object");
    if let Some(object) = value.as_object_mut() {
        object.insert(String::from("file"), serde_json::Value::from(file));
    }
    value
}

/// Returns `diagnostic` with its file named `file`, the form an operator
/// document carries, so a wire answer never names a host directory.
///
/// # Panics
///
/// Never in practice: the serde form [`diagnostic_json`] writes is the
/// diagnostic's own, with only its file text replaced, and a file is any
/// path, so it reads back.
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "a Diagnostic's own serde form, with only its file text replaced, reads back: the file is any path and every other field came from a valid Diagnostic"
)]
pub fn shown_diagnostic(diagnostic: &Diagnostic, file: &str) -> Diagnostic {
    serde_json::from_value(diagnostic_json(diagnostic, file))
        .expect("a diagnostic's own serde form should read back with another file")
}

/// Returns the inputs `settings` configures, the CDR `cdr` reaches serving
/// the templates when `[mappings] templates` is unset.
///
/// # Errors
///
/// Returns [`Error::NothingConfigured`] when neither mapping directory is
/// set, and [`Error::NoTemplateSource`] when the FHIRconnect tree is set with
/// neither a template directory nor a CDR.
pub fn inputs<'a>(
    settings: &'a Settings,
    cdr: Option<&'a crate::cdr::CdrClient>,
) -> Result<Inputs<'a>, Error> {
    let fhirconnect = settings.mapping_directory.as_deref();
    let omocl = settings.omocl_directory.as_deref();
    if !settings.maps_fhir() && omocl.is_none() && settings.shipped_omocl.is_empty() {
        return Err(Error::NothingConfigured);
    }
    // NOTE: no specification governs this: our own design; a template
    // directory is the operator's explicit choice, so it wins over the CDR.
    let templates = match (settings.mappings.as_ref(), cdr) {
        (Some(mappings), _) => Some(Templates::Directory(&mappings.templates)),
        (None, Some(client)) => Some(Templates::Cdr(client)),
        (None, None) => None,
    };
    if let (Some(directory), None) = (fhirconnect, templates) {
        return Err(Error::NoTemplateSource {
            directory: directory.to_path_buf(),
        });
    }
    Ok(Inputs {
        fhirconnect,
        shipped: &settings.shipped,
        templates,
        omocl,
        shipped_omocl: &settings.shipped_omocl,
    })
}

/// Checks the mapping set `inputs` names and returns every diagnostic.
///
/// The FHIRconnect files are loaded and validated as one set; when the set
/// loads, every context is compiled against its template and every warning
/// of a compiled program is reported too. The OMOCL files are loaded and
/// validated; OMOCL names no template, so they are compiled when a run first
/// meets a composition, never here.
///
/// # Errors
///
/// Returns [`Error::NoTemplateSource`] when a FHIRconnect tree comes with no
/// template source, [`Error::Read`] when a directory cannot be read, and
/// [`Error::Template`] when the CDR answers a template fetch with neither the
/// template nor a `404`.
pub async fn check(inputs: Inputs<'_>) -> Result<Report, Error> {
    let fhirconnect = match inputs.fhirconnect {
        Some(directory) => Some(
            crate::walk::mapping_files(directory)
                .and_then(Tree::read)
                .map_err(read_error)?,
        ),
        None => None,
    };
    let omocl = omocl_tree(&inputs)?;
    check_files(
        (fhirconnect.as_ref(), inputs.shipped),
        inputs.templates,
        omocl.as_ref(),
        None,
    )
    .await
}

/// Returns the OMOCL files `inputs` names, those of the directory over those of
/// the shipped sets; `None` when it names neither.
///
/// # Errors
///
/// Returns [`Error::Read`] when the directory cannot be read.
pub fn omocl_tree(inputs: &Inputs<'_>) -> Result<Option<Tree>, Error> {
    let own = match inputs.omocl {
        Some(directory) => crate::walk::files(directory, |path| {
            crate::walk::has_extension(path, &OMOCL_EXTENSIONS)
        })
        .and_then(Tree::read)
        .map_err(read_error)?,
        None if inputs.shipped_omocl.is_empty() => return Ok(None),
        None => Tree::default(),
    };
    Ok(Some(omop::below(own, inputs.omocl, inputs.shipped_omocl)))
}

/// Checks the FHIRconnect files of `own` with the `shipped` sets, the OMOCL files of
/// `omocl` and the FHIR Mapping Language maps of `structuremap`, each when
/// given, and returns every diagnostic.
///
/// This is [`check`] over trees in memory, so a caller checks a set that is
/// not a directory on disk, such as the provisioned files with the running
/// revision's beside them.
///
/// # Errors
///
/// Returns what [`check`] returns.
pub async fn check_files(
    (own, shipped): (Option<&Tree>, &[Shipped]),
    templates: Option<Templates<'_>>,
    omocl: Option<&Tree>,
    structuremap: Option<&Tree>,
) -> Result<Report, Error> {
    let mut report = Report::default();
    if own.is_some() || !shipped.is_empty() {
        check_fhirconnect(own, shipped, templates, &mut report).await?;
    }
    if let Some(tree) = omocl {
        report.counts.omocl_files = tree.len();
        match crate::mappings::tree::omocl_set(tree) {
            Ok(set) => report.omocl_set = Some(Arc::new(set)),
            Err(mut diagnostics) => report.diagnostics.append(&mut diagnostics),
        }
        report.omocl_files = tree.paths().map(Path::to_path_buf).collect();
    }
    if let Some(tree) = structuremap {
        match crate::mappings::tree::structuremap_set(tree) {
            Ok(set) => report.structuremaps = set,
            Err(mut diagnostics) => report.diagnostics.append(&mut diagnostics),
        }
        report.structuremap_files = tree.paths().map(Path::to_path_buf).collect();
    }
    Ok(report)
}

/// Loads, resolves and compiles the FHIRconnect files of `own` and the
/// `shipped` sets through the one load path.
async fn check_fhirconnect(
    own: Option<&Tree>,
    shipped: &[Shipped],
    templates: Option<Templates<'_>>,
    report: &mut Report,
) -> Result<(), Error> {
    report.counts.fhirconnect_files = own.map_or(0, Tree::len);
    for set in shipped {
        report.counts.fhirconnect_files += set.mappings().len();
    }
    let refused = |source| Error::Shipped {
        source: Box::new(source),
    };
    let mut sets = crate::mappings::shipped::load(shipped).map_err(refused)?;
    let own_set = match own.map(crate::mappings::tree::fhirconnect_set).transpose() {
        Ok(set) => set,
        Err(mut diagnostics) => {
            report.diagnostics.append(&mut diagnostics);
            return Ok(());
        }
    };
    let library =
        Library::of(&sets).map_err(|source| refused(crate::mappings::Error::Shipped(source)))?;
    sets.extend(own_set);
    let mut resolved = match (templates, own) {
        (Some(Templates::Directory(directory)), _) => {
            let mut found =
                compile::directory_templates(directory).map_err(|error| match error {
                    crate::mappings::Error::Read { path, source } => Error::Read { path, source },
                    other => Error::Template {
                        template: String::new(),
                        source: Box::new(other),
                    },
                })?;
            found.complete(&library);
            found
        }
        (Some(Templates::Cdr(client)), _) => cdr_templates(&sets, client, &library).await?,
        (None, None) => {
            let mut found = compile::Templates::default();
            found.complete(&library);
            found
        }
        (None, Some(tree)) => {
            return Err(Error::NoTemplateSource {
                directory: tree
                    .paths()
                    .next()
                    .and_then(Path::parent)
                    .map_or_default(Path::to_path_buf),
            });
        }
    };
    report.counts.contexts = sets.iter().map(|set| set.contexts().count()).sum();
    report.counts.templates = resolved.indexes.len();
    report.diagnostics.append(&mut resolved.diagnostics);
    let mut compiled = compile::compile(&sets, &resolved.indexes, &resolved.refusals);
    report.counts.programs = compiled.programs.len();
    report.diagnostics.append(&mut compiled.diagnostics);
    report.programs = compiled.programs;
    report.templates = resolved.entries;
    report.indexes = resolved.indexes;
    report.sets = sets;
    Ok(())
}

/// Returns the templates of `sets`: those `library` ships from there, the
/// others from the CDR `client` reaches.
async fn cdr_templates(
    sets: &[MappingSet],
    client: &crate::cdr::CdrClient,
    library: &Library,
) -> Result<compile::Templates, Error> {
    compile::cdr_templates(sets, client, library)
        .await
        .map_err(|source| Error::Template {
            template: match &source {
                crate::mappings::Error::TemplateFetch { template, .. }
                | crate::mappings::Error::TemplateRefused { template, .. } => template.clone(),
                _ => String::new(),
            },
            source: Box::new(source),
        })
}

/// Returns the check error a refused walk describes.
fn read_error(crate::walk::Error { path, source }: crate::walk::Error) -> Error {
    Error::Read { path, source }
}

/// Checks every literal concept id the OMOCL files of `files` write against the
/// vocabulary `resolver` reads, and returns a diagnostic per disagreement.
///
/// A file a load diagnostic names is left out and the rest is loaded again,
/// until the set loads or no file is left, so one refused file never hides
/// the literals of the others; the load diagnostics are [`check_files`]'s.
/// The rule is
/// [`omocl::model::semantic::check_concept_domains`]'s: a literal must be a
/// concept of the vocabulary and, where the CDM field definitions name a
/// domain for its column, a concept of that domain.
///
/// # Errors
///
/// Returns [`omop_cdm::vocabulary::LookupError`] when the database fails the
/// lookup.
pub async fn concept_domains(
    files: &Tree,
    resolver: &omop_cdm::vocabulary::ConceptResolver,
) -> Result<Vec<Diagnostic>, omop_cdm::vocabulary::LookupError> {
    let Some(set) = loadable_set(files) else {
        return Ok(Vec::new());
    };
    let literals: Vec<i32> = omocl::model::semantic::concept_literals(&set)
        .into_iter()
        .map(omocl::model::ast::ConceptId::get)
        .collect();
    let domains = resolver.domains(&literals).await?;
    let domain_of = |concept: omocl::model::ast::ConceptId| {
        domains
            .get(&concept.get())
            .map(|domain| omocl::model::ast::DomainId::new(domain.as_str()))
    };
    Ok(omocl::model::semantic::check_concept_domains(
        &set, &domain_of,
    ))
}

/// Loads the part of `files` that loads: each pass leaves out every file a
/// load diagnostic names, and `None` means no file is left.
fn loadable_set(files: &Tree) -> Option<omocl::model::load::MappingSet> {
    // NOTE: no specification governs this: our own design; the refused files are
    // reported by `check_files`, and the vocabulary pass checks every other file.
    let mut remaining = files.clone();
    while !remaining.is_empty() {
        match crate::mappings::tree::omocl_set(&remaining) {
            Ok(set) => return Some(set),
            Err(diagnostics) => {
                let refused: std::collections::BTreeSet<&Path> =
                    diagnostics.iter().map(Diagnostic::file).collect();
                let before = remaining.len();
                let mut kept = Tree::default();
                for (path, bytes) in remaining.iter() {
                    if !refused.contains(path) {
                        kept.insert(path, Arc::clone(bytes));
                    }
                }
                if kept.len() == before {
                    return None;
                }
                remaining = kept;
            }
        }
    }
    None
}
