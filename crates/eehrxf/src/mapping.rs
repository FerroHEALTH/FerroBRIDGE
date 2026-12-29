// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The exchange format in FHIR R4, mapped from openEHR by FHIRconnect
//! (feature `openehr`).
//!
//! FHIRconnect 1.0.0 maps an openEHR composition to FHIR resources through a
//! context mapping per (profile, template) and the model mappings it starts
//! from (<https://sevkohler.github.io/FHIRconnect-spec/build/site/FHIRconnect/v1.0.0/basics/main.html>).
//! This module runs FerroBRIDGE's `fhirconnect` engine in process: a
//! [`Mapping`] compiles the context mappings once against the operational
//! template, and [`Mapping::to_fhir`] runs the compiled program over each
//! canonical-JSON composition of that template, answering a FHIR R4 `Bundle`
//! of the mapped resources with one `Provenance` covering them. The crate
//! authors no mapping language and no per-category mapping code: the mapping
//! files are the input.

#![expect(
    clippy::disallowed_types,
    reason = "the exchange format is read and written as FHIR JSON before it is typed"
)]

use std::fmt;
use std::path::Path;

use fhir_types::codec::{Json, Object, Value};
use fhir_types::r4::bundle::{Bundle, BundleEntry};
use fhir_types::r4::operation_outcome::OperationOutcome;
use fhir_types::r4::resource::Resource;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::Seams;
use fhirconnect::model::load::MappingSet;
use fhirconnect::model::load::load_set;
use fhirconnect::model::load::load_set_from_text;
use fhirconnect::operations::contract::CompositionPayload;
use fhirconnect::operations::contract::ToFhirRequest;
use fhirconnect::operations::contract::ToFhirResponse;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::issues;
use fhirconnect::operations::programs::ProgramSet;
use fhirconnect::operations::programs::ProgramSetError;
use fhirconnect::operations::run;
use fhirconnect::operations::run::Settings;
use fhirconnect::resolve::compile::compile;
use fhirconnect::resolve::compile::compile_for_parent;
use fhirconnect::resolve::program::binding::TemplateId;
use fhirconnect::resolve::select::select_by_template;
use openehr_mapping_core::diagnostic::Diagnostic;
use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::header::metadata::MappingNameError;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::paths::AqlPath;
use openehr_mapping_core::template::PathError;
use openehr_mapping_core::template::TemplateSource;

use crate::mappings::Note;
use crate::mappings::Project;
use crate::terminology::system::known;
use crate::terminology::system::rewrite_systems;
use crate::transformation::Pin;

/// FHIRconnect context mappings compiled against one operational template.
#[derive(Debug)]
pub struct Mapping {
    programs: ProgramSet,
    files: Vec<String>,
    accounted: &'static [&'static str],
    followed: &'static [&'static str],
    stopped: Option<&'static str>,
    note: Option<Note>,
    set: MappingSet,
    contexts: Vec<MappingName>,
    template: TemplateId,
    parents: &'static [&'static str],
}

impl Mapping {
    /// Compiles the context mappings `contexts` names from the mapping
    /// `files`, against the OPT 1.4 operational template `opt`.
    ///
    /// Every file is loaded, checked against the FHIRconnect schemas and the
    /// semantic rules, and every context compiled, before the mapping exists.
    /// A file may call the functions `fhirconnect` ships
    /// ([`Library`]); one that calls any other is refused.
    ///
    /// # Errors
    ///
    /// Returns [`MappingError::Template`] when `opt` is not an OPT 1.4
    /// template, [`MappingError::ContextName`] when a context name is not a
    /// mapping name, [`MappingError::Refused`] with every diagnostic when a
    /// file does not load or a context does not compile,
    /// [`MappingError::Program`] when a context maps another template, and
    /// [`MappingError::NoNote`] or [`MappingError::NoteNotText`] when the
    /// template lacks the free-text comment the shipped project of the
    /// contexts declares ([`Project::note`]).
    pub fn compile<P: AsRef<Path>>(
        opt: &str,
        files: &[P],
        contexts: &[&str],
    ) -> Result<Self, MappingError> {
        let source = TemplateSource::opt14(opt).map_err(|source| MappingError::Template {
            source: Box::new(source),
        })?;
        Self::compile_template(&source, files, contexts)
    }

