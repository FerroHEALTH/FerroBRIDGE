// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOCL mapper `etl run` maps every composition with.
//!
//! The OMOCL files are read and validated once, at boot, from `[mappings]
//! omocl` and the running revision of the console's files, so a file that
//! does not load refuses the start. OMOCL maps by
//! archetype and names no template, so a program is compiled the first time a
//! composition of a template arrives, against the template the runner read
//! from the CDR, and kept for the rest of the run; a set that does not compile
//! against a template refuses each composition of it. The vocabulary is the
//! concept resolver of `omop-cdm` over the CDM database. No specification
//! governs this wiring: our own design.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;

use omocl::engine::Seams;
use omocl::engine::concept::ConceptSource;
use omocl::engine::concept::LookupError;
use omocl::engine::concept::Operator;
use omocl::engine::concept::VocabularyAliases;
use omocl::model::ast::ConceptId;
use omocl::model::load::MappingSet;
use omocl::model::semantic::FirstPartyConverters;
use omocl::resolve::program::Program;
use omop_cdm::graph::RecordGraph;
use omop_cdm::graph::report::Refusal;
use omop_cdm::value::CdmDate;
use omop_cdm::vocabulary::ConceptResolver;
use omop_cdm::vocabulary::Resolution;
use omop_cdm::vocabulary::ResolveError;
use omop_cdm::vocabulary::SourceKey;
use openehr_mapping_core::diagnostic::Diagnostic;
use openehr_mapping_core::index::WebTemplateIndex;

use crate::etl::Mapper;
use crate::etl::SourceComposition;
use crate::mappings::tree::Tree;

/// Why the OMOCL mapping set could not be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MapperError {
    /// The directory or a file in it could not be read.
    #[error("reading the OMOCL directory {}", path.display())]
    Read {
        /// The path that could not be read.
        path: PathBuf,
        /// The underlying failure.
        #[source]
        source: std::io::Error,
    },
    /// The directory holds no OMOCL file.
    #[error("the OMOCL directory {} holds no .yml or .yaml file", path.display())]
    Empty {
        /// The directory.
        path: PathBuf,
    },
    /// A file did not load or validate.
    #[error("the OMOCL mapping set does not load: {}", render(diagnostics))]
    Mappings {
        /// Every diagnostic the loader raised.
        diagnostics: Vec<Diagnostic>,
    },
}

/// Renders a diagnostic list on one line.
fn render(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<String>>()
        .join("; ")
}

/// Reads and validates every OMOCL file below `directory`.
///
/// # Errors
///
/// Returns [`MapperError::Read`] when the directory cannot be read,
/// [`MapperError::Empty`] when it holds no file, and [`MapperError::Mappings`]
/// with every diagnostic when a file does not load.
pub fn read_set(directory: &Path) -> Result<MappingSet, MapperError> {
    let files = crate::walk::files(directory, |path| {
        crate::walk::has_extension(path, &["yml", "yaml"])
    })
    .map_err(|crate::walk::Error { path, source }| MapperError::Read { path, source })?;
    if files.is_empty() {
        return Err(MapperError::Empty {
            path: directory.to_path_buf(),
        });
    }
    omocl::model::load::load_set(files, &FirstPartyConverters)
        .map_err(|diagnostics| MapperError::Mappings { diagnostics })
}

/// Validates the OMOCL files of `tree` as one set, through the same load the
/// operator reload checks them with; `directory` names the provisioned
/// directory in a refusal of an empty tree.
///
/// # Errors
///
/// Returns [`MapperError::Empty`] when the tree holds no file and
/// [`MapperError::Mappings`] with every diagnostic when a file does not load.
pub fn read_tree(tree: &Tree, directory: Option<&Path>) -> Result<MappingSet, MapperError> {
    if tree.is_empty() {
        return Err(MapperError::Empty {
            path: directory.map_or_default(Path::to_path_buf),
        });
    }
    tracing::info!(files = tree.len(), "the OMOCL mapping set is read");
    crate::mappings::tree::omocl_set(tree)
        .map_err(|diagnostics| MapperError::Mappings { diagnostics })
}

/// The OMOP vocabulary of the CDM database, as the engine asks it.
#[derive(Debug, Clone)]
pub struct CdmVocabulary {
    resolver: ConceptResolver,
    misses: Arc<Mutex<Misses>>,
}

/// The codes a loaded vocabulary gave no standard concept, counted by why and
/// then by `vocabulary_id`.
pub type Misses = BTreeMap<&'static str, BTreeMap<String, u64>>;

/// Returns why `resolution` reached no standard concept, `None` when it did.
#[must_use]
pub fn miss(resolution: &Resolution) -> Option<&'static str> {
    match resolution {
        Resolution::Standard { .. } | Resolution::Mapped { .. } => None,
        Resolution::Unmapped { source: None, .. } => {
            Some("the loaded vocabulary does not hold the code")
        }
        Resolution::Unmapped {
            source: Some(_), ..
        } => Some("the loaded vocabulary maps the code to no valid standard concept"),
    }
}

