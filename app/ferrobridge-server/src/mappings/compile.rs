// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one load path of a FHIRconnect set: read the files, resolve the
//! templates the contexts name, compile every context.
//!
//! Each step reports everything it found, every diagnostic and every refusal
//! with its typed cause, so the checker reports all of it and a lane refuses
//! on the first refusal with the error it has always answered. The operations
//! lane, the facade, the checker and the operator reload all load through
//! here. No specification governs the load path: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use fhirconnect::model::ast::keyword::ContextScope;
use fhirconnect::model::load::MappingSet;
use fhirconnect::resolve::program::Program;
use http::StatusCode;
use openehr_mapping_core::diagnostic::Diagnostic;
use openehr_mapping_core::diagnostic::DiagnosticCode;
use openehr_mapping_core::diagnostic::LanguageCode;
use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;

use crate::mappings::Error;
use crate::mappings::adl;
use crate::mappings::claims::Claims;
use crate::mappings::shipped::Library;
use crate::mappings::shipped::Template;

/// The extension an operational template file carries.
const TEMPLATE_EXTENSION: &str = "opt";

/// The code of a context whose template no template source provides.
pub const UNKNOWN_TEMPLATE: &str = "fb-unknown-template";

/// The code of a context that names no template identifier.
pub const NO_TEMPLATE_ID: &str = "fb-no-template-id";

/// The code of a context whose name another mapping set already has.
pub const CONTEXT_NAME: &str = "fb-context-name";

/// The code of a context whose profile another one already claims, with nothing
/// to tell a resource of the two apart ([`crate::mappings::claims`]).
pub const PROFILE_CLAIM: &str = "fb-profile-claim";

/// The code of a search declaration that does not bind to the set.
pub const SEARCH_DECLARATION: &str = "fb-search-declaration";

/// The code of a FHIR Mapping Language map outside the grammar of
/// `mapping.g4` (FHIR R5 §7.8).
pub const STRUCTUREMAP_SYNTAX: &str = "fb-structuremap-syntax";

/// The code of a map whose URL another map of the set carries.
pub const STRUCTUREMAP_URL: &str = "fb-structuremap-url";

/// The code of a JSON file of the map root that is no logical model
/// (FHIR R4 structuredefinition.html, `kind = logical`).
pub const STRUCTUREMAP_LOGICAL: &str = "fb-structuremap-logical";

/// Where one template came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateOrigin {
    /// A template file of the template directory.
    File(PathBuf),
    /// The CDR.
    Cdr,
    /// The templates the server ships for its own mapping sets.
    Shipped,
}

/// One template the contexts compiled against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateEntry {
    /// The template identifier.
    id: String,
    /// Where it came from.
    origin: TemplateOrigin,
}

impl TemplateEntry {
    /// Returns the template identifier.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns where it came from.
    #[must_use]
    pub const fn origin(&self) -> &TemplateOrigin {
        &self.origin
    }
}

/// Why a template a context names is missing from the compiled set.
#[derive(Debug)]
pub enum TemplateCause {
    /// No template source provides it: no `.opt` file of the directory
    /// carries the identifier.
    NotProvided,
    /// The CDR answered the fetch with this status and no template.
    NotHeld(StatusCode),
    /// The fetch reached an answer that is no Web Template, or the identifier
    /// is none the CDR route can carry.
    Unusable(Box<Error>),
}

/// One context a load refused, with its typed cause.
#[derive(Debug)]
pub enum Refusal {
    /// The context names no template identifier.
    NoTemplateId {
        /// The context's `metadata.name`.
        context: String,
        /// The context file.
        file: PathBuf,
    },
    /// The template the context names is missing.
    Template {
        /// The context's `metadata.name`.
        context: String,
        /// The template identifier it names.
        template: String,
        /// Why it is missing.
        cause: TemplateCause,
    },
    /// The context did not compile; the diagnostics say why.
    Compile {
        /// The context's `metadata.name`.
        context: String,
    },
}

/// The templates one source provided.
#[derive(Debug, Default)]
pub struct Templates {
    /// The Web Template indices, by template identifier.
    pub indexes: BTreeMap<String, Arc<WebTemplateIndex>>,
    /// Where each came from, in the order they were read.
    pub entries: Vec<TemplateEntry>,
    /// The templates a context names and the source did not provide.
    pub refusals: Vec<Refusal>,
    /// A diagnostic per template that did not build or was not provided.
    pub diagnostics: Vec<Diagnostic>,
}