    /// Compiles the context mappings `contexts` names from the mapping
    /// `files`, against the operational template `source`, as
    /// [`Mapping::compile`] does for an OPT 1.4 text.
    ///
    /// `source` is an OPT 1.4 template or an ADL 2 operational template, so a
    /// template authored in ADL 2 compiles as one authored in ADL 1.4 does.
    ///
    /// # Errors
    ///
    /// The errors of [`Mapping::compile`], [`MappingError::Template`] when the
    /// index cannot be built over `source`.
    pub fn compile_template<P: AsRef<Path>>(
        source: &TemplateSource,
        files: &[P],
        contexts: &[&str],
    ) -> Result<Self, MappingError> {
        let index = WebTemplateIndex::build(source).map_err(|source| MappingError::Template {
            source: Box::new(source),
        })?;
        let codes = Library;
        let set = load_set(files.iter().map(AsRef::as_ref), &codes)
            .map_err(|diagnostics| MappingError::Refused { diagnostics })?;
        let files = files
            .iter()
            .filter_map(|file| file.as_ref().file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        Self::from_set(index, &set, contexts, files)
    }

    /// Compiles the context mappings `project` names from its embedded
    /// files, against the operational template `source`, with no file
    /// written: the files load from their text as [`Mapping::compile_template`]
    /// loads them from disk.
    ///
    /// # Errors
    ///
    /// The errors of [`Mapping::compile_template`].
    pub fn compile_project(
        source: &TemplateSource,
        project: &Project,
    ) -> Result<Self, MappingError> {
        let index = WebTemplateIndex::build(source).map_err(|source| MappingError::Template {
            source: Box::new(source),
        })?;
        let set = load_set_from_text(
            project
                .files()
                .iter()
                .map(|file| (Path::new(project.directory()).join(file.name), file.text)),
            &Library,
        )
        .map_err(|diagnostics| MappingError::Refused { diagnostics })?;
        let files = project
            .files()
            .iter()
            .map(|file| file.name.to_owned())
            .collect();
        Self::from_set(index, &set, project.contexts(), files)
    }

    /// Compiles the context mappings `contexts` names from `set` against
    /// `index`, the mapping's files named `files`.
    fn from_set(
        index: WebTemplateIndex,
        set: &MappingSet,
        contexts: &[&str],
        files: Vec<String>,
    ) -> Result<Self, MappingError> {
        let codes = Library;
        let names = contexts
            .iter()
            .map(|context| MappingName::new(*context))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|source| MappingError::ContextName { source })?;
        let mut compiled = Vec::with_capacity(names.len());
        for name in &names {
            compiled.push(
                compile(set, name, &index, &SCHEMAS, &codes)
                    .map_err(|diagnostics| MappingError::Refused { diagnostics })?,
            );
        }
        let template = TemplateId::new(index.template_id().to_owned());
        let shipped = crate::mappings::shipped_for(contexts);
        let note = shipped.and_then(Project::note);
        if let Some(declared) = note {
            noted(&index, &declared)?;
        }
        let mut programs = ProgramSet::new();
        programs.insert_template(index);
        for program in compiled {
            programs
                .insert_program(program)
                .map_err(|source| MappingError::Program { source })?;
        }
        Ok(Self {
            programs,
            files,
            accounted: shipped.map_or(&[], Project::accounted),
            followed: shipped.map_or(&[], Project::followed),
            stopped: shipped.and_then(Project::stopped),
            note,
            set: set.clone(),
            contexts: names,
            template,
            parents: shipped.map_or(&[], Project::parents),
        })
    }

