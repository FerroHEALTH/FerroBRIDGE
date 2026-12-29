// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The loaded mapping set: one compiled program per context, ready to run.
//!
//! A mapping directory is read once at boot: every FHIRconnect file is loaded
//! and validated, the operational template each context names is fetched from
//! the CDR, and the context is compiled against it into an immutable program
//! (no specification governs this: our own design). A mapping that does not
//! compile is a boot refusal, never a failure on the request that first
//! touches it.
//!
//! Selection is by the set of `meta.profile`. The engine chapter keys on
//! `meta.url`, which R4 does not define; the element is `meta.profile`, a list
//! (<https://hl7.org/fhir/R4/resource.html#Meta>), so matching is set
//! membership and every declared profile is considered.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use fhirconnect::model::load::MappingSet;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::binding::TemplateId;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::select::SelectError;
use fhirconnect::resolve::select::select_by_profile;
use http::StatusCode;
use openehr_mapping_core::diagnostic::Diagnostic;
use openehr_mapping_core::diagnostic::Severity;
use openehr_mapping_core::index::WebTemplateIndex;

use crate::facade::ingest::{Cause, Refused};
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::part;
use crate::mappings::compile::Refusal;
use crate::mappings::compile::TemplateCause;
use crate::mappings::shipped::Library;
use crate::mappings::shipped::Shipped;
use crate::mappings::shipped::holds::Holds;
use crate::mappings::shipped::provision::Keeper;

/// Why the mapping set did not load.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LoadError {
    /// The mapping directory could not be read.
    #[error("the mapping directory {} could not be read", path.display())]
    Directory {
        /// The path that was tried.
        path: PathBuf,
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// A mapping file is not valid FHIRconnect.
    #[error("the mapping files are not valid: {diagnostics}")]
    Mappings {
        /// Every diagnostic the load raised, rendered with its file, its line
        /// and its code.
        diagnostics: String,
    },
    /// A mapping set the server ships did not load.
    #[error("a shipped mapping set did not load")]
    Shipped {
        /// What its load reported.
        #[source]
        source: Box<crate::mappings::Error>,
    },
    /// A context names a template with no identifier.
    #[error("the context {context} names no template id")]
    NoTemplateId {
        /// The context that names none.
        context: String,
    },
    /// No fetched template provides the one a context names.
    #[error("no fetched template provides {template}, which the context {context} maps")]
    MissingTemplate {
        /// The template that was asked for.
        template: String,
        /// The context that names it.
        context: String,
    },
    /// The CDR does not hold the template a context names.
    #[error(
        "the CDR holds no template {template}, which the context {context} maps: it answered {status}"
    )]
    UnknownTemplate {
        /// The template that was asked for.
        template: String,
        /// The first context, in name order, that names it.
        context: String,
        /// The status the CDR answered.
        status: StatusCode,
    },
    /// The CDR did not serve a template a context names as a Web Template.
    #[error("the template {template}, which the context {context} maps, did not load from the CDR")]
    Fetch {
        /// The template that was asked for.
        template: String,
        /// The first context, in name order, that names it.
        context: String,
        /// What the fetch reported, the upstream status included.
        #[source]
        source: Box<crate::mappings::Error>,
    },
    /// A party context loaded and `[cdr] demographic` is off.
    #[error(
        "the context {context} is a party context, served over the ITS-REST 1.1.0 Demographic \
         API, DEVELOPMENT, and [cdr] demographic is off"
    )]
    DemographicOff {
        /// The party context.
        context: String,
    },
    /// Two party contexts map one resource type.
    #[error("the party contexts {first} and {second} both map {resource_type}")]
    SeveralParties {
        /// The resource type.
        resource_type: String,
        /// The first context, in name order.
        first: String,
        /// The second.
        second: String,
    },
    /// `[facade.party_search]` configures a type no party context serves.
    #[error(
        "facade.party_search.types.{resource_type} is configured, and no party context serves \
         {resource_type}"
    )]
    UnservedPartySearch {
        /// The resource type.
        resource_type: String,
    },
    /// A context maps a type the facade serves itself: `Basic` under
    /// `[facade.app_state]`, `Task` under `[facade.launch_task]`, `Endpoint`
    /// under `[facade.endpoint]`, `DocumentReference` and `List` under
    /// `[facade.mhd]`.
    #[error(
        "the context {context} maps {resource_type}, which the facade serves itself under \
         [facade.app_state], [facade.launch_task], [facade.endpoint] or [facade.mhd]"
    )]
    Owned {
        /// The context.
        context: String,
        /// The resource type.
        resource_type: String,
    },
}

