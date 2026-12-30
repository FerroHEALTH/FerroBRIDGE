// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The mapping sets the server ships, and the templates they map over.
//!
//! `[mappings] shipped` names the sets a deployment runs. Each set is one
//! FHIRconnect project of the `eehrxf` crate and loads on its own, so two
//! sets, or a set and the site's own files, may each hold a mapping of the
//! same name. [`Library`] holds the templates the sets map over, each in the
//! form a published route of the CDR takes it in, [`provision`] settles them in
//! the CDR, [`signature`] says whether one the CDR holds is the shipped one, and
//! [`holds`] says which ones it does not serve yet. No specification governs which
//! mappings a server ships: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use eehrxf::mappings::Project;
use fhirconnect::model::load::MappingSet;
use openehr_adl::assemble::parse_artefact;
use openehr_adl::opt::ProfileSpec;
use openehr_adl::opt::profile_opt;
use openehr_adl::parse::Dialect;
use openehr_adl::print::PrintError;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;
use openehr_am::v2_4::aom2::archetype::authored_archetype::AuthoredArchetype;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::PathError;
use openehr_mapping_core::template::TemplateSource;

use crate::cdr::template::TemplateForm;
use crate::mappings::Error;
use crate::mappings::adl::AdlError;
use crate::mappings::adl::AdlTree;
use crate::mappings::adl::Built;
use crate::mappings::compile;
use crate::mappings::shipped::signature::Difference;
use crate::mappings::tree::Tree;
use crate::mappings::tree::fhirconnect_set;

pub mod holds;
pub mod messages;
pub mod omop;
mod omop_sources;
pub mod provision;
pub mod signature;
mod sources;

/// The directory a file of a shipped set is named under, before the set's name.
pub const SHIPPED_ROOT: &str = "shipped";

/// Every set the server ships, in name order.
static SETS: [Project; 13] = [
    eehrxf::mappings::ANNEX_X,
    eehrxf::mappings::EPS,
    eehrxf::mappings::EUVAC,
    eehrxf::mappings::HDR,
    eehrxf::mappings::hl7v2::ALLERGY,
    eehrxf::mappings::hl7v2::DOCUMENT,
    eehrxf::mappings::hl7v2::LABORATORY,
    eehrxf::mappings::hl7v2::VACCINATION,
    eehrxf::mappings::hl7v2::VISIT,
    eehrxf::mappings::IMAGING,
    eehrxf::mappings::LABORATORY,
    eehrxf::mappings::MPD,
    eehrxf::mappings::TEST_REPORT,
];

/// The party contexts of the shipped sets, whose resources are read and
/// written over the CDR's Demographic API.
const PARTY_CONTEXTS: [&str; 5] = [
    "ferrobridge_ehds_health_professional.context.yml",
    "ferrobridge_ehds_organisation.context.yml",
    "ferrobridge_ehds_patient.context.yml",
    "ferrobridge_ehds_patient_v1.context.yml",
    "ferrobridge_ehds_related_person.context.yml",
];

/// One mapping set the server ships.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Shipped {
    /// The project of the set.
    project: &'static Project,
    /// Whether the set serves its party contexts.
    parties: bool,
}

impl fmt::Debug for Shipped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Shipped").field(&self.name()).finish()
    }
}

impl Shipped {
    /// Returns every set the server ships, in name order.
    pub fn all() -> impl Iterator<Item = Self> {
        SETS.iter().map(|project| Self {
            project,
            parties: true,
        })
    }

    /// Returns the set called `name`, when the server ships it.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::all().find(|set| set.name() == name)
    }

    /// Returns the set with its party contexts when `parties`, and without
    /// them otherwise: a CDR with no Demographic API serves no party, and the
    /// clinical contexts of the set need none (no specification governs this:
    /// our own design).
    #[must_use]
    pub const fn with_parties(self, parties: bool) -> Self {
        Self { parties, ..self }
    }

    /// Returns the party contexts the set leaves out, by file name.
    pub fn left_out(self) -> impl Iterator<Item = &'static str> {
        self.project
            .files()
            .iter()
            .map(|file| file.name)
            .filter(move |name| !self.keeps(name))
    }

    /// Whether the set runs the file called `name`.
    fn keeps(self, name: &str) -> bool {
        self.parties || !PARTY_CONTEXTS.contains(&name)
    }

    /// Returns the name `[mappings] shipped` takes.
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.project.directory()
    }

    /// Returns the mapping files of the set.
    #[must_use]
    pub fn mappings(self) -> Tree {
        self.tree(self.project.files())
    }

    /// Returns the search declarations of the set.
    #[must_use]
    pub fn searches(self) -> Tree {
        self.tree(self.project.searches())
    }

    /// Returns `files` as a tree, each under `shipped/<set>/`.
    fn tree(self, files: &[eehrxf::mappings::File]) -> Tree {
        let root = PathBuf::from(SHIPPED_ROOT).join(self.name());
        let mut tree = Tree::default();
        for file in files.iter().filter(|file| self.keeps(file.name)) {
            tree.insert(root.join(file.name), Arc::from(file.text.as_bytes()));
        }
        tree
    }
}