    /// Returns this mapping reading, out of openEHR, the compositions of the
    /// template `parent` as well, one the shipped project's template
    /// specialises ([`Project::parents`]).
    ///
    /// Each context compiles once more against `parent`, so a composition of
    /// either template maps to the same resources, and a mapping that reads a
    /// node only the project's template holds is refused. A received document
    /// is still written under the mapping's own template
    /// ([`Mapping::to_openehr`]).
    ///
    /// # Errors
    ///
    /// Returns [`MappingError::Template`] when the index cannot be built over
    /// `parent`, [`MappingError::NotParent`] when the shipped project does not
    /// declare it, [`MappingError::Refused`] with every diagnostic when a
    /// context does not compile against it, and [`MappingError::Program`]
    /// when a program does not join the mapping.
    pub fn reading(mut self, parent: &TemplateSource) -> Result<Self, MappingError> {
        let index = WebTemplateIndex::build(parent).map_err(|source| MappingError::Template {
            source: Box::new(source),
        })?;
        if !self.parents.contains(&index.template_id()) {
            return Err(MappingError::NotParent {
                template: index.template_id().to_owned(),
            });
        }
        let codes = Library;
        let mut compiled = Vec::with_capacity(self.contexts.len());
        for name in &self.contexts {
            compiled.push(
                compile_for_parent(
                    &self.set,
                    name,
                    &index,
                    self.template.as_str(),
                    &SCHEMAS,
                    &codes,
                )
                .map_err(|diagnostics| MappingError::Refused { diagnostics })?,
            );
        }
        self.programs.insert_template(index);
        for program in compiled {
            self.programs
                .insert_program(program)
                .map_err(|source| MappingError::Program { source })?;
        }
        Ok(self)
    }

    /// Returns the template a received document is written under, the one
    /// the mapping was compiled against.
    pub(crate) const fn template(&self) -> &TemplateId {
        &self.template
    }