/// One compiled context, with the template index it runs against.
#[derive(Debug, Clone)]
pub struct Loaded {
    /// The compiled program.
    program: Arc<Program>,
    /// The index of the template the program was compiled against.
    index: Arc<WebTemplateIndex>,
}

impl Loaded {
    /// Returns the compiled program.
    #[must_use]
    pub fn program(&self) -> &Arc<Program> {
        &self.program
    }

    /// Returns the index of the template the program runs against.
    #[must_use]
    pub fn index(&self) -> &Arc<WebTemplateIndex> {
        &self.index
    }

    /// Returns this program taken to write an inbound resource under its root
    /// at `place` in template order, or `None` when it has no root there
    /// ([`Program::writing_at`]).
    #[must_use]
    pub fn writing_at(&self, place: usize) -> Option<Self> {
        if place == self.program.inbound_place() {
            return Some(self.clone());
        }
        Some(Self {
            program: Arc::new(self.program.writing_at(place)?),
            index: Arc::clone(&self.index),
        })
    }
}

/// Every program this deployment loaded.
///
/// A party program (`Program::party`) is kept apart from the composition
/// programs: it is served over the Demographic API by [`crate::facade::party`],
/// and every composition lookup here leaves it out (no specification governs
/// a party context: our own design).
#[derive(Debug, Clone, Default)]
pub struct Programs {
    /// The composition programs, in context-name order.
    loaded: Vec<Loaded>,
    /// The composition programs alone, for the selection functions of
    /// `fhirconnect`.
    selectable: Vec<Arc<Program>>,
    /// The party programs, in context-name order.
    parties: Vec<Loaded>,
    /// The party programs over an earlier major version of a definition one of
    /// `parties` maps: they read what stands under it and write nothing.
    earlier: Vec<Loaded>,
    /// The shipped templates the CDR does not serve as shipped.
    holds: Arc<Holds>,
}

impl Programs {
    /// Returns a registry over `loaded`, ordered by context name.
    #[must_use]
    pub fn new(mut loaded: Vec<Loaded>) -> Self {
        loaded.sort_by(|left, right| {
            left.program
                .context()
                .as_str()
                .cmp(right.program.context().as_str())
        });
        let (parties, composition): (Vec<Loaded>, Vec<Loaded>) = loaded
            .into_iter()
            .partition(|entry| entry.program.party().is_some());
        let (earlier, parties) = parties.iter().cloned().partition(|entry| {
            parties.iter().any(|other| {
                other.program.resource() == entry.program.resource()
                    && crate::cdr::versions::succeeds(
                        other.program.template().id().as_str(),
                        entry.program.template().id().as_str(),
                    )
            })
        });
        let selectable = composition
            .iter()
            .map(|entry| Arc::clone(&entry.program))
            .collect();
        Self {
            loaded: composition,
            selectable,
            parties,
            earlier,
            holds: Arc::default(),
        }
    }

    /// Returns this registry with every program over a template of `holds`
    /// waiting for it.
    #[must_use]
    pub fn with_holds(self, holds: Arc<Holds>) -> Self {
        Self { holds, ..self }
    }

    /// Returns this registry with every program over a template `keeper` holds
    /// waiting for it, when there is one.
    #[must_use]
    pub fn kept_by(self, keeper: Option<&Arc<Keeper>>) -> Self {
        match keeper {
            Some(keeper) => self.with_holds(Arc::clone(keeper.holds())),
            None => self,
        }
    }

