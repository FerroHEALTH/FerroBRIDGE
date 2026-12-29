// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Loading the mapping set and the templates it compiles against.
//!
//! A FHIRconnect context is compiled once, at boot, against the operational
//! template it names, so a mapping that does not resolve refuses the start
//! rather than the request that first touches it. The templates come from
//! `[mappings] templates` when it names a directory, and otherwise from the
//! CDR, which serves each one at `GET /definition/template/adl1.4/{id}`
//! (openEHR ITS-REST 1.1.0 §Definition). A set the server ships comes with
//! its templates, which the start puts into the CDR ([`shipped`]). [`compile`] is the one load path
//! the operations lane, the facade, the checker and the operator reload
//! share. No specification governs where the files live: our own design.

mod adl;
pub mod claims;
pub mod compile;
pub mod files;
pub mod revisions;
pub mod shipped;
pub mod test_cases;
pub mod tree;

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use fhirconnect::model::load::MappingSet;
use fhirconnect::operations::programs::ProgramSet;
use http::StatusCode;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;

use crate::config::MappingSettings;
use crate::config::Settings;
use crate::mappings::compile::Refusal;
use crate::mappings::compile::TemplateCause;
use crate::mappings::compile::Templates;
use crate::mappings::shipped::Library;
use crate::mappings::shipped::Shipped;
use crate::mappings::tree::Tree;

/// Why a mapping set did not load.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A configured directory could not be read.
    #[error("cannot read {}", path.display())]
    Read {
        /// The directory that could not be read.
        path: PathBuf,
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// A template file could not be written.
    #[error("cannot write {}", path.display())]
    Write {
        /// The path that could not be written.
        path: PathBuf,
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// A directory holds none of the files the lane needs.
    #[error("{} holds no {what}", path.display())]
    Empty {
        /// The directory that was searched.
        path: PathBuf,
        /// What was looked for.
        what: &'static str,
    },
    /// The operations lane has a mapping directory and nowhere to take its
    /// templates from.
    #[error(transparent)]
    NoTemplateSource(#[from] crate::config::error::NoTemplateSource),
    /// A template the CDR served did not build a Web Template.
    #[error("the template `{template}` the CDR served did not load")]
    CdrTemplate {
        /// The template identifier that was fetched.
        template: String,
        /// Why it was refused.
        #[source]
        source: Box<openehr_mapping_core::template::PathError>,
    },
    /// A context names a template identifier the CDR route cannot carry.
    #[error("`{template}` is no template identifier the CDR route can carry")]
    TemplateName {
        /// The identifier a context wrote.
        template: String,
        /// What the identifier's constructor reported.
        #[source]
        source: Box<crate::cdr::ids::IdError>,
    },
    /// The template fetch did not reach a documented answer.
    #[error("the CDR did not serve the template `{template}`")]
    TemplateFetch {
        /// The template identifier that was asked for.
        template: String,
        /// What the client reported, the upstream status included.
        #[source]
        source: Box<crate::cdr::error::CdrError>,
    },
    /// The CDR holds no template with the identifier a context names.
    #[error("the CDR holds no template `{template}`: it answered {status}")]
    TemplateNotHeld {
        /// The template identifier that was asked for.
        template: String,
        /// The status the CDR answered.
        status: StatusCode,
    },
    /// The CDR refused the template fetch.
    #[error("the CDR refused the template `{template}`: it answered {upstream}")]
    TemplateRefused {
        /// The template identifier that was asked for.
        template: String,
        /// The upstream status and body.
        upstream: Box<crate::cdr::error::Upstream>,
    },
    /// The templates of the shipped sets are not usable.
    #[error("the templates of the shipped mapping sets did not load")]
    Shipped(#[from] shipped::LibraryError),
    /// The CDR lacks a shipped template and the server may not store it.
    #[error(
        "the CDR holds no template `{template}`, which a shipped mapping set maps: load the file `ferrobridge mapping templates` writes, or set [mappings] store_templates"
    )]
    TemplateMissing {
        /// The template identifier.
        template: String,
    },
    /// The CDR holds another template under the identifier of a shipped one.
    #[error(
        "the CDR holds another template under the id `{template}` than the one this server ships: {difference}. A template is never replaced: take the set that maps it out of [mappings] shipped, or give the CDR the shipped template"
    )]
    TemplateDiffers {
        /// The template identifier both carry.
        template: String,
        /// Where the two differ first.
        difference: shipped::signature::Difference,
    },
    /// The CDR refused to store a shipped template.
    #[error("the CDR did not take the shipped template `{template}`: it answered {upstream}")]
    TemplateNotStored {
        /// The template identifier.
        template: String,
        /// The upstream status and body.
        upstream: Box<crate::cdr::error::Upstream>,
    },
    /// The upload of a shipped template reached no documented answer.
    #[error("the shipped template `{template}` could not be stored in the CDR")]
    TemplateStore {
        /// The template identifier.
        template: String,
        /// What the client reported, the upstream status included.
        #[source]
        source: Box<crate::cdr::error::CdrError>,
    },
    /// The mapping files did not pass the validation layers.
    #[error("the mapping set under {} is not valid: {report}", path.display())]
    Mappings {
        /// The directory the files came from.
        path: PathBuf,
        /// One line per refusal.
        report: String,
    },
    /// A context mapping names no template identifier.
    #[error("the context `{context}` names no template id")]
    NoTemplateId {
        /// The context mapping that names none.
        context: String,
    },
    /// A context mapping did not compile into a program.
    #[error("the context `{context}` did not compile: {report}")]
    Compile {
        /// The context mapping that was refused.
        context: String,
        /// One line per refusal.
        report: String,
    },
    /// A context mapping names a template no loaded template provides.
    #[error("the context `{context}` maps `{template}`, which no loaded template provides")]
    UnknownTemplate {
        /// The context mapping that named it.
        context: String,
        /// The template it named.
        template: String,
    },
    /// A compiled program did not join the set.
    #[error("the context `{context}` did not join the compiled set")]
    Insert {
        /// The context mapping that was refused.
        context: String,
        /// Why it was refused.
        #[source]
        source: fhirconnect::operations::programs::ProgramSetError,
    },
    /// A template index was still shared when the lane took ownership of it.
    #[error("the template `{template}` is still shared and cannot join the compiled set")]
    SharedTemplate {
        /// The template identifier.
        template: String,
    },
}

