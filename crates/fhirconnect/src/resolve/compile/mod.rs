// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Compiling one context mapping into one immutable program.
//!
//! The compiler is a pure function of the loaded set, the operational
//! template, the FHIR element table and the registry of programmed functions.
//! It selects the start model mapping, applies the extensions the context
//! declares, resolves every path on both sides, and refuses on every
//! disagreement it finds rather than on the first.
//!
//! Two anchors travel with the walk. On the FHIR side `$fhirRoot` is the
//! expression of the enclosing mapping step and `$resource` the root of the
//! resource in play; on the openEHR side `$openehrRoot` is the path of the
//! enclosing step, `$archetype` the path the current model mapping is rooted
//! at and `$composition` the root of the template
//! (`docs/specs/fhirconnect/modules/ROOT/pages/basics/Variables.adoc`).

pub mod derived;
pub mod fhir;
pub mod header;
pub mod hierarchy;
pub mod mapping;
pub mod method;
pub mod openehr;
pub mod party;
pub mod port;

use std::path::PathBuf;
use std::sync::Arc;

use openehr_mapping_core::diagnostic::Diagnostic;
use openehr_mapping_core::diagnostic::ModelPath;
use openehr_mapping_core::diagnostic::Severity;
use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_rm::v1_2::paths::RmPath;

use crate::model::ast::ContextMappingFile;
use crate::model::ast::ModelMappingFile;
use crate::model::ast::keyword::ContextScope;
use crate::model::ast::keyword::DataType;
use crate::model::ast::keyword::Direction;
use crate::model::load::MappingSet;
use crate::model::semantic::MappingCodeRegistry;
use crate::resolve::error::ResolveCode;
use crate::resolve::extensions::diagnostic;
use crate::resolve::program::Program;
use crate::resolve::program::ProgramParts;
use crate::resolve::program::binding::ModelBinding;
use crate::resolve::program::binding::ResourceType;
use crate::resolve::program::root::Root;
use crate::resolve::program::target::FhirTarget;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::element::Table;
use crate::tree::path::FhirPath;
use openehr_mapping_core::index::paths::FlatId;
use openehr_mapping_core::party::PartyClass;

use crate::resolve::compile::fhir::root_expression;
use crate::resolve::compile::openehr::compaction_map;
use crate::resolve::compile::openehr::interior_paths;
use crate::resolve::compile::openehr::occurrences;

/// Compiles the context `context` names into one immutable program.
///
/// The result is shared behind an `Arc` and never changes; compiling the same
/// inputs twice yields the same program.
///
/// # Errors
///
/// Returns every refusal the compilation raised: an unknown or dangling
/// reference, a collision between two extensions, a version selector the files
/// and the template disagree on, and every path that does not resolve against
/// the template or the element table.
pub fn compile(
    set: &MappingSet,
    context: &MappingName,
    template: &WebTemplateIndex,
    table: &dyn Table,
    codes: &dyn MappingCodeRegistry,
) -> Result<Arc<Program>, Vec<Diagnostic>> {
    finish(Compiler::new(set, template, table, codes), context)
}

/// Compiles the context `context` names, which names the template
/// `specialisation`, against `parent`, a template `specialisation`
/// specialises, into one program that reads compositions of `parent`.
///
/// The program is bound to `parent`, and every path resolves against it, so
/// a mapping that reads a node only `specialisation` holds is refused. The
/// template version a context pins belongs to `specialisation` and is not
/// compared with `parent`'s. A context that names another template is
/// refused as [`compile`] refuses it.
///
/// # Errors
///
/// The refusals of [`compile`].
// NOTE: FHIRconnect v1.0.0 contextual-mapping.schema.json, `context.template` names one template; no
// specification governs reading its parent's compositions: our own design.
pub fn compile_for_parent(
    set: &MappingSet,
    context: &MappingName,
    parent: &WebTemplateIndex,
    specialisation: &str,
    table: &dyn Table,
    codes: &dyn MappingCodeRegistry,
) -> Result<Arc<Program>, Vec<Diagnostic>> {
    let mut compiler = Compiler::new(set, parent, table, codes);
    compiler.specialisation = Some(specialisation);
    finish(compiler, context)
}