    /// Returns the R4 type a program stores on `template`, the first one's when there are
    /// several, `None` when no program does.
    #[must_use]
    pub(crate) fn resource_on(&self, template: &str) -> Option<&str> {
        let mut loaded = self.loaded.iter().map(Loaded::program);
        let program = loaded.find(|program| {
            fhirconnect::resolve::versions::reads(program.template().id().as_str(), template)
        })?;
        Some(program.resource().as_str())
    }

    /// Checks that no hold keeps `loaded` from running.
    ///
    /// # Errors
    ///
    /// Returns what [`Self::template_ready`] returns for its template.
    pub fn ready(&self, loaded: &Loaded) -> Result<(), Refused> {
        self.template_ready(loaded.program().template().id().as_str())
    }

    /// Checks that the CDR serves `template` as shipped, when the server ships
    /// it.
    ///
    /// # Errors
    ///
    /// Returns a `503` [`Refused`], `transient`, for a held template: nothing
    /// is wrong with the request, so the caller repeats it (FHIR R4
    /// `http.html` §3.1.0.4; `issue-type` `transient`).
    pub fn template_ready(&self, template: &str) -> Result<(), Refused> {
        match self.holds.of(template) {
            None => Ok(()),
            Some(_held) => Err(Refused::new(
                StatusCode::SERVICE_UNAVAILABLE,
                Issue::error(IssueType::Transient).diagnosing(format!(
                    "the record system does not serve the template {template} yet, which this request needs; repeat the request later"
                )),
            )
            .with_cause(Cause::TemplateHeld)),
        }
    }

    /// Returns how many programs were loaded.
    #[must_use]
    pub fn len(&self) -> usize {
        self.loaded
            .len()
            .saturating_add(self.parties.len())
            .saturating_add(self.earlier.len())
    }