/// Says which party contexts the sets `shipped` run without.
pub fn say_left_out(shipped: &[Shipped]) {
    for set in shipped {
        let left_out: Vec<&str> = set.left_out().collect();
        if !left_out.is_empty() {
            tracing::info!(
                lane = "facade",
                set = set.name(),
                contexts = left_out.join(","),
                "[cdr] demographic is off, so the shipped set serves no patient, professional, related person or organisation from the CDR"
            );
        }
    }
}

/// Loads each of `shipped` as a mapping set of its own, in the order given.
///
/// # Errors
///
/// Returns [`Error::Mappings`] naming the set when its files do not validate.
pub fn load(shipped: &[Shipped]) -> Result<Vec<MappingSet>, Error> {
    shipped
        .iter()
        .map(|set| {
            fhirconnect_set(&set.mappings()).map_err(|diagnostics| Error::Mappings {
                path: PathBuf::from(SHIPPED_ROOT).join(set.name()),
                report: compile::render(&diagnostics),
            })
        })
        .collect()
}

/// Returns the templates `shipped` map over.
///
/// # Errors
///
/// Returns the errors of [`load`], and [`Error::Shipped`] when a template
/// does not build.
pub fn library(shipped: &[Shipped]) -> Result<Library, Error> {
    let sets = load(shipped)?;
    Ok(Library::of(&sets)?)
}

/// Why the templates of the shipped sets are not usable.
#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    /// A shipped ADL file does not parse or build.
    #[error("the shipped file {file} does not build")]
    Adl {
        /// The file, below the `eehrxf` crate.
        file: String,
        /// Why.
        #[source]
        source: AdlError,
    },
    /// A shipped template does not build a Web Template.
    #[error("the shipped template {template} does not build a Web Template")]
    Index {
        /// The template or its file.
        template: String,
        /// Why.
        #[source]
        source: Box<PathError>,
    },
    /// An operational template has no ADL 2 text.
    #[error("the shipped template {template} cannot be written as ADL 2")]
    Print {
        /// The template.
        template: String,
        /// Why.
        #[source]
        source: PrintError,
    },
    /// The written ADL 2 text does not read back as an operational template.
    #[error("the ADL 2 text of the shipped template {template} does not read back: {report}")]
    ReadBack {
        /// The template.
        template: String,
        /// What the reader found.
        report: String,
    },
    /// A shipped set maps over a template the server does not ship.
    #[error("a shipped set maps {template}, which the server does not ship")]
    NotShipped {
        /// The template.
        template: String,
    },
}

/// The text of one shipped template.
#[derive(Debug, Clone)]
enum Text {
    /// An OPT 1.4 in canonical XML.
    Opt14(&'static str),
    /// An operational template in ADL 2.
    Adl2(String),
}

/// One shipped template, in the form the CDR's upload route takes.
#[derive(Debug)]
pub struct Template {
    /// The template identifier.
    id: String,
    /// The text the CDR stores.
    text: Text,
    /// The template the mappings are compiled against.
    source: TemplateSource,
    /// The index of that template.
    index: Arc<WebTemplateIndex>,
    /// The index of the template as the CDR serves it once stored.
    served: Arc<WebTemplateIndex>,
}

impl Template {
    /// Returns the template identifier.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the form the CDR's upload route takes.
    #[must_use]
    pub fn form(&self) -> TemplateForm<'_> {
        match &self.text {
            Text::Opt14(xml) => TemplateForm::Opt14(xml),
            Text::Adl2(adl) => TemplateForm::Adl2(adl),
        }
    }

    /// Returns the template the mappings are compiled against.
    #[must_use]
    pub const fn source(&self) -> &TemplateSource {
        &self.source
    }

    /// Returns the index the mappings are compiled against.
    #[must_use]
    pub const fn index(&self) -> &Arc<WebTemplateIndex> {
        &self.index
    }

    /// Returns the index of the template as the CDR serves it once stored.
    #[must_use]
    pub const fn served(&self) -> &Arc<WebTemplateIndex> {
        &self.served
    }

    /// Returns the first difference between this template and `held` with its `index`, what the
    /// CDR holds under the same identifier; `None` when the CDR serves this one.
    #[must_use]
    pub fn difference(
        &self,
        held: &TemplateSource,
        index: &WebTemplateIndex,
    ) -> Option<Difference> {
        signature::difference(index, &self.served).or_else(|| signature::rules(held, &self.source))
    }
}