/// What the operations lane loads: the site's own files, the shipped sets,
/// and where the templates come from.
#[derive(Debug, Clone, Copy)]
pub struct Selection<'a> {
    /// The site's own mapping files with the directory a refusal names.
    pub own: Option<(&'a Path, &'a Tree)>,
    /// The sets the server ships that this deployment runs.
    pub shipped: &'a [Shipped],
    /// The template directory, which wins over the CDR.
    pub templates: Option<&'a Path>,
    /// The CDR the templates are fetched from otherwise.
    pub cdr: Option<&'a crate::cdr::CdrClient>,
}

/// Loads the mapping set the operations lane of `settings` runs, if any.
///
/// The lane is off when `[operations] enabled` is false or neither
/// `[mappings] directory` nor `[mappings] shipped` names a set. Otherwise the
/// templates come from `[mappings] templates` when it is set, and from the
/// CDR `cdr` reaches when it is not.
///
/// # Errors
///
/// Returns the errors of [`load_selection`].
pub async fn load_configured(
    settings: &Settings,
    cdr: Option<&crate::cdr::CdrClient>,
) -> Result<Option<ProgramSet>, Error> {
    if !settings.operations.enabled || !settings.maps_fhir() {
        return Ok(None);
    }
    let directory = settings.mapping_directory.as_deref();
    let tree = directory.map(mapping_tree).transpose()?;
    // NOTE: no specification governs this: our own design; a template
    // directory is the operator's explicit choice, so it wins over the CDR.
    load_selection(Selection {
        own: directory.zip(tree.as_ref()),
        shipped: &settings.shipped,
        templates: settings
            .mappings
            .as_ref()
            .map(|mappings| mappings.templates.as_path()),
        cdr,
    })
    .await
    .map(Some)
}