impl CdmVocabulary {
    /// Asks `resolver`.
    #[must_use]
    pub fn new(resolver: ConceptResolver) -> Self {
        Self {
            resolver,
            misses: Arc::new(Mutex::new(Misses::new())),
        }
    }

    /// Returns the codes asked so far, by this vocabulary and its clones, that
    /// reached no standard concept.
    #[must_use]
    pub fn misses(&self) -> Misses {
        // NOTE: no specification governs this: our own design; a count is added whole, so a
        // map a panicking thread left behind is still sound.
        self.misses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Returns the lookup error of a failed operator or domain query.
fn lookup(error: omop_cdm::vocabulary::LookupError) -> LookupError {
    LookupError {
        what: error.to_string(),
        source: Box::new(error),
    }
}

impl crate::etl::fhir_omop::priority::Hierarchy for CdmVocabulary {
    async fn descends(
        &self,
        descendant: i32,
        ancestor: i32,
    ) -> Result<bool, omop_cdm::vocabulary::LookupError> {
        self.resolver.descends(descendant, ancestor).await
    }
}

impl ConceptSource for CdmVocabulary {
    async fn resolve(&self, key: &SourceKey, date: &CdmDate) -> Result<Resolution, ResolveError> {
        let resolution = self.resolver.resolve(key, date).await?;
        if let Some(why) = miss(&resolution) {
            let mut misses = self.misses.lock().unwrap_or_else(PoisonError::into_inner);
            let count = misses
                .entry(why)
                .or_default()
                .entry(key.vocabulary().as_str().to_owned())
                .or_default();
            *count = count.saturating_add(1);
        }
        Ok(resolution)
    }

    fn operator(
        &self,
        operator: Operator,
    ) -> impl Future<Output = Result<Option<ConceptId>, LookupError>> + Send {
        let resolver = self.resolver.clone();
        async move {
            resolver
                .operator_concept(operator.symbol())
                .await
                .map(|id| id.map(|id| ConceptId::new(id.get())))
                .map_err(lookup)
        }
    }

    fn domain_concept(
        &self,
        domain: &str,
    ) -> impl Future<Output = Result<Option<ConceptId>, LookupError>> + Send {
        let resolver = self.resolver.clone();
        let domain = domain.to_owned();
        async move {
            resolver
                .domain_concept(&domain)
                .await
                .map(|id| id.map(|id| ConceptId::new(id.get())))
                .map_err(lookup)
        }
    }
}

/// The mapper over the loaded OMOCL set.
#[derive(Debug)]
pub struct OmoclMapper<S> {
    set: MappingSet,
    programs: Mutex<BTreeMap<String, Arc<Program>>>,
    vocabulary: S,
    aliases: VocabularyAliases,
}

impl<S: ConceptSource> OmoclMapper<S> {
    /// Maps with `set`, resolving concepts through `vocabulary`.
    #[must_use]
    pub fn new(set: MappingSet, vocabulary: S, aliases: VocabularyAliases) -> Self {
        Self {
            set,
            programs: Mutex::new(BTreeMap::new()),
            vocabulary,
            aliases,
        }
    }

    /// Returns the vocabulary the mapper resolves concepts through.
    #[must_use]
    pub const fn vocabulary(&self) -> &S {
        &self.vocabulary
    }

    /// Returns the program of `template`, compiling it on first use.
    fn program(&self, template: &WebTemplateIndex) -> Result<Arc<Program>, Refusal> {
        let mut programs = self
            .programs
            .lock()
            .map_err(|_poisoned| Refusal::new("the compiled OMOCL programs are poisoned"))?;
        if let Some(program) = programs.get(template.template_id()) {
            return Ok(Arc::clone(program));
        }
        let program = omocl::resolve::compile(&self.set, template, &FirstPartyConverters).map_err(
            |errors| {
                Refusal::new(format!(
                    "the OMOCL mappings do not compile against `{}`: {}",
                    template.template_id(),
                    errors
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<String>>()
                        .join("; ")
                ))
            },
        )?;
        programs.insert(template.template_id().to_owned(), Arc::clone(&program));
        Ok(program)
    }

    /// Maps one composition.
    async fn graph(&self, composition: &SourceComposition<'_>) -> Result<RecordGraph, Refusal> {
        let program = self.program(composition.template)?;
        let seams = Seams {
            concepts: &self.vocabulary,
            type_concept: ConceptId::new(composition.context.type_concept_id),
            aliases: &self.aliases,
            zone: &composition.context.zone,
        };
        let outcome = omocl::engine::run(
            &program,
            composition.composition,
            composition.template,
            &composition.source,
            composition.visit,
            &seams,
        )
        .await
        .map_err(|error| Refusal::new(ferrohealth_server::run::chain(&error)))?;
        Ok(outcome.into_parts().0)
    }
}

impl<S: ConceptSource> Mapper for OmoclMapper<S> {
    fn map(
        &self,
        composition: &SourceComposition<'_>,
    ) -> impl Future<Output = Result<RecordGraph, Refusal>> {
        self.graph(composition)
    }
}