/// The templates the contexts of the shipped sets name, by identifier.
#[derive(Debug, Default)]
pub struct Library {
    /// The templates.
    templates: BTreeMap<String, Template>,
}

impl Library {
    /// Builds every template a root context of `sets` names.
    ///
    /// An ADL 2 template is built into its operational template against the
    /// archetypes shipped beside it and written as ADL 2 text, the
    /// `operational_template` artefact the `adl2` route takes, so the CDR
    /// needs none of those archetypes (openEHR AM Release-2.4.0 OPT2
    /// `master03`; ITS-REST 1.1.0 `definition_template_adl2_upload`).
    ///
    /// # Errors
    ///
    /// Returns the [`LibraryError`] of the first template that is not
    /// shipped or does not build.
    pub fn of(sets: &[MappingSet]) -> Result<Self, LibraryError> {
        Self::over(sets, sources::ADL.iter().copied())
    }

    /// Builds every template a root context of `sets` names, an ADL 2 one from the files `adl`,
    /// each with its name and its text, and an OPT 1.4 one from those the server ships.
    ///
    /// The files of a tagged release build the templates that release stored its records under.
    ///
    /// # Errors
    ///
    /// Returns the [`LibraryError`] of the first template that `adl` does not
    /// hold or that does not build.
    pub fn over<'a>(
        sets: &[MappingSet],
        adl: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, LibraryError> {
        let wanted: BTreeSet<String> = sets
            .iter()
            .flat_map(compile::roots)
            .filter_map(compile::template_of)
            .collect();
        let (library, mut missing) = Self::build(wanted, adl)?;
        match missing.pop_first() {
            Some(template) => Err(LibraryError::NotShipped { template }),
            None => Ok(library),
        }
    }

    /// Builds the templates among `ids` that the server ships. Any other is passed over.
    ///
    /// # Errors
    ///
    /// Returns the [`LibraryError`] of the first template that does not build.
    pub fn among(ids: impl IntoIterator<Item = String>) -> Result<Self, LibraryError> {
        let texts = || (sources::OPT14.iter().chain(sources::ADL)).map(|&(_, text)| text);
        let wanted = ids.into_iter();
        let wanted = wanted.filter(|id| texts().any(|text| text.contains(id.as_str())));
        Self::build(wanted.collect(), sources::ADL.iter().copied()).map(|(library, _)| library)
    }

    /// Builds the templates `wanted` names, an ADL 2 one from the files `adl`, and returns them
    /// with the identifiers that name none.
    fn build<'a>(
        mut wanted: BTreeSet<String>,
        adl: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<(Self, BTreeSet<String>), LibraryError> {
        let mut templates = BTreeMap::new();
        if wanted.is_empty() {
            return Ok((Self { templates }, wanted));
        }
        for &(file, xml) in sources::OPT14 {
            let (source, index) = TemplateSource::opt14(xml)
                .and_then(|source| {
                    let index = WebTemplateIndex::build(&source)?;
                    Ok((source, index))
                })
                .map_err(|source| LibraryError::Index {
                    template: file.to_owned(),
                    source: Box::new(source),
                })?;
            if wanted.remove(index.template_id()) {
                let id = index.template_id().to_owned();
                let index = Arc::new(index);
                templates.insert(
                    id.clone(),
                    Template {
                        id,
                        text: Text::Opt14(xml),
                        source,
                        served: Arc::clone(&index),
                        index,
                    },
                );
            }
        }
        if !wanted.is_empty() {
            // NOTE: no specification governs this: our own design; a mapping names the nodes of the
            // CKM archetypes as published, in ADL 1.4, and the CDR stores the same nodes in ADL 2.
            let mut published = AdlTree::default();
            let mut converted = AdlTree::default();
            for (file, text) in adl {
                let path: &Path = file.as_ref();
                published
                    .insert(path, text)
                    .and_then(|()| converted.insert_as_adl2(path, text))
                    .map_err(|source| LibraryError::Adl {
                        file: file.to_owned(),
                        source,
                    })?;
            }
            for (published, converted) in published
                .build_only(&wanted)
                .into_iter()
                .zip(converted.build_only(&wanted))
            {
                let template = adl2(published, converted)?;
                wanted.remove(template.id());
                templates.insert(template.id.clone(), template);
            }
        }
        Ok((Self { templates }, wanted))
    }