/// Runs `compiler` over `context` and answers its program, or every
/// diagnostic when one refuses it.
fn finish(
    mut compiler: Compiler<'_>,
    context: &MappingName,
) -> Result<Arc<Program>, Vec<Diagnostic>> {
    let program = compiler.run(context);
    let refused = compiler
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity() == Severity::Error);
    match program {
        Some(program) if !refused => Ok(Arc::new(program.with_warnings(compiler.diagnostics))),
        _ => Err(compiler.diagnostics),
    }
}

/// The anchors and the model in play while one mapping method compiles.
#[derive(Debug, Clone)]
struct Scope {
    /// The resource type `$resource` names.
    resource: ResourceType,
    /// The expression `$fhirRoot` names, rooted at `$resource`.
    fhir: FhirPath,
    /// The path `$archetype` names.
    archetype: RmPath,
    /// The path `$openehrRoot` names.
    openehr: RmPath,
    /// The value node of the polymorphic `ELEMENT` at `openehr` that an enclosing
    /// method converts into, which a path below the value means.
    value: Option<FlatId>,
    /// The direction the enclosing file or method pinned.
    direction: Option<Direction>,
    /// The resources a `^` climbs into once it leaves this one, innermost
    /// first.
    enclosing: Vec<Enclosing>,
    /// The file whose `spec` keys the enclosing methods inherit.
    file: PathBuf,
    /// The `spec.conceptmap` of that file, when it writes one.
    conceptmap: Option<String>,
    /// The dotted name of the enclosing method, empty at the top level.
    prefix: String,
    /// The model mappings on the slot chain, the start first.
    chain: Vec<MappingName>,
    /// The archetype path each model on the chain was entered at, in the
    /// order of `chain`.
    entered_at: Vec<RmPath>,
    /// Whether the walk is inside a context entered through `slotContext`,
    /// where a slot of a composition model is skipped.
    nested: bool,
    /// The element `$resource` names in a slotted model whose
    /// `fhirConfig.structureDefinition` names no resource, the element the
    /// slot hands over; `None` where `$resource` is the resource root.
    element_root: Option<FhirPath>,
}

impl Scope {
    /// Returns this scope with `$fhirRoot` at `target`, rooted at the
    /// resource the target is bound in.
    ///
    /// A target a `^` run bound in an enclosing resource anchors what is
    /// written under it in that resource, so the scope climbs out of the
    /// references it left.
    fn anchored_at(&self, target: &FhirTarget) -> Self {
        let climbed = self.enclosing.len().saturating_sub(target.level());
        let mut scope = Self {
            fhir: target.expression().clone(),
            ..self.clone()
        };
        if let Some(outer) = climbed
            .checked_sub(1)
            .and_then(|index| self.enclosing.get(index))
        {
            scope.resource = outer.resource.clone();
            scope.enclosing = self.enclosing.iter().skip(climbed).cloned().collect();
        }
        scope
    }

    /// Returns the dotted name of a method called `name` in this scope.
    fn name_of(&self, name: &str) -> String {
        if self.prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{}.{name}", self.prefix)
        }
    }
}

/// One resource a `reference` mapping was written inside.
///
/// A `^` that leaves the resource a `reference` initializes carries on in the
/// expression that named the reference, which is what the worked `^^` example
/// does
/// (`docs/specs/fhirconnect/modules/ROOT/pages/basics/path_operators.adoc`,
/// §Recurrence and parent elements).
#[derive(Debug, Clone)]
struct Enclosing {
    /// The resource type `$resource` named there.
    resource: ResourceType,
    /// The expression that named the reference, rooted at that `$resource`.
    fhir: FhirPath,
}