    /// Returns this mapping accounting for the received elements `accounted`
    /// names ([`Project::accounted`]): a received instance of one that the
    /// run carries into no structured element is declared in the run's
    /// `OperationOutcome` ([`Mapping::to_openehr`]).
    ///
    /// A mapping accounts for the elements of the shipped project that
    /// compiles its contexts, whether it was compiled from the project
    /// ([`Mapping::compile_project`]) or from files ([`Mapping::compile`],
    /// [`Mapping::compile_template`]); this replaces them, for a context no
    /// shipped project compiles or a deployment that accounts for more.
    #[must_use]
    pub const fn accounting(mut self, accounted: &'static [&'static str]) -> Self {
        self.accounted = accounted;
        self
    }

    /// Returns the composition-level comment where a received document's
    /// composition names the elements it does not carry
    /// ([`Project::note`]), checked against the template when the mapping
    /// was compiled.
    pub(crate) const fn note(&self) -> Option<Note> {
        self.note
    }

    /// Returns the received elements the mapping accounts for.
    pub(crate) const fn accounted(&self) -> &'static [&'static str] {
        self.accounted
    }

    /// Returns the accounted references the project follows (`Project::followed`).
    pub(crate) const fn followed(&self) -> &'static [&'static str] {
        self.followed
    }

    pub(crate) const fn stopped(&self) -> Option<&'static str> {
        self.stopped
    }

    /// Returns how many compiled context mappings the mapping holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.programs.len()
    }

    /// Returns whether the mapping holds no compiled context mapping.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.programs.is_empty()
    }

    /// Returns the file names of the model and context mappings it was
    /// compiled from, in the order given.
    #[must_use]
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// Returns the pin of the context mapping compiled for `template`: its
    /// name, the template, the profile it maps to and the mapping's files, or
    /// `None` when no context maps that template.
    #[must_use]
    pub fn pin(&self, template: &str) -> Option<Pin> {
        self.contexts()
            .find(|context| context.template == template)
            .map(|context| Pin {
                context: Some(context.name.to_owned()),
                template: context.template.to_owned(),
                profile: Some(context.profile.to_owned()),
                files: self.files.clone(),
                package: None,
            })
    }

    /// Returns the id of the archetype the context compiled for `template`
    /// starts at, the root of each resource a run writes, or `None` when no
    /// context maps that template or its start model names no archetype.
    #[must_use]
    pub fn start_archetype(&self, template: &str) -> Option<String> {
        let program = self
            .programs
            .programs()
            .iter()
            .find(|program| program.template().id().as_str() == template)?;
        program
            .models()
            .iter()
            .find(|model| model.name() == program.start())?
            .archetype()
            .map(ToString::to_string)
    }

    /// Returns the compiled programs, for the receive direction.
    pub(crate) const fn programs(&self) -> &ProgramSet {
        &self.programs
    }

    /// Returns the compiled context mappings, each with the template it maps
    /// and the profile it maps to, in compilation order.
    pub fn contexts(&self) -> impl Iterator<Item = Context<'_>> {
        self.programs.programs().iter().map(|program| Context {
            name: program.context().as_str(),
            template: program.template().id().as_str(),
            profile: program.profile().url().as_str(),
        })
    }

    /// Runs the mapping over one canonical-JSON composition.
    ///
    /// The composition names its template at `archetype_details.template_id`,
    /// and the program compiled for that template maps it. The answer is a
    /// FHIR R4 `collection` Bundle of the mapped resources, one `Provenance`
    /// covering them, and an `OperationOutcome` entry when the run declared a
    /// loss.
    ///
    /// # Errors
    ///
    /// Returns [`MappingError::NotCanonical`] when `composition` is a JSON
    /// object without `_type` (a flat composition), and
    /// [`MappingError::Run`] when it does not parse, names a template the
    /// mapping was not compiled against, or carries an element the mapping
    /// cannot carry, and [`MappingError::System`] when a mapped resource
    /// holds an element the R4 element table does not describe.
    pub fn to_fhir(
        &self,
        composition: &str,
        settings: &Settings,
    ) -> Result<ToFhirResponse, MappingError> {
        self.run(composition, settings, None)
            .map(|(response, _)| response)
    }

    /// Runs the mapping over one canonical-JSON composition under the call
    /// context `context`, as [`Mapping::to_fhir`] does.
    ///
    /// The context's `patient` is written over the subject of every mapped
    /// resource whose type has a `subject` or a `patient` element, and its
    /// `who` and `onBehalfOf` name the agent of the `Provenance`
    /// (FHIRconnect 1.0.0 `$tofhir` context).
    ///
    /// # Errors
    ///
    /// The errors of [`Mapping::to_fhir`].
    pub fn to_fhir_with(
        &self,
        composition: &str,
        settings: &Settings,
        context: CallContext,
    ) -> Result<ToFhirResponse, MappingError> {
        self.run(composition, settings, Some(context))
            .map(|(response, _)| response)
    }

    /// Runs the mapping as [`Mapping::to_fhir_with`] does, and answers beside
    /// the Bundle the losses the run declared, typed, in the order the engine
    /// raised them: the same losses the Bundle's `OperationOutcome` renders.
    /// A composition-level comment the shipped project declares
    /// ([`Project::note`]) that no mapping carries is declared unread last.
    ///
    /// # Errors
    ///
    /// The errors of [`Mapping::to_fhir`].
    pub fn to_fhir_with_warnings(
        &self,
        composition: &str,
        settings: &Settings,
        context: CallContext,
    ) -> Result<(ToFhirResponse, Vec<Warning>), MappingError> {
        self.run(composition, settings, Some(context))
    }

    /// Runs the mapping over `composition`, under `context` when given.
    fn run(
        &self,
        composition: &str,
        settings: &Settings,
        context: Option<CallContext>,
    ) -> Result<(ToFhirResponse, Vec<Warning>), MappingError> {
        let payload =
            CompositionPayload::parse(composition).map_err(|source| MappingError::Run {
                source: Box::new(source),
            })?;
        if !matches!(payload, CompositionPayload::Canonical(_)) {
            return Err(MappingError::NotCanonical);
        }
        let template = payload.template_id();
        let commented = match (&payload, self.note) {
            (CompositionPayload::Canonical(object), Some(note)) => holds_note(object, &note),
            _ => false,
        };
        let request = ToFhirRequest::new(payload);
        let request = match context {
            Some(context) => request.with_context(context),
            None => request,
        };
        let refused = |source: OperationError| MappingError::Run {
            source: Box::new(source),
        };
        let (response, warnings) = run::to_fhir_with_warnings(
            &self.programs,
            &SCHEMAS,
            &Seams::default().with_functions(&Library),
            settings,
            &request,
        )
        .map_err(refused)?
        .into_parts();
        let mut warnings = warnings;
        let mut bundle = response.into_bundle();
        if let Some(note) = self.note.filter(|_| commented) {
            declare_note(&note, &mut warnings, &mut bundle);
        }
        let template = template.ok_or_else(|| refused(OperationError::CanonicalTemplate))?;
        let program = select_by_template(self.programs.programs(), &template)
            .map_err(|source| refused(OperationError::Select { source }))?;
        claim(
            &mut bundle,
            program.resource().as_str(),
            program.profile().url().as_str(),
        )?;
        systems(&mut bundle)?;
        Ok((ToFhirResponse::new(bundle), warnings))
    }
}