/// Loads every set `selection` names, compiled against its templates.
///
/// The templates are those of its directory with the shipped ones beside them,
/// or the ones the CDR serves. The shipped sets alone need neither: their templates are
/// shipped too.
///
/// The context files are read first, and every template identifier they name
/// is fetched once, in order, before any context compiles. A template the CDR
/// does not serve refuses the whole load, so the lane never starts half
/// loaded.
///
/// # Errors
///
/// Returns [`Error::NoTemplateSource`] for files of the site's own with
/// neither a template directory nor a CDR, [`Error::Read`], [`Error::Empty`] and [`Error::Mappings`] for the
/// files, [`Error::NoTemplateId`] for a context naming no template,
/// [`Error::Shipped`], [`Error::TemplateName`], [`Error::TemplateFetch`],
/// [`Error::TemplateNotHeld`], [`Error::TemplateRefused`] and
/// [`Error::CdrTemplate`] for a template no source serves, and the compile
/// errors of [`load`].
pub async fn load_selection(selection: Selection<'_>) -> Result<ProgramSet, Error> {
    let mut sets = shipped::load(selection.shipped)?;
    let own = selection
        .own
        .map(|(directory, tree)| read(directory, tree))
        .transpose()?;
    let mut templates = match (selection.templates, selection.cdr, selection.own) {
        (Some(directory), _, _) => template_directory(directory)?,
        (None, Some(client), _) => {
            // NOTE: no specification governs this: our own design; the program set takes
            // each index for its own, so the library is gone before it is built.
            let library = Library::of(&sets)?;
            sets.extend(own);
            let mut templates = compile::cdr_templates(&sets, client, &library).await?;
            drop(library);
            if !templates.refusals.is_empty() {
                return Err(refused(templates.refusals.swap_remove(0), ""));
            }
            return program_set(&sets, templates);
        }
        (None, None, None) => Templates::default(),
        (None, None, Some((directory, _))) => {
            return Err(Error::NoTemplateSource(
                crate::config::error::NoTemplateSource {
                    directory: directory.to_path_buf(),
                },
            ));
        }
    };
    templates.complete(&Library::of(&sets)?);
    sets.extend(own);
    program_set(&sets, templates)
}

/// Loads the mapping set `settings` names, compiled and ready to run.
///
/// Every `.opt` file under the template directory is read, and each context
/// compiles against the one it names.
///
/// # Errors
///
/// Returns [`Error`] when a directory cannot be read or holds nothing, when a
/// template does not build, when the mapping files do not validate, and when a
/// context does not compile against its template.
pub fn load(settings: &MappingSettings) -> Result<ProgramSet, Error> {
    let tree = mapping_tree(&settings.directory)?;
    let set = read(&settings.directory, &tree)?;
    program_set(
        std::slice::from_ref(&set),
        template_directory(&settings.templates)?,
    )
}

/// Returns the templates under `directory`, refusing one that does not build
/// and a directory that holds none.
fn template_directory(directory: &Path) -> Result<Templates, Error> {
    let templates = compile::directory_templates(directory)?;
    if !templates.diagnostics.is_empty() {
        return Err(Error::Mappings {
            path: directory.to_path_buf(),
            report: compile::render(&templates.diagnostics),
        });
    }
    if templates.indexes.is_empty() {
        return Err(Error::Empty {
            path: directory.to_path_buf(),
            what: "operational template",
        });
    }
    Ok(templates)
}

/// Reads the FHIRconnect files under `directory`, refusing an empty tree.
fn mapping_tree(directory: &Path) -> Result<Tree, Error> {
    let tree = crate::walk::mapping_files(directory)
        .and_then(Tree::read)
        .map_err(|crate::walk::Error { path, source }| Error::Read { path, source })?;
    if tree.is_empty() {
        return Err(Error::Empty {
            path: directory.to_path_buf(),
            what: "mapping file",
        });
    }
    Ok(tree)
}

/// Validates the mapping files of `tree`, named after `directory` in a
/// refusal.
fn read(directory: &Path, tree: &Tree) -> Result<MappingSet, Error> {
    tree::fhirconnect_set(tree).map_err(|diagnostics| Error::Mappings {
        path: directory.to_path_buf(),
        report: compile::render(&diagnostics),
    })
}