/// What a compiled FHIR expression is used for.
///
/// A mapping writes the FHIR side unless it is pinned to `fhir->openehr`
/// (`docs/specs/fhirconnect/modules/ROOT/pages/basics/main.adoc`, §Direction),
/// so a filtering step there is a refusal. A condition is "applied on the
/// input data" and its own `targetAttribute` example is
/// `$resource.identifier.where(type.coding.code="room")`
/// (`docs/specs/fhirconnect/modules/ROOT/pages/basics/Conditions.adoc`), and a
/// `hierarchy` `with` and a `split.unique` are "used as an indicator" rather
/// than transformed
/// (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mappings/concept-type/HierarchyMappings.adoc`,
/// §Hierarchy and unique values), so those sites only ever read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    /// The expression is written through, unless `direction` pins the mapping
    /// to `fhir->openehr`.
    Write(Option<Direction>),
    /// The expression is only ever read, so a step that filters is legitimate.
    ReadOnly,
}

/// What the compiler reads of one mapping to derive its conversion.
#[derive(Debug, Clone, Copy)]
struct Derivation<'target> {
    fhir: Option<&'target FhirTarget>,
    openehr: Option<&'target OpenehrTarget>,
    data_type: Option<DataType>,
    direction: Option<Direction>,
    /// The mapping maps its two paths and nothing else: no `manual` entry and
    /// no other mapping method.
    plain: bool,
    children: bool,
}

/// The compiler's state for one run.
struct Compiler<'a> {
    set: &'a MappingSet,
    template: &'a WebTemplateIndex,
    table: &'a dyn Table,
    codes: &'a dyn MappingCodeRegistry,
    compacted: Vec<(RmPath, &'a ResolvedNode)>,
    interior: Vec<RmPath>,
    extensions: Vec<&'a ModelMappingFile>,
    diagnostics: Vec<Diagnostic>,
    models: Vec<ModelBinding>,
    /// The contexts the walk is inside, the root first.
    entered: Vec<&'a ContextMappingFile>,
    /// Every context a `slotContext` entered, in first-entry order.
    subs: Vec<&'a ContextMappingFile>,
    /// The demographic class the template is rooted at, when the context is a
    /// party context.
    party: Option<PartyClass>,
    /// The template a context may name in place of `template`, which
    /// specialises it ([`compile_for_parent`]).
    specialisation: Option<&'a str>,
}

impl<'a> Compiler<'a> {
    /// Creates a compiler over one loaded set and one template.
    fn new(
        set: &'a MappingSet,
        template: &'a WebTemplateIndex,
        table: &'a dyn Table,
        codes: &'a dyn MappingCodeRegistry,
    ) -> Self {
        Self {
            set,
            template,
            table,
            codes,
            compacted: compaction_map(template),
            interior: interior_paths(template),
            extensions: Vec::new(),
            diagnostics: Vec::new(),
            models: Vec::new(),
            entered: Vec::new(),
            subs: Vec::new(),
            party: PartyClass::from_rm_type(template.root().rm_type()),
            specialisation: None,
        }
    }

    /// Refuses `file` as the root of a program when it is a `scope: sub`
    /// context, answering whether it did.
    fn refuses_as_root(&mut self, file: &ContextMappingFile) -> bool {
        let declaration = file.context();
        // NOTE: sub-contexts.adoc §`scope`: a `scope: sub` context "is never a root: it does not split
        // bundles and is only entered via `slotContext`".
        if declaration.scope() != ContextScope::Sub {
            return false;
        }
        let context = file.header().name().value();
        let position = declaration.scope.as_ref().map_or(
            declaration.position,
            openehr_mapping_core::position::Located::position,
        );
        self.diagnostics.push(diagnostic(
            file.file(),
            context,
            ResolveCode::SubContextAsRoot,
            position,
            &ModelPath::root().field("context").field("scope"),
            format!("`{context}` is `scope: sub`, so it is entered through `slotContext` only"),
        ));
        true
    }