/// Whether the canonical composition `object` holds the comment `note`
/// declares.
fn holds_note(object: &serde_json::Map<String, serde_json::Value>, note: &Note) -> bool {
    let Some(tree) = object
        .get("context")
        .and_then(|context| context.get("other_context"))
        .filter(|tree| {
            tree.get("archetype_node_id")
                .and_then(serde_json::Value::as_str)
                == Some(note.tree)
        })
    else {
        return false;
    };
    tree.get("items")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|item| {
                item.get("archetype_node_id")
                    .and_then(serde_json::Value::as_str)
                    == Some(note.element)
            })
        })
}

// NOTE: no specification governs this: our own design; a run declares unread only what lies under
// a node its mappings read, so the comment the bridge writes on receive is declared here.
/// Declares the comment `note` names left unread, in `warnings` and in the
/// `OperationOutcome` of `bundle`, unless the run already named it.
fn declare_note(note: &Note, warnings: &mut Vec<Warning>, bundle: &mut Bundle) {
    let element = note.element_path();
    let named = warnings.iter().any(|warning| {
        matches!(*warning.loss(), Loss::Unread { .. })
            && warning.location().openehr().is_some_and(|path| {
                path.strip_prefix(&element)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
    });
    if named {
        return;
    }
    let warning = Warning::new(
        Loss::Unread {
            node: note.element.to_owned(),
        },
        Location::default().with_openehr(note.value_path()),
    );
    let issue = issues::of_warning(&warning);
    warnings.push(warning);
    let outcome = bundle
        .entry
        .iter_mut()
        .find_map(|entry| match entry.resource {
            Some(Resource::OperationOutcome(ref mut outcome)) => Some(outcome),
            _ => None,
        });
    match outcome {
        Some(outcome) => outcome.issue.push(issue),
        None => bundle.entry.push(BundleEntry {
            resource: Some(Resource::OperationOutcome(Box::new(OperationOutcome {
                issue: vec![issue],
                ..OperationOutcome::default()
            }))),
            ..BundleEntry::default()
        }),
    }
}

/// Claims `profile` in the `meta.profile` of every mapped resource of
/// `bundle`, each entry of `resource_type`, unless it claims it already.
///
/// The context mapping that ran maps to `profile`, so the resource it wrote
/// claims conformance to it, appended after any profile it claims.
// NOTE: FHIR R4 Resource.meta.profile is a claim of conformance; the run's context maps to
// `profile`, so the mapped resource claims it, and a receiver selects its mapping by it.
fn claim(bundle: &mut Bundle, resource_type: &str, profile: &str) -> Result<(), MappingError> {
    let mut claimed = false;
    for resource in bundle
        .entry
        .iter_mut()
        .filter_map(|entry| entry.resource.as_mut())
    {
        let mut object = Json::to_json(&*resource).map_err(claim_error)?;
        if !matches!(object.get("resourceType"), Some(Value::String(name)) if name == resource_type)
        {
            continue;
        }
        let meta = object
            .entry(String::from("meta"))
            .or_insert_with(|| Value::Object(Object::new()));
        let Value::Object(meta) = meta else {
            return Err(claim_error(Unclaimable("its meta is no object")));
        };
        let profiles = meta
            .entry(String::from("profile"))
            .or_insert_with(|| Value::Array(Vec::new()));
        let Value::Array(profiles) = profiles else {
            return Err(claim_error(Unclaimable("its meta.profile is no array")));
        };
        if !profiles
            .iter()
            .any(|held| matches!(held, Value::String(url) if url == profile))
        {
            profiles.push(Value::String(profile.to_owned()));
        }
        *resource = Resource::from_json(&object, &mut fhir_types::codec::Path::root(resource_type))
            .map_err(claim_error)?;
        claimed = true;
    }
    if claimed {
        Ok(())
    } else {
        Err(claim_error(Unclaimable(
            "the run wrote no resource of the mapped type",
        )))
    }
}

/// Writes, in every mapped resource of `bundle`, the FHIR system URI of each
/// coding whose `system` is the openEHR terminology id the run read.
// NOTE: FHIR R4 terminologies-systems.html names the URI of each code system, and a
// Coding.system is that URI; the run writes the CODE_PHRASE.terminology_id name as recorded.
fn systems(bundle: &mut Bundle) -> Result<(), MappingError> {
    for resource in bundle
        .entry
        .iter_mut()
        .filter_map(|entry| entry.resource.as_mut())
    {
        let mut object = Json::to_json(&*resource).map_err(system_error)?;
        let kind = text(&object, "resourceType")
            .unwrap_or("Resource")
            .to_owned();
        if rewrite_systems(&mut object, &kind, known).map_err(system_error)? {
            *resource = Resource::from_json(&object, &mut fhir_types::codec::Path::root(&kind))
                .map_err(system_error)?;
        }
    }
    Ok(())
}

/// The system failure `source`.
fn system_error(source: impl std::error::Error + Send + Sync + 'static) -> MappingError {
    MappingError::System {
        source: Box::new(source),
    }
}

/// Returns the openEHR path of each element `warnings`, the losses one run
/// declared ([`Mapping::to_fhir_with_warnings`]), names as left unread, in
/// the order the run declared them and each once.
///
/// These are the elements the composition holds that the mapped resources
/// do not carry, the ones a project lists in
/// [`crate::mappings::Project::left_out`] among them, named by path and
/// never by value. A document names them in the narrative of the section
/// the entries fill (`Section::with_left_out` of the `document` module). An
/// unread element the run located by no openEHR path is named by its node
/// identifier, so none is dropped.
#[must_use]
pub fn left_out(warnings: &[Warning]) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for warning in warnings {
        let Loss::Unread { ref node } = *warning.loss() else {
            continue;
        };
        let path = warning.location().openehr().unwrap_or(node);
        if !paths.iter().any(|held| held == path) {
            paths.push(path.to_owned());
        }
    }
    paths
}

/// Returns the openEHR path of each element [`left_out`] reads from
/// `warnings` that `project` places in the section of the form's slice
/// `slice` ([`Project::slice_of`]), in the same order.
///
/// A document assembled from one run names these in the narrative of that
/// section (`Section::with_left_out` of the `document` module), so each
/// left-out element is named beside the entries it was recorded with.
#[must_use]
pub fn left_out_in(warnings: &[Warning], project: &Project, slice: &str) -> Vec<String> {
    left_out(warnings)
        .into_iter()
        .filter(|path| project.slice_of(path) == Some(slice))
        .collect()
}

/// Names every entry of `bundle`, the `collection` a mapping run answers, by
/// the `fullUrl` `{base}/{type}/{id}`, so the collection a system exchanges
/// identifies each resource it holds.
///
/// A resource with no `id`, such as the run's `Provenance`, takes the first
/// free `{type}-{n}` id, its type in lower case. The relative references the
/// run wrote between its resources resolve against `base`
/// (<https://hl7.org/fhir/R4/bundle.html#references>).
///
/// # Errors
///
/// [`MappingError::Identify`] when a resource cannot be encoded or read
/// back.
// NOTE: FHIR R4 Bundle.entry.fullUrl "SHALL have a value" outside a POST and an operation's
// unidentified results; an exchanged collection is neither, so every entry is named.
pub fn identified(bundle: &Bundle, base: &str) -> Result<Bundle, MappingError> {
    let mut objects = Vec::with_capacity(bundle.entry.len());
    for resource in bundle
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
    {
        objects.push(Json::to_json(resource).map_err(identify_error)?);
    }
    let mut taken: std::collections::BTreeSet<String> = objects
        .iter()
        .filter_map(|object| {
            Some(format!(
                "{}/{}",
                text(object, "resourceType")?,
                text(object, "id")?
            ))
        })
        .collect();
    let mut named = bundle.clone();
    named.entry.clear();
    for mut object in objects {
        let kind = text(&object, "resourceType")
            .unwrap_or("Resource")
            .to_owned();
        let id = if let Some(id) = text(&object, "id") {
            id.to_owned()
        } else {
            // NOTE: no specification governs a free id: our own design; the collection holds
            // fewer named resources than the range, so one of its ids is free.
            let stem = kind.to_ascii_lowercase();
            let id = (1..=taken.len().saturating_add(1))
                .map(|n| format!("{stem}-{n}"))
                .find(|id| !taken.contains(&format!("{kind}/{id}")))
                .ok_or_else(|| identify_error(Unnamed))?;
            taken.insert(format!("{kind}/{id}"));
            object.insert(String::from("id"), Value::String(id.clone()));
            id
        };
        let resource = Resource::from_json(&object, &mut fhir_types::codec::Path::root(&kind))
            .map_err(identify_error)?;
        named.entry.push(BundleEntry {
            full_url: Some(format!("{base}/{kind}/{id}").into()),
            resource: Some(resource),
            ..BundleEntry::default()
        });
    }
    Ok(named)
}

/// Why a resource of a collection takes no free id.
#[derive(Debug, thiserror::Error)]
#[error("no free id is left for a resource that carries none")]
struct Unnamed;

/// The naming failure `source`.
fn identify_error(source: impl std::error::Error + Send + Sync + 'static) -> MappingError {
    MappingError::Identify {
        source: Box::new(source),
    }
}

/// The string member `name` of `object`.
fn text<'a>(object: &'a Object, name: &str) -> Option<&'a str> {
    object.get(name).and_then(Value::as_str)
}