/// Compiles every context of `sets` against `templates` into the operations
/// lane's program set.
fn program_set(sets: &[MappingSet], templates: Templates) -> Result<ProgramSet, Error> {
    let compiled = compile::compile(sets, &templates.indexes, &templates.refusals);
    let report = compile::render(&compiled.diagnostics);
    if let Some(refusal) = compiled.refusals.into_iter().next() {
        return Err(refused(refusal, &report));
    }
    let mut programs = ProgramSet::new();
    for (template, index) in templates.indexes {
        // NOTE: no specification governs this: our own design; a program
        // holds no index, so the load path's handle is the only one left.
        let index = Arc::try_unwrap(index).map_err(|_shared| Error::SharedTemplate {
            template: template.clone(),
        })?;
        programs.insert_template(index);
    }
    for program in compiled.programs {
        log_warnings(&program);
        let context = program.context().as_str().to_owned();
        programs
            .insert_program(program)
            .map_err(|source| Error::Insert { context, source })?;
    }
    Ok(programs)
}

/// Returns the lane error the first refusal of a load describes, `report`
/// carrying the compile diagnostics.
fn refused(refusal: Refusal, report: &str) -> Error {
    match refusal {
        Refusal::NoTemplateId { context, .. } => Error::NoTemplateId { context },
        Refusal::Compile { context } => Error::Compile {
            context,
            report: report.to_owned(),
        },
        Refusal::Template {
            context,
            template,
            cause,
        } => match cause {
            TemplateCause::NotProvided => Error::UnknownTemplate { context, template },
            TemplateCause::NotHeld(status) => Error::TemplateNotHeld { template, status },
            TemplateCause::Unusable(error) => *error,
        },
    }
}
/// Fetches the template `template` names from the CDR, and returns it with its Web
/// Template index.
///
/// This is the one CDR template fetch at boot, which the operations lane and
/// the facade both call.
///
/// # Errors
///
/// Returns [`Error::TemplateName`] for an identifier the route cannot carry,
/// [`Error::TemplateNotHeld`] with the status when the CDR holds no such
/// template, [`Error::TemplateRefused`] with the upstream answer for a `400`,
/// [`Error::TemplateFetch`] when the call reaches no documented answer, and
/// [`Error::CdrTemplate`] when the template does not build a Web Template.
pub async fn held_template(
    client: &crate::cdr::CdrClient,
    template: &str,
) -> Result<(TemplateSource, WebTemplateIndex), Error> {
    let source = fetch(client, template).await?;
    let index = WebTemplateIndex::build(&source).map_err(|error| Error::CdrTemplate {
        template: template.to_owned(),
        source: Box::new(error),
    })?;
    Ok((source, index))
}

/// Fetches the template `template` names from the CDR.
async fn fetch(client: &crate::cdr::CdrClient, template: &str) -> Result<TemplateSource, Error> {
    let id = crate::cdr::ids::template_id(template).map_err(|source| Error::TemplateName {
        template: template.to_owned(),
        source: Box::new(source),
    })?;
    let outcome = client
        .template(&id)
        .await
        .map_err(|source| Error::TemplateFetch {
            template: template.to_owned(),
            source: Box::new(source),
        })?;
    match outcome {
        crate::cdr::template::TemplateOutcome::Found(source) => Ok(source),
        // NOTE: the client reports `UnknownTemplate` only for a `404` from both
        // definition routes (`definition-codegen.openapi.yaml`, ITS-REST 1.1.0).
        crate::cdr::template::TemplateOutcome::UnknownTemplate => Err(Error::TemplateNotHeld {
            template: template.to_owned(),
            status: StatusCode::NOT_FOUND,
        }),
        crate::cdr::template::TemplateOutcome::BadRequest(upstream) => {
            Err(Error::TemplateRefused {
                template: template.to_owned(),
                upstream: Box::new(upstream),
            })
        }
    }
}

/// Logs every warning a compiled program carries, once, as it loads.
///
/// A warning is a disagreement the compiler accepted, so the program runs and
/// the operator learns of it here. The record names the context, the file,
/// the line and the diagnostic code, and never the content of a mapping.
pub fn log_warnings(program: &fhirconnect::resolve::program::Program) {
    for warning in program.warnings() {
        tracing::warn!(
            context = %program.context(),
            file = %warning.file().display(),
            line = warning
                .position()
                .map_or(0, openehr_mapping_core::position::Position::line),
            code = %warning.code(),
            "a mapping context compiled with a warning"
        );
    }
}