/// The programs one set compiled into.
#[derive(Debug, Default)]
pub struct Compiled {
    /// The programs, in context-name order.
    pub programs: Vec<Arc<Program>>,
    /// The contexts that did not compile.
    pub refusals: Vec<Refusal>,
    /// Every refusal and every warning, in context-name order.
    pub diagnostics: Vec<Diagnostic>,
}

/// Builds the index of every template under `directory`.
///
/// An `.opt` file is an operational template in OPT 1.4, and every ADL 2
/// artefact (`.adls`, `.adlt`) is built into an OPT2 against the ADL 1.4
/// and ADL 2 archetypes of the directory. A node an ADL 1.4 archetype states no
/// occurrences of is mandatory, as that language says.
///
/// A file that does not build is a `template-build` diagnostic on that file,
/// and the other files still serve.
///
/// # Errors
///
/// Returns [`Error::Read`] when the directory or a file cannot be read.
pub fn directory_templates(directory: &Path) -> Result<Templates, Error> {
    let files = crate::walk::files(directory, |path| {
        crate::walk::has_extension(path, &[TEMPLATE_EXTENSION, adl::ADL14_EXTENSION])
            || crate::walk::has_extension(path, &adl::ADL2_EXTENSIONS)
    })
    .map_err(|crate::walk::Error { path, source }| Error::Read { path, source })?;
    let mut templates = Templates::default();
    let mut published = adl::AdlTree::default();
    let mut stated = adl::AdlTree::default();
    for path in files {
        let text = std::fs::read_to_string(&path).map_err(|source| Error::Read {
            path: path.clone(),
            source,
        })?;
        if !crate::walk::has_extension(&path, &[TEMPLATE_EXTENSION]) {
            let added = published
                .insert(&path, &text)
                .and_then(|()| stated.insert_as_adl2(&path, &text));
            if let Err(error) = added {
                templates.refuse_file(&path, &error);
            }
            continue;
        }
        match TemplateSource::opt14(&text).and_then(|source| WebTemplateIndex::build(&source)) {
            Ok(index) => templates.serve(&path, index),
            Err(error) => templates.refuse_file(&path, &error),
        }
    }
    for ((path, built), (_, stated)) in published.build().into_iter().zip(stated.build()) {
        match indexed(built, stated) {
            Ok(index) => templates.serve(&path, index),
            Err(error) => templates.refuse_file(&path, error.as_ref()),
        }
    }
    Ok(templates)
}

/// Returns the index of the template `built` over the archetypes as their files write
/// them, with what `stated`, the same template over their ADL 2 form, requires: ADL 1.4
/// leaves out an occurrence of `1..1` ([`WebTemplateIndex::requiring`]).
fn indexed(
    built: Result<TemplateSource, adl::AdlError>,
    stated: Result<TemplateSource, adl::AdlError>,
) -> Result<WebTemplateIndex, Box<dyn core::error::Error>> {
    let index = WebTemplateIndex::build(&built?)?;
    Ok(index.requiring(&WebTemplateIndex::build(&stated?)?))
}

impl Templates {
    /// Serves `index`, read from the file `path`.
    fn serve(&mut self, path: &Path, index: WebTemplateIndex) {
        self.entries.push(TemplateEntry {
            id: index.template_id().to_owned(),
            origin: TemplateOrigin::File(path.to_path_buf()),
        });
        self.indexes
            .insert(index.template_id().to_owned(), Arc::new(index));
    }

    /// Serves the shipped template `template`.
    fn serve_shipped(&mut self, template: &Template) {
        self.entries.push(TemplateEntry {
            id: template.id().to_owned(),
            origin: TemplateOrigin::Shipped,
        });
        self.indexes
            .insert(template.id().to_owned(), Arc::clone(template.index()));
    }

    /// Adds every template of `library` this source did not provide.
    pub fn complete(&mut self, library: &Library) {
        for template in library.iter() {
            if !self.indexes.contains_key(template.id()) {
                self.serve_shipped(template);
            }
        }
    }

    /// Records that the file `path` did not build, and why.
    fn refuse_file(&mut self, path: &Path, error: &dyn core::error::Error) {
        self.diagnostics.push(Diagnostic::error(
            path,
            DiagnosticCode::TemplateBuild,
            ferrohealth_server::run::chain(error),
        ));
    }
}