    /// Whether no program was loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty() && self.parties.is_empty()
    }

    /// Returns the party programs, in context-name order.
    #[must_use]
    pub fn parties(&self) -> &[Loaded] {
        &self.parties
    }

    /// Returns the party program that serves `resource_type`, when one does.
    ///
    /// [`check_parties`] refuses a load with two party programs for one type,
    /// so the first is the only one.
    #[must_use]
    pub fn party(&self, resource_type: &str) -> Option<&Loaded> {
        self.parties
            .iter()
            .find(|entry| entry.program.resource().as_str() == resource_type)
    }

    /// Returns the program that reads a party of the template `stored` as the
    /// resource `serving` serves: `serving` itself, or the one over the earlier
    /// major version of its definition the party stands under.
    ///
    /// A CDR never moves a stored party to another definition, so a record made
    /// under the earlier one stays under it until its next update.
    #[must_use]
    pub fn reader<'a>(&'a self, serving: &'a Loaded, stored: &str) -> Option<&'a Loaded> {
        std::iter::once(serving)
            .chain(
                self.earlier
                    .iter()
                    .filter(|entry| entry.program.resource() == serving.program.resource()),
            )
            .find(|entry| {
                fhirconnect::resolve::versions::reads(
                    entry.program.template().id().as_str(),
                    stored,
                )
            })
    }

    /// Returns every loaded program, in context-name order.
    #[must_use]
    pub fn loaded(&self) -> &[Loaded] {
        &self.loaded
    }

    /// Returns the resource types at least one program maps, in order.
    ///
    /// The `CapabilityStatement` names exactly these, and a type outside the
    /// set answers `404` with `not-supported` on the wire (no specification
    /// governs this: our own design).
    #[must_use]
    pub fn resource_types(&self) -> BTreeSet<String> {
        self.loaded
            .iter()
            .map(|entry| String::from(entry.program.resource().as_str()))
            .collect()
    }

    /// Whether a program maps `resource_type` and every program that maps it
    /// only reads ([`fhirconnect::resolve::program::Program::read_only`]).
    #[must_use]
    pub fn read_only(&self, resource_type: &str) -> bool {
        let mut mapping = self
            .loaded
            .iter()
            .filter(|entry| entry.program.resource().as_str() == resource_type)
            .peekable();
        mapping.peek().is_some() && mapping.all(|loaded| loaded.program().read_only())
    }

    /// Whether a program creates a record from a resource of `resource_type`: one that
    /// does more than read, and whose resource is no part of an entry the template
    /// requires more of (`part::required_beside`).
    #[must_use]
    pub fn creates(&self, resource_type: &str) -> bool {
        self.loaded
            .iter()
            .filter(|entry| entry.program.resource().as_str() == resource_type)
            .any(|entry| !entry.program.read_only() && part::required_beside(entry).is_none())
    }

    /// Whether any program maps `resource_type`.
    #[must_use]
    pub fn supports(&self, resource_type: &str) -> bool {
        self.loaded
            .iter()
            .any(|entry| entry.program.resource().as_str() == resource_type)
    }

    /// Returns the resource types a `reference` mapping of some program
    /// creates and no program maps, in order.
    ///
    /// Going out of openEHR a `reference` mapping creates the resource it
    /// names (`types-of-mappings/concept-type/Reference.adoc`), and the facade
    /// serves it on its own, so these types are readable although no context
    /// maps them (no specification governs this: our own design).
    #[must_use]
    pub fn created_types(&self) -> BTreeSet<String> {
        let mut created = self.referenced_types();
        let mapped = self.resource_types();
        created.retain(|resource_type| !mapped.contains(resource_type));
        created
    }

    /// Returns every resource type a `reference` mapping of some program
    /// names, in order, whether a program maps it or not.
    ///
    /// These are the types a `reference` mapping reads going into openEHR, so
    /// they are the references worth resolving.
    #[must_use]
    pub fn referenced_types(&self) -> BTreeSet<String> {
        let mut referenced_by = BTreeSet::new();
        for entry in &self.loaded {
            referenced(entry.program.mappings(), &mut referenced_by);
        }
        referenced_by
    }

    /// Returns every resource type a reference in an inbound resource is
    /// resolved for: the [`Self::referenced_types`], and every type a program
    /// maps when a program writes a `link`, whose resource is committed by
    /// the context its profile names
    /// (`types-of-mappings/concept-type/concept-mappings.adoc`, §Linked
    /// mappings).
    #[must_use]
    pub fn resolved_types(&self) -> BTreeSet<String> {
        let mut wanted = self.referenced_types();
        if self
            .loaded
            .iter()
            .any(|entry| links(entry.program.mappings()))
        {
            wanted.extend(self.resource_types());
        }
        wanted
    }

    /// Whether `resource_type` is mapped by a program or created by one, so a
    /// read of it can answer.
    #[must_use]
    pub fn readable(&self, resource_type: &str) -> bool {
        self.supports(resource_type) || self.created_types().contains(resource_type)
    }

    /// Returns the program the claimed profiles select, pinned by `template`.
    ///
    /// # Errors
    ///
    /// Returns [`SelectError::NoMatch`] when no program claims one of the
    /// profiles, [`SelectError::Ambiguous`] when several do and `template`
    /// pins none, and [`SelectError::ProfileVersion`] when the only claimants
    /// pin another profile version.
    pub fn select(
        &self,
        claimed: &[String],
        template: Option<&TemplateId>,
    ) -> Result<&Loaded, SelectError> {
        let chosen = select_by_profile(&self.selectable, claimed, template)?;
        self.loaded
            .iter()
            .find(|entry| Arc::ptr_eq(&entry.program, chosen))
            .ok_or_else(|| SelectError::NoMatch {
                wanted: format!("the profiles [{}]", claimed.join(", ")),
            })
    }

    /// Returns the program compiled from the context named `context`.
    #[must_use]
    pub fn by_context(&self, context: &str) -> Option<&Loaded> {
        self.loaded
            .iter()
            .find(|entry| entry.program.context().as_str() == context)
    }

    /// Returns every candidate context that claims one of `claimed`.
    ///
    /// An ambiguous selection reports these, so a caller learns which
    /// `templateId` would pin the choice.
    #[must_use]
    pub fn candidates(&self, claimed: &[String]) -> Vec<String> {
        self.loaded
            .iter()
            .filter(|entry| {
                claimed.iter().any(|entry_url| {
                    entry_url.split('|').next().unwrap_or(entry_url)
                        == entry.program.profile().url().as_str()
                })
            })
            .map(|entry| {
                format!(
                    "{} ({})",
                    entry.program.context(),
                    entry.program.template().id()
                )
            })
            .collect()
    }
}