    /// Compiles one context, or returns `None` when it cannot start.
    fn run(&mut self, context: &MappingName) -> Option<Program> {
        let Some(file) = self.set.context(context) else {
            self.diagnostics.push(
                Diagnostic::error(
                    PathBuf::new(),
                    ResolveCode::UnknownContext.into(),
                    format!("`{context}` is no context mapping of the loaded set"),
                )
                .with_mapping_name(context.clone()),
            );
            return None;
        };
        let declaration = file.context();
        if self.refuses_as_root(file) {
            return None;
        }
        self.entered.push(file);
        let profile = Self::profile_of(file);
        let template = self.template_of(file);
        let start_name = declaration.start.value();
        let start = self.set.model(start_name).or_else(|| {
            self.diagnostics.push(diagnostic(
                file.file(),
                context,
                ResolveCode::UnknownContextReference,
                declaration.start.position(),
                &ModelPath::root().field("context").field("start"),
                format!("`{start_name}` is no model mapping of the loaded set"),
            ));
            None
        })?;
        self.extensions = self.extensions_of(file);
        let resource = self.resource_of(start)?;
        let archetypes = self.archetype_roots(start)?;
        let mut placed = Vec::with_capacity(archetypes.len());
        for archetype in archetypes {
            let axes = self.root_axes(start, &archetype)?;
            placed.push((archetype, axes));
        }
        let merged = self.merge(start);
        let mut roots = Vec::with_capacity(placed.len());
        for (place, (archetype, (node, axes))) in placed.into_iter().enumerate() {
            let scope = Scope {
                resource: resource.clone(),
                fhir: root_expression(),
                archetype: archetype.clone(),
                entered_at: vec![archetype.clone()],
                openehr: archetype,
                value: None,
                direction: start.spec().unidirectional.as_ref().map(|d| *d.value()),
                enclosing: Vec::new(),
                file: start.file().to_path_buf(),
                conceptmap: start
                    .spec()
                    .conceptmap
                    .as_ref()
                    .map(|url| url.value().clone()),
                prefix: String::new(),
                chain: vec![start_name.clone()],
                nested: false,
                element_root: None,
            };
            // NOTE: no specification governs this: our own design, a defect a further root shares
            // with the first is one diagnostic, so it is reported once.
            let before = (place > 0).then(|| core::mem::take(&mut self.diagnostics));
            let mappings = self.mappings(&merged.mappings, &scope);
            let preprocessors = self.preprocessors(start, &scope);
            if let Some(before) = before {
                let raised = core::mem::replace(&mut self.diagnostics, before);
                for diagnostic in raised {
                    if !self.diagnostics.contains(&diagnostic) {
                        self.diagnostics.push(diagnostic);
                    }
                }
            }
            roots.push(Root::new(node, axes, preprocessors, mappings));
        }
        self.unreached_extensions(file);
        for sub in core::mem::take(&mut self.subs) {
            self.unreached_extensions(sub);
        }
        let mut roots = roots.into_iter();
        let first = roots.next()?;
        Some(
            Program::new(ProgramParts {
                context: context.clone(),
                profile,
                template,
                resource,
                start: start_name.clone(),
                models: core::mem::take(&mut self.models),
                operational: declaration
                    .operational
                    .iter()
                    .map(|name| name.value().clone())
                    .collect(),
                preprocessors: Vec::new(),
                mappings: Vec::new(),
            })
            .with_roots(first, roots.collect())
            .with_party(self.party),
        )
    }

    /// Returns the template node at `archetype` and the repeating nodes on the
    /// way to it, or `None` when they do not resolve.
    fn root_axes(
        &mut self,
        start: &ModelMappingFile,
        archetype: &RmPath,
    ) -> Option<(Option<FlatId>, Vec<FlatId>)> {
        let root = self
            .template
            .nodes()
            .find(|node| node.rm_path() == archetype);
        let node = root.map(|node| node.flat_id().clone());
        match root.map(|node| occurrences(self.template, node)) {
            Some(Ok(axes)) => Some((node, axes)),
            None => Some((node, Vec::new())),
            Some(Err(error)) => {
                self.diagnostics.push(diagnostic(
                    start.file(),
                    start.header().name().value(),
                    ResolveCode::UnresolvedArchetypeRoot,
                    start.spec().position,
                    &ModelPath::root().field("spec").field("openEhrConfig"),
                    format!("the repeating nodes above `{archetype}` do not resolve: {error}"),
                ));
                None
            }
        }
    }
}