/// Fetches every template a context of `sets` names from the CDR `client`
/// reaches, once each, in identifier order.
///
/// A template `library` ships comes from there: a program that writes under it
/// waits until the CDR serves it as shipped ([`crate::mappings::shipped::holds`]).
/// A set of the site can map a template the server ships as well. Where the CDR serves that one as
/// shipped, the set is compiled against the form the shipped sets are, since the CDR serves the
/// archetypes in ADL 2 and a mapping can name what only their ADL 1.4 form has.
/// Of the others, a template the CDR does not hold, one that does not build and an
/// identifier the route cannot carry are refusals against the first
/// context, in name order, that names it.
///
/// # Errors
///
/// Returns the fetch's [`Error`] when the CDR answers with neither a
/// template nor a `404`, so an upstream failure never reads as a missing
/// template, and [`Error::Shipped`] when a shipped template does not build.
pub async fn cdr_templates(
    sets: &[MappingSet],
    client: &crate::cdr::CdrClient,
    library: &Library,
) -> Result<Templates, Error> {
    let mut wanted: BTreeMap<String, (String, PathBuf)> = BTreeMap::new();
    for context in sets.iter().flat_map(roots) {
        if let Some(template) = template_of(context) {
            wanted.entry(template).or_insert_with(|| {
                (
                    context.header().name().value().as_str().to_owned(),
                    context.file().to_path_buf(),
                )
            });
        }
    }
    let own = wanted.keys().filter(|id| library.get(id).is_none());
    let as_shipped = Library::among(own.cloned())?;
    let mut templates = Templates::default();
    for (template, (context, file)) in wanted {
        if let Some(shipped) = library.get(&template) {
            templates.serve_shipped(shipped);
            continue;
        }
        let cause = match crate::mappings::held_template(client, &template).await {
            Ok((held, index)) => {
                let shipped = as_shipped.get(&template);
                let shipped = shipped.filter(|one| one.difference(&held, &index).is_none());
                let index = shipped.map_or_else(|| Arc::new(index), |one| Arc::clone(one.index()));
                templates.entries.push(TemplateEntry {
                    id: template.clone(),
                    origin: TemplateOrigin::Cdr,
                });
                templates.indexes.insert(template, index);
                continue;
            }
            Err(Error::TemplateNotHeld { status, .. }) => TemplateCause::NotHeld(status),
            Err(error @ (Error::TemplateName { .. } | Error::CdrTemplate { .. })) => {
                TemplateCause::Unusable(Box::new(error))
            }
            Err(error) => return Err(error),
        };
        let (code, message) = match &cause {
            TemplateCause::NotHeld(status) => (
                language(UNKNOWN_TEMPLATE),
                format!("the CDR holds no template `{template}`: it answered {status}"),
            ),
            TemplateCause::Unusable(error) if matches!(**error, Error::CdrTemplate { .. }) => (
                DiagnosticCode::TemplateBuild,
                ferrohealth_server::run::chain(error.as_ref()),
            ),
            TemplateCause::Unusable(error) => (
                language(UNKNOWN_TEMPLATE),
                ferrohealth_server::run::chain(error.as_ref()),
            ),
            TemplateCause::NotProvided => (language(UNKNOWN_TEMPLATE), String::new()),
        };
        templates
            .diagnostics
            .push(Diagnostic::error(&file, code, message));
        templates.refusals.push(Refusal::Template {
            context,
            template,
            cause,
        });
    }
    Ok(templates)
}