/// The claim failure `source`.
fn claim_error(source: impl std::error::Error + Send + Sync + 'static) -> MappingError {
    MappingError::Claim {
        source: Box::new(source),
    }
}

/// Why the mapped resource cannot claim its profile.
#[derive(Debug, thiserror::Error)]
#[error("the mapped resource cannot claim its profile: {0}")]
struct Unclaimable(&'static str);

/// One compiled context mapping: its name, the template it maps and the
/// profile it maps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context<'a> {
    /// The context mapping's `metadata.name`.
    pub name: &'a str,
    /// The id of the operational template it maps.
    pub template: &'a str,
    /// The canonical URL of the profile it maps to, as
    /// `context.profile.url` names it.
    pub profile: &'a str,
}

/// Why a mapping cannot be compiled or run.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MappingError {
    /// The operational template is not an OPT 1.4 template the index can be
    /// built over.
    #[error("the operational template cannot be read")]
    Template {
        /// The template failure.
        #[source]
        source: Box<PathError>,
    },
    /// A context name is not a FHIRconnect mapping name.
    #[error("a context name is not a mapping name")]
    ContextName {
        /// The name failure.
        #[source]
        source: MappingNameError,
    },
    /// A mapping file did not load or a context did not compile.
    #[error("the mapping files were refused: {}", Refusals(diagnostics))]
    Refused {
        /// Every diagnostic, in the engine's order.
        diagnostics: Vec<Diagnostic>,
    },
    /// A compiled context maps a template other than the one supplied.
    #[error("a context maps another template")]
    Program {
        /// The program-set failure.
        #[source]
        source: ProgramSetError,
    },
    /// The composition is a flat composition, which this entry point does
    /// not take.
    #[error("the composition is not canonical JSON: it carries no _type")]
    NotCanonical,
    /// The engine refused the run.
    #[error("the mapping run was refused")]
    Run {
        /// The engine's refusal.
        #[source]
        source: Box<OperationError>,
    },
    /// A resource of a run's collection could not be named by its `fullUrl`.
    #[error("a mapped resource cannot be named in its collection")]
    Identify {
        /// The encoding failure.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// The mapped resource could not claim the profile its context maps to.
    #[error("the mapped resource cannot claim its profile")]
    Claim {
        /// The encoding failure.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// The template has no node at the path the shipped project declares for
    /// the comment naming a received document's losses ([`Project::note`]).
    #[error("the template has no comment at {path}")]
    NoNote {
        /// The path the project declares.
        path: String,
        /// The lookup failure.
        #[source]
        source: Box<PathError>,
    },
    /// The node at the path the shipped project declares for the comment
    /// naming a received document's losses is not free text.
    #[error("the comment at {path} is a {rm_type}, not a DV_TEXT")]
    NoteNotText {
        /// The path the project declares.
        path: String,
        /// The RM type the template constrains the node to.
        rm_type: String,
    },
    /// The coding systems of a mapped resource could not be written as FHIR
    /// system URIs.
    #[error("a mapped resource's coding systems cannot be written as FHIR system URIs")]
    System {
        /// The encoding or walk failure.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// The template is none the shipped project's template specialises
    /// ([`Project::parents`]), so the mapping does not read its compositions.
    #[error("the project's template specialises no template `{template}`")]
    NotParent {
        /// The template's identifier.
        template: String,
    },
}

/// Checks that `index` has the free-text comment `note` declares.
fn noted(index: &WebTemplateIndex, note: &Note) -> Result<(), MappingError> {
    let path = note.value_path();
    let rm_type = match index.node(&AqlPath::new(path.as_str())) {
        Ok(found) => found.rm_type().to_owned(),
        Err(source) => {
            return Err(MappingError::NoNote {
                path,
                source: Box::new(source),
            });
        }
    };
    if rm_type == "DV_TEXT" {
        Ok(())
    } else {
        Err(MappingError::NoteNotText { path, rm_type })
    }
}

/// Renders a diagnostic list on one line.
struct Refusals<'a>(&'a [Diagnostic]);

impl fmt::Display for Refusals<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (position, diagnostic) in self.0.iter().enumerate() {
            if position > 0 {
                f.write_str("; ")?;
            }
            write!(f, "{diagnostic}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::{Json, Path, Value};
    use fhir_types::r4::bundle::Bundle;

    use super::claim;

    const PROFILE: &str = "http://example.org/fhir/StructureDefinition/ferrofed-allergy";

    const PROVENANCE: &str = r#"{ "resource": { "resourceType": "Provenance", "id": "v", "target": [{ "reference": "AllergyIntolerance/a1" }], "recorded": "2026-10-14T10:00:00Z", "agent": [{ "who": { "display": "Synthetic" } }] } }"#;

    fn bundle(entries: &[String]) -> Bundle {
        let text = format!(
            r#"{{ "resourceType": "Bundle", "type": "collection", "entry": [{}] }}"#,
            entries.join(",")
        );
        let Ok(Value::Object(read)) = serde_json::from_str::<Value>(&text) else {
            panic!("the fixture should be a JSON object");
        };
        Bundle::from_json(&read, &mut Path::root("Bundle")).expect("the fixture should decode")
    }

    fn allergy(id: &str, meta: &str) -> String {
        format!(
            r#"{{ "resource": {{ "resourceType": "AllergyIntolerance", "id": "{id}"{meta}, "patient": {{ "reference": "Patient/p" }} }} }}"#
        )
    }

    fn claims(bundle: &Bundle) -> Vec<Vec<String>> {
        bundle
            .entry
            .iter()
            .filter_map(|entry| entry.resource.as_ref())
            .map(|resource| Json::to_json(resource).expect("an entry should encode"))
            .filter(|object| {
                object.get("resourceType").and_then(Value::as_str) == Some("AllergyIntolerance")
            })
            .map(|object| {
                object
                    .get("meta")
                    .and_then(|meta| meta.get("profile"))
                    .and_then(Value::as_array)
                    .map_or_default(|profiles| {
                        profiles
                            .iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect()
                    })
            })
            .collect()
    }

    #[test]
    fn every_entry_of_the_mapped_type_claims_the_profile_once() {
        let mut mapped = bundle(&[
            allergy("a1", ""),
            String::from(PROVENANCE),
            allergy(
                "a2",
                &format!(r#", "meta": {{ "profile": ["{PROFILE}"] }}"#),
            ),
        ]);
        claim(&mut mapped, "AllergyIntolerance", PROFILE).expect("the run should claim");
        assert_eq!(
            claims(&mapped),
            vec![vec![String::from(PROFILE)], vec![String::from(PROFILE)]],
            "both allergies claim the profile, and the one that held it holds it once"
        );
    }

    #[test]
    fn a_run_with_no_entry_of_the_mapped_type_is_refused() {
        let mut mapped = bundle(&[String::from(PROVENANCE)]);
        assert!(claim(&mut mapped, "AllergyIntolerance", PROFILE).is_err());
    }
}
