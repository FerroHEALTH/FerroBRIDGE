// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Checking and compiling the whole mapping set, then swapping it in.
//!
//! A reload compiles the provisioned files and the running revision's files
//! together, once for the check and once more for each lane that takes its
//! templates from another source, and only a set that compiled for every
//! lane replaces the running one: the facade's programs and search
//! declarations, the operations lane's programs, the FHIR Mapping Language
//! maps and the operator snapshot, each in one pointer swap. A request takes its set at entry, so a request in flight finishes on
//! the old set. No specification governs the reload: our own design.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use fhirconnect::operations::programs::ProgramSet;

use crate::check::Report;
use crate::check::Templates;
use crate::facade::Facade;
use crate::facade::programs::Programs;
use crate::facade::search::Catalog;
use crate::mappings::files::Sources;
use crate::mappings::shipped::Shipped;
use crate::mappings::shipped::omop;
use crate::mappings::shipped::omop::OmoclSet;
use crate::mappings::shipped::provision::Keeper;
use crate::mappings::tree::Tree;
use crate::operations::lane::OperationsLane;
use crate::operator::snapshot::Snapshot;

/// Why a set did not replace the running one.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReloadError {
    /// The set raised an error diagnostic; nothing was swapped.
    #[error("the mapping set does not compile")]
    Rejected(Box<Report>),
    /// The check could not run: a directory or the CDR did not answer.
    #[error("the mapping set could not be checked")]
    Check(#[source] crate::check::Error),
    /// The facade's own load refused the set.
    #[error("the FHIR facade did not load the mapping set")]
    Facade(#[source] crate::facade::programs::LoadError),
    /// The operations lane's own load refused the set.
    #[error("the FHIRconnect operations did not load the mapping set")]
    Operations(#[source] crate::mappings::Error),
    /// The mapping directories could not be listed.
    #[error("a mapping directory could not be read")]
    Read(#[source] crate::walk::Error),
    /// The CDR did not answer for the shipped templates.
    #[error("the templates of the shipped mapping sets could not be looked for in the CDR")]
    Templates(#[source] crate::mappings::Error),
    /// The operator API reloads nothing: no `[state]` is configured.
    #[error("the operator API has no reload configured")]
    Unconfigured,
}

/// Everything a reload compiles against.
#[derive(Debug, Clone, Default)]
pub struct Reloader {
    /// The provisioned FHIRconnect directory, named in an operations lane
    /// refusal. The console's FHIRconnect files are checked whenever there
    /// are any.
    pub fhirconnect: Option<PathBuf>,
    /// The sets the server ships that this deployment runs.
    pub shipped: Vec<Shipped>,
    /// The keeper of their templates in the CDR, asked again on each reload.
    pub keeper: Option<Arc<Keeper>>,
    /// The template directory, when one is configured.
    pub templates: Option<PathBuf>,
    /// The CDR the templates are fetched from otherwise.
    pub cdr: Option<crate::cdr::CdrClient>,
    /// The provisioned OMOCL directory. The console's OMOCL files are checked
    /// whenever there are any.
    pub omocl: Option<PathBuf>,
    /// The OMOCL sets the server ships, below those files.
    pub shipped_omocl: Vec<OmoclSet>,
    /// The facade, when it runs.
    pub facade: Option<Arc<Facade>>,
    /// The operations lane, when it runs.
    pub operations: Option<Arc<OperationsLane>>,
    /// The FHIR Mapping Language maps the inbound sources run.
    pub structuremaps: Option<Arc<crate::structuremap::Running>>,
}

/// A set that compiled for every lane, ready to swap in.
#[derive(Debug)]
pub struct Prepared {
    /// The operator snapshot of the set.
    snapshot: Snapshot,
    /// The facade's programs and search declarations.
    facade: Option<(Programs, Catalog)>,
    /// The operations lane's programs.
    operations: Option<ProgramSet>,
    /// The maps and logical models the inbound sources run.
    structuremaps: crate::structuremap::Set,
}

impl Prepared {
    /// Returns the check report of the set.
    #[must_use]
    pub const fn report(&self) -> &Report {
        self.snapshot.report()
    }
}

impl Reloader {
    /// Checks and compiles `sources` for every lane, each search declaration
    /// against the context it names.
    ///
    /// # Errors
    ///
    /// Returns [`ReloadError::Rejected`] with the report when a diagnostic is
    /// an error or a search declaration does not bind, and the other variants
    /// when a lane's own load refuses the set or an upstream does not answer.
    pub async fn prepare(&self, sources: &Sources) -> Result<Prepared, ReloadError> {
        let Sources {
            fhirconnect,
            declarations,
            omocl,
            structuremap,
        } = sources;
        let omocl = omop::below(omocl.clone(), self.omocl.as_deref(), &self.shipped_omocl);
        let templates = match (self.templates.as_deref(), self.cdr.as_ref()) {
            (Some(directory), _) => Some(Templates::Directory(directory)),
            (None, Some(client)) => Some(Templates::Cdr(client)),
            (None, None) => None,
        };
        if let Some(keeper) = self.keeper.as_ref() {
            keeper.settle().await.map_err(ReloadError::Templates)?;
        }
        let report = crate::check::check_files(
            (
                (self.fhirconnect.is_some() || !fhirconnect.is_empty()).then_some(fhirconnect),
                &self.shipped,
            ),
            templates,
            (self.omocl.is_some() || !omocl.is_empty()).then_some(&omocl),
            (!structuremap.is_empty()).then_some(structuremap),
        )
        .await
        .map_err(ReloadError::Check)?;
        if !report.is_clean() {
            return Err(ReloadError::Rejected(Box::new(report)));
        }
        let sets = report.fhirconnect_sets();
        let mut bound = declarations.clone();
        for set in &self.shipped {
            bound.append(set.searches());
        }
        let facade = match self.facade.as_ref() {
            Some(facade) if !sets.is_empty() => {
                Some(self.for_facade(facade, &report, &bound).await?)
            }
            None if !sets.is_empty() && !declarations.is_empty() => {
                let programs = crate::facade::programs::from_compiled(
                    report.programs().to_vec(),
                    report.indexes(),
                );
                bind(&report, &bound, &programs)?;
                None
            }
            _ => None,
        };
        let operations = match self.operations.as_ref() {
            Some(_lane) => Some(
                crate::mappings::load_selection(crate::mappings::Selection {
                    own: self
                        .fhirconnect
                        .as_deref()
                        .map(|directory| (directory, fhirconnect)),
                    shipped: &self.shipped,
                    templates: self.templates.as_deref(),
                    cdr: self.cdr.as_ref(),
                })
                .await
                .map_err(ReloadError::Operations)?,
            ),
            None => None,
        };
        let searches = facade
            .as_ref()
            .map_or_else(BTreeMap::new, |(programs, catalog)| {
                searches(programs, catalog)
            });
        let structuremaps = report.structuremaps().clone();
        Ok(Prepared {
            snapshot: Snapshot::new(report, searches),
            facade,
            operations,
            structuremaps,
        })
    }

    /// Returns the programs of `report` as `facade` runs them, with the search
    /// declarations `declared` bound to them.
    async fn for_facade(
        &self,
        facade: &Facade,
        report: &Report,
        declared: &Tree,
    ) -> Result<(Programs, Catalog), ReloadError> {
        let sets = report.fhirconnect_sets();
        let programs = if self.templates.is_none() {
            crate::facade::programs::from_compiled(report.programs().to_vec(), report.indexes())
        } else {
            let library = self.keeper.as_ref().map(|keeper| keeper.library());
            let indexes = crate::facade::programs::fetch_templates(sets, facade.client(), library)
                .await
                .map_err(ReloadError::Facade)?;
            crate::facade::programs::compile_sets(sets, &indexes).map_err(ReloadError::Facade)?
        }
        .kept_by(self.keeper.as_ref());
        crate::facade::programs::check_parties(&programs, facade.client().demographic().is_some())
            .map_err(ReloadError::Facade)?;
        crate::facade::programs::check_owned(&programs, &facade.owned_types())
            .map_err(ReloadError::Facade)?;
        let catalog = bind(report, declared, &programs)?;
        Ok((programs, catalog))
    }

    /// Swaps `prepared` in: the facade, the operations lane, then the
    /// snapshot this returns.
    #[must_use]
    pub fn apply(&self, prepared: Prepared) -> Snapshot {
        if let (Some(facade), Some((programs, catalog))) = (self.facade.as_ref(), prepared.facade) {
            facade.replace(programs, catalog);
        }
        if let (Some(lane), Some(programs)) = (self.operations.as_ref(), prepared.operations) {
            lane.replace(programs);
        }
        if let Some(running) = self.structuremaps.as_ref() {
            running.replace(prepared.structuremaps);
        }
        prepared.snapshot
    }
}

/// Binds the search declarations of `tree` to `programs`, refusing a set
/// with one that does not bind as `report` plus its diagnostic.
fn bind(report: &Report, tree: &Tree, programs: &Programs) -> Result<Catalog, ReloadError> {
    crate::facade::search::load_tree(tree, programs).map_err(|error| {
        let diagnostic = crate::mappings::compile::search_declaration(
            error.file(),
            ferrohealth_server::run::chain(&error),
        );
        ReloadError::Rejected(Box::new(report.clone().with_diagnostic(diagnostic)))
    })
}

/// Returns the search declaration file of each context `catalog` declares
/// for a type `programs` maps.
#[must_use]
pub fn searches(programs: &Programs, catalog: &Catalog) -> BTreeMap<String, PathBuf> {
    programs
        .resource_types()
        .iter()
        .flat_map(|resource_type| catalog.of_type(resource_type))
        .map(|declared| (declared.context().to_owned(), declared.file().to_path_buf()))
        .collect()
}