    /// Returns the template called `id`, when a shipped set names it.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Template> {
        self.templates.get(id)
    }

    /// Writes every template into `directory`, which is made when it is
    /// missing: `<id>.opt` for an OPT 1.4 and `<id>.opt2` for an operational
    /// template in ADL 2. Returns the files written.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Write`] for the first path that cannot be written.
    pub fn write_to(&self, directory: &Path) -> Result<Vec<PathBuf>, Error> {
        let refused = |path: &Path| {
            let path = path.to_path_buf();
            move |source| Error::Write { path, source }
        };
        std::fs::create_dir_all(directory).map_err(refused(directory))?;
        self.iter()
            .map(|template| {
                let (extension, text) = match template.form() {
                    TemplateForm::Opt14(xml) => ("opt", xml),
                    TemplateForm::Adl2(adl) => ("opt2", adl),
                };
                let path = directory.join(format!("{}.{extension}", template.id()));
                std::fs::write(&path, text).map_err(refused(&path))?;
                Ok(path)
            })
            .collect()
    }

    /// Returns every template, in identifier order.
    pub fn iter(&self) -> impl Iterator<Item = &Template> {
        self.templates.values()
    }
}

/// Returns the template `published`, with its ADL 2 form `converted` as the
/// text the CDR stores.
///
/// The published archetypes leave out the occurrences ADL 1.4 reads as `1..1` (ADL 1.4
/// `master05` §Occurrences), and their ADL 2 form states them, so the index takes from
/// there what the CDR requires.
///
/// The text keeps the languages the source of the template defines its own
/// terms in: a term set with codes missing in one of its languages is invalid
/// (AOM2 `master07` VTLC), and OPT2 `master04` §Language Filtering lets an
/// operational template leave languages out.
fn adl2(published: Built, converted: Built) -> Result<Template, LibraryError> {
    let file = published.file.display().to_string();
    let failed = |source| LibraryError::Adl {
        file: file.clone(),
        source,
    };
    let raw = published.template.map_err(failed)?;
    let id = raw.template.archetype_id.physical_id();
    let indexed = |source: &TemplateSource| {
        WebTemplateIndex::build(source).map_err(|source| LibraryError::Index {
            template: id.clone(),
            source: Box::new(source),
        })
    };
    let source = TemplateSource::Opt2 {
        resolved_id: id.clone(),
        template: Box::new(raw.template),
        prohibited_attributes: raw.prohibited_attributes,
    };
    let index = indexed(&source)?;
    let stored = profile_opt(
        &converted.template.map_err(failed)?.template,
        &ProfileSpec {
            keep_languages: Some(converted.languages),
            ..ProfileSpec::default()
        },
    )
    .map_err(|source| failed(AdlError::Opt { source }))?;
    let artefact = Archetype::AuthoredArchetype(Box::new(AuthoredArchetype::OperationalTemplate(
        Box::new(stored),
    )));
    let text = openehr_adl::print::print(&artefact).map_err(|source| LibraryError::Print {
        template: id.clone(),
        source,
    })?;
    let text = match converted.parent {
        Some(parent) => with_parent(&text, &id, &parent),
        None => text,
    };
    let served = served(&text).map_err(|report| LibraryError::ReadBack {
        template: id.clone(),
        report,
    })?;
    let served = indexed(&served)?;
    Ok(Template {
        text: Text::Adl2(text),
        source,
        index: Arc::new(index.requiring(&served)),
        served: Arc::new(served),
        id,
    })
}

/// Returns `text` naming `parent` as the artefact `id` specialises.
// NOTE: ITS-REST 1.1.0, definition-codegen.openapi.yaml, definition_template_adl2_upload: the example of
// its text/plain body names the parent; OPT2 master03 leaves it out, and openehr-adl prints that form.
// TODO(#3132): send the text as printed once a released CDR takes it.
fn with_parent(text: &str, id: &str, parent: &str) -> String {
    let mut out = String::with_capacity(text.len() + parent.len() + 16);
    let mut named = false;
    for line in text.split_inclusive('\n') {
        out.push_str(line);
        if !named && line.trim() == id {
            out.push_str("\nspecialize\n\t");
            out.push_str(parent);
            out.push('\n');
            named = true;
        }
    }
    out
}

/// Returns the operational template `text` holds, as the `adl2` route serves
/// it: with no word on the attributes its build removed.
fn served(text: &str) -> Result<TemplateSource, String> {
    let artefact = parse_artefact(text, Dialect::Adl2).map_err(|errors| {
        errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    if let Archetype::AuthoredArchetype(authored) = artefact
        && let AuthoredArchetype::OperationalTemplate(template) = *authored
    {
        return Ok(TemplateSource::Opt2 {
            resolved_id: template.archetype_id.physical_id(),
            template,
            prohibited_attributes: Vec::new(),
        });
    }
    Err(String::from("it is no operational template"))
}