/// Adds every resource type a `reference` mapping among `mappings` names to
/// `created`, through slots, nested references and `followedBy`.
fn referenced(mappings: &[Mapping], created: &mut BTreeSet<String>) {
    for mapping in mappings {
        match *mapping.method() {
            Method::Reference {
                ref resource,
                ref mappings,
            } => {
                created.insert(String::from(resource.as_str()));
                referenced(mappings, created);
            }
            Method::Slot { ref mappings, .. } | Method::SlotContext { ref mappings, .. } => {
                referenced(mappings, created);
            }
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => {}
        }
        referenced(mapping.followed_by(), created);
    }
}

/// Returns whether any of `mappings`, or a mapping under one, writes a
/// `link`.
fn links(mappings: &[Mapping]) -> bool {
    mappings.iter().any(|mapping| {
        let inner = match *mapping.method() {
            Method::Link { .. } => return true,
            Method::Reference { ref mappings, .. }
            | Method::Slot { ref mappings, .. }
            | Method::SlotContext { ref mappings, .. } => links(mappings),
            Method::Value | Method::Programmed { .. } | Method::Participation { .. } => false,
        };
        inner || links(mapping.followed_by())
    })
}

/// Checks the party programs of a load against the Demographic API gate.
///
/// A party program is served over the ITS-REST 1.1.0 Demographic API, which
/// the release marks `x-status: DEVELOPMENT`, so it loads only when
/// `[cdr] demographic` is set; and one resource type is served by one party
/// program, but for those that only read an earlier version of its definition (no specification governs this: our own design).
///
/// # Errors
///
/// Returns [`LoadError::DemographicOff`] for a party program with the gate
/// off and [`LoadError::SeveralParties`] for two party programs of one type.
pub fn check_parties(programs: &Programs, demographic: bool) -> Result<(), LoadError> {
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for entry in programs.parties() {
        let context = entry.program.context().as_str();
        if !demographic {
            return Err(LoadError::DemographicOff {
                context: context.to_owned(),
            });
        }
        let resource_type = entry.program.resource().as_str();
        if let Some(first) = seen.insert(resource_type, context) {
            return Err(LoadError::SeveralParties {
                resource_type: resource_type.to_owned(),
                first: first.to_owned(),
                second: context.to_owned(),
            });
        }
    }
    Ok(())
}

/// Checks that no program maps one of `owned`, the types the facade serves
/// itself, which would leave the program unreachable (no specification
/// governs this: our own design).
///
/// # Errors
///
/// Returns [`LoadError::Owned`] naming the first such context.
pub fn check_owned(programs: &Programs, owned: &[&str]) -> Result<(), LoadError> {
    programs
        .loaded()
        .iter()
        .chain(programs.parties())
        .find(|entry| owned.contains(&entry.program.resource().as_str()))
        .map_or(Ok(()), |entry| {
            Err(LoadError::Owned {
                context: entry.program.context().as_str().to_owned(),
                resource_type: entry.program.resource().as_str().to_owned(),
            })
        })
}

/// Checks that every type `[facade.party_search]` configures is served by a
/// party program of the load.
///
/// A configured search of a type no party context serves would never run, so
/// the boot refuses it (no specification governs this: our own design).
///
/// # Errors
///
/// Returns [`LoadError::UnservedPartySearch`] for the first such type.
pub fn check_party_search(
    programs: &Programs,
    search: Option<&crate::facade::search::party::PartySearch>,
) -> Result<(), LoadError> {
    let Some(search) = search else {
        return Ok(());
    };
    match search
        .types()
        .find(|resource_type| programs.party(resource_type).is_none())
    {
        Some(resource_type) => Err(LoadError::UnservedPartySearch {
            resource_type: resource_type.to_owned(),
        }),
        None => Ok(()),
    }
}

/// Returns the FHIRconnect files under `directory`, sorted.
///
/// # Errors
///
/// Returns [`LoadError::Directory`] when the directory cannot be listed.
pub fn mapping_files(directory: &Path) -> Result<Vec<PathBuf>, LoadError> {
    crate::walk::mapping_files(directory)
        .map_err(|crate::walk::Error { path, source }| LoadError::Directory { path, source })
}