/// Compiles every context of `sets` against the template it names in
/// `indexes`.
///
/// Each set compiles on its own, so a context reaches the models of its own
/// set alone. A context name is one program, so a set that names a context an
/// earlier set already compiled is refused.
///
/// A context whose template `skip` names was already refused where the
/// template was resolved, so it is passed over without a second refusal.
#[must_use]
pub fn compile(
    sets: &[MappingSet],
    indexes: &BTreeMap<String, Arc<WebTemplateIndex>>,
    skip: &[Refusal],
) -> Compiled {
    let mut compiled = Compiled::default();
    let mut names = BTreeSet::new();
    let mut claims = Claims::default();
    for (set, context) in sets
        .iter()
        .flat_map(|set| roots(set).map(move |context| (set, context)))
    {
        let file = context.file();
        let name = context.header().name().value();
        if !names.insert(name) {
            compiled.diagnostics.push(
                Diagnostic::error(
                    file,
                    language(CONTEXT_NAME),
                    "another mapping set already has a context of this name",
                )
                .with_mapping_name(name.clone()),
            );
            compiled.refusals.push(Refusal::Compile {
                context: name.as_str().to_owned(),
            });
            continue;
        }
        if let Some(pair) = claims.file(context).iter().find(|pair| pair.is_refused()) {
            compiled.diagnostics.push(
                Diagnostic::error(file, language(PROFILE_CLAIM), pair.explain())
                    .with_mapping_name(name.clone()),
            );
            compiled.refusals.push(Refusal::Compile {
                context: name.as_str().to_owned(),
            });
            continue;
        }
        let Some(template) = template_of(context) else {
            compiled.diagnostics.push(
                Diagnostic::error(
                    file,
                    language(NO_TEMPLATE_ID),
                    "the context names no template id",
                )
                .with_mapping_name(name.clone()),
            );
            compiled.refusals.push(Refusal::NoTemplateId {
                context: name.as_str().to_owned(),
                file: file.to_path_buf(),
            });
            continue;
        };
        let Some(index) = indexes.get(&template) else {
            let reported = skip.iter().any(|refusal| {
                matches!(refusal, Refusal::Template { template: missing, .. } if *missing == template)
            });
            if !reported {
                compiled.diagnostics.push(
                    Diagnostic::error(
                        file,
                        language(UNKNOWN_TEMPLATE),
                        format!("the context maps `{template}`, which no loaded template provides"),
                    )
                    .with_mapping_name(name.clone()),
                );
                compiled.refusals.push(Refusal::Template {
                    context: name.as_str().to_owned(),
                    template,
                    cause: TemplateCause::NotProvided,
                });
            }
            continue;
        };
        match fhirconnect::resolve::compile::compile(
            set,
            name,
            index,
            &fhir_types::r4::schema::SCHEMAS,
            &fhirconnect::engine::library::Library,
        ) {
            Ok(program) => {
                compiled
                    .diagnostics
                    .extend(program.warnings().iter().cloned());
                compiled.programs.push(program);
            }
            Err(mut diagnostics) => {
                compiled.diagnostics.append(&mut diagnostics);
                compiled.refusals.push(Refusal::Compile {
                    context: name.as_str().to_owned(),
                });
            }
        }
    }
    compiled
}

/// Returns the set of `sets` that holds the context called `name`.
#[must_use]
pub fn set_of<'s>(sets: &'s [MappingSet], name: &MappingName) -> Option<&'s MappingSet> {
    sets.iter().find(|set| {
        set.contexts()
            .any(|context| context.header().name().value() == name)
    })
}

/// Returns the root contexts of `set`: every context but a `scope: sub` one.
///
/// A sub-context "is never a root" and maps into the template of the context
/// that enters it
/// (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mapping-files/sub-contexts.adoc`,
/// §`scope` and §Rules), so it is compiled inside that context's program and
/// its own template is never fetched.
pub fn roots(
    set: &MappingSet,
) -> impl Iterator<Item = &fhirconnect::model::ast::ContextMappingFile> {
    set.contexts()
        .filter(|context| context.context().scope() == ContextScope::Root)
}

/// Returns the template identifier one context names, if it names one.
#[must_use]
pub fn template_of(context: &fhirconnect::model::ast::ContextMappingFile) -> Option<String> {
    context
        .context()
        .template
        .id
        .as_ref()
        .map(|located| located.value().clone())
}

/// Returns the load path's own diagnostic code `code`.
#[expect(
    clippy::expect_used,
    reason = "every caller passes one of this module's constants, each lowercase letters and hyphens"
)]
#[must_use]
fn language(code: &str) -> DiagnosticCode {
    DiagnosticCode::Language(
        LanguageCode::new(code).expect("the load path's codes should be in the code alphabet"),
    )
}

/// Returns the error diagnostic of a search declaration `file` that does not
/// bind to the set, `message` saying why.
#[must_use]
pub fn search_declaration(file: &Path, message: String) -> Diagnostic {
    Diagnostic::error(file, language(SEARCH_DECLARATION), message)
}

/// Returns the error diagnostic `code` of the map `file`, `message` saying
/// why.
#[must_use]
pub fn structuremap(file: &Path, code: &str, message: String) -> Diagnostic {
    Diagnostic::error(file, language(code), message)
}

/// Renders the error diagnostics of `diagnostics` as one line, each with its
/// file, its position and its code.
#[must_use]
pub fn render(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.severity() == openehr_mapping_core::diagnostic::Severity::Error
        })
        .map(ToString::to_string)
        .collect::<Vec<String>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::{NO_TEMPLATE_ID, SEARCH_DECLARATION, UNKNOWN_TEMPLATE, language};

    #[test]
    fn the_load_path_codes_are_in_the_code_alphabet() {
        for code in [NO_TEMPLATE_ID, SEARCH_DECLARATION, UNKNOWN_TEMPLATE] {
            assert_eq!(code, language(code).as_str());
        }
    }
}