/// Reads and validates the mapping set under `directory`.
///
/// # Errors
///
/// Returns [`LoadError::Directory`] when the directory cannot be listed and
/// [`LoadError::Mappings`] when a file is not valid FHIRconnect.
pub fn read_set(directory: &Path) -> Result<MappingSet, LoadError> {
    let tree = crate::mappings::tree::Tree::read(mapping_files(directory)?)
        .map_err(|crate::walk::Error { path, source }| LoadError::Directory { path, source })?;
    crate::mappings::tree::fhirconnect_set(&tree)
        .map_err(|diagnostics| mappings_error(&diagnostics))
}

/// Reads the sets a facade runs: each of `shipped`, then the site's own set
/// under `directory`.
///
/// # Errors
///
/// Returns [`LoadError::Shipped`] for a shipped set that does not load, and
/// the errors of [`read_set`].
pub fn read_sets(
    shipped: &[Shipped],
    directory: Option<&Path>,
) -> Result<Vec<MappingSet>, LoadError> {
    let mut sets =
        crate::mappings::shipped::load(shipped).map_err(|source| LoadError::Shipped {
            source: Box::new(source),
        })?;
    sets.extend(directory.map(read_set).transpose()?);
    Ok(sets)
}

/// Compiles every context of `sets` against the templates in `indexes`.
///
/// `indexes` is keyed by template identifier; a context whose template is
/// absent is a refusal, because a mapping cannot name a template the CDR has
/// not loaded (no specification governs this: our own design).
///
/// # Errors
///
/// Returns [`LoadError::NoTemplateId`] for a context naming no template,
/// [`LoadError::MissingTemplate`] for one whose template is absent, and
/// [`LoadError::Mappings`] for a context that does not compile.
pub fn compile_sets(
    sets: &[MappingSet],
    indexes: &BTreeMap<String, Arc<WebTemplateIndex>>,
) -> Result<Programs, LoadError> {
    let compiled = crate::mappings::compile::compile(sets, indexes, &[]);
    if let Some(refusal) = compiled.refusals.into_iter().next() {
        return Err(match refusal {
            Refusal::NoTemplateId { file, .. } => LoadError::NoTemplateId {
                context: file.display().to_string(),
            },
            Refusal::Template {
                context, template, ..
            } => LoadError::MissingTemplate { template, context },
            Refusal::Compile { .. } => mappings_error(
                &compiled
                    .diagnostics
                    .iter()
                    .filter(|diagnostic| diagnostic.severity() == Severity::Error)
                    .cloned()
                    .collect::<Vec<Diagnostic>>(),
            ),
        });
    }
    Ok(from_compiled(compiled.programs, indexes))
}

/// Returns the registry of `programs`, each with the index of the template it
/// compiled against.
#[must_use]
pub fn from_compiled(
    programs: Vec<Arc<Program>>,
    indexes: &BTreeMap<String, Arc<WebTemplateIndex>>,
) -> Programs {
    let loaded = programs
        .into_iter()
        .filter_map(|program| {
            crate::mappings::log_warnings(&program);
            // NOTE: no specification governs this: our own design; the load
            // path compiled each program against an index of this map.
            let index = indexes
                .get(program.template().id().as_str())
                .map(Arc::clone)?;
            Some(Loaded { program, index })
        })
        .collect();
    Programs::new(loaded)
}

/// Returns the templates every context of `sets` names: those `library` ships
/// from there, the others fetched from the CDR.
///
/// Each is fetched once, through [`crate::mappings::held_template`],
/// and a refusal names the first context, in name order, that maps it.
///
/// # Errors
///
/// Returns [`LoadError::NoTemplateId`] for a context naming no template,
/// [`LoadError::UnknownTemplate`] with the upstream status when the CDR holds
/// no such template, and [`LoadError::Fetch`] for every other fetch that does
/// not yield a Web Template.
pub async fn fetch_templates(
    sets: &[MappingSet],
    client: &crate::cdr::CdrClient,
    library: Option<&Library>,
) -> Result<BTreeMap<String, Arc<WebTemplateIndex>>, LoadError> {
    let none = Library::default();
    let library = library.unwrap_or(&none);
    if let Some(context) = sets
        .iter()
        .flat_map(crate::mappings::compile::roots)
        .find(|context| crate::mappings::compile::template_of(context).is_none())
    {
        return Err(LoadError::NoTemplateId {
            context: context.file().display().to_string(),
        });
    }
    let templates = match crate::mappings::compile::cdr_templates(sets, client, library).await {
        Ok(templates) => templates,
        Err(source) => {
            let template = match &source {
                crate::mappings::Error::TemplateFetch { template, .. }
                | crate::mappings::Error::TemplateRefused { template, .. } => template.clone(),
                _ => String::new(),
            };
            let context = sets
                .iter()
                .flat_map(crate::mappings::compile::roots)
                .find(|context| {
                    crate::mappings::compile::template_of(context).as_deref()
                        == Some(template.as_str())
                })
                .map_or_default(|context| context.header().name().value().as_str().to_owned());
            return Err(LoadError::Fetch {
                template,
                context,
                source: Box::new(source),
            });
        }
    };
    if let Some(Refusal::Template {
        context,
        template,
        cause,
    }) = templates.refusals.into_iter().next()
    {
        return Err(match cause {
            TemplateCause::NotHeld(status) => LoadError::UnknownTemplate {
                template,
                context,
                status,
            },
            TemplateCause::Unusable(source) => LoadError::Fetch {
                template,
                context,
                source,
            },
            TemplateCause::NotProvided => LoadError::MissingTemplate { template, context },
        });
    }
    Ok(templates.indexes)
}

/// Returns the refusal a diagnostic list describes.
fn mappings_error(diagnostics: &[Diagnostic]) -> LoadError {
    LoadError::Mappings {
        diagnostics: crate::mappings::compile::render(diagnostics),
    }
}

#[cfg(test)]
mod tests {
    use super::{Programs, mapping_files, read_set};

    #[test]
    fn a_set_that_does_not_load_names_every_diagnostic() {
        let root = tempfile::tempdir().expect("a directory");
        for name in ["first.yml", "second.yml"] {
            std::fs::write(root.path().join(name), "metadata: \"a\" b\n").expect("a file");
        }
        let refused = read_set(root.path())
            .expect_err("neither file is YAML")
            .to_string();
        for name in ["first.yml:1:", "second.yml:1:"] {
            assert!(refused.contains(name), "{name} is named: {refused}");
        }
    }

    #[test]
    fn an_empty_registry_supports_no_type() {
        let programs = Programs::default();
        assert!(programs.is_empty());
        assert_eq!(0, programs.len());
        assert!(!programs.supports("Condition"));
        assert!(programs.resource_types().is_empty());
    }

    #[test]
    fn only_yaml_files_are_read_and_the_order_is_stable() {
        let directory = tempfile::tempdir().expect("a temporary directory");
        for name in ["b.yml", "a.yaml", "notes.txt", "c.YML"] {
            std::fs::write(directory.path().join(name), "x: 1\n").expect("a fixture file");
        }
        std::fs::create_dir_all(directory.path().join("nested")).expect("a nested directory");
        std::fs::write(directory.path().join("nested/d.yml"), "x: 1\n").expect("a fixture file");
        let found = mapping_files(directory.path()).expect("the directory lists");
        let names: Vec<String> = found
            .iter()
            .filter_map(|path| path.file_name().and_then(std::ffi::OsStr::to_str))
            .map(str::to_owned)
            .collect();
        assert_eq!(
            vec![
                String::from("a.yaml"),
                String::from("b.yml"),
                String::from("c.YML"),
                String::from("d.yml"),
            ],
            names
        );
    }

    #[test]
    fn a_directory_that_does_not_exist_is_a_refusal() {
        let error = mapping_files(std::path::Path::new("/ferrobridge/no/such/directory"))
            .expect_err("an absent directory is refused");
        assert!(format!("{error}").contains("could not be read"), "{error}");
    }
}
