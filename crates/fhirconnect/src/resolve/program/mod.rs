// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The immutable output of compiling one context mapping.
//!
//! A [`Program`] is built once by [`crate::resolve::compile`] and never
//! changes afterwards: every field is private, no method takes `&mut self`,
//! and the type is handed around behind an `Arc`. Everything the interpreter
//! needs is already resolved here, so running a mapping parses no path and
//! reads no mapping file.
//!
//! The rendering [`Program`] writes through [`fmt::Display`] is the shape the
//! snapshot tests pin. It is a plain indented tree rather than a
//! serialization, because nothing outside a test reads a program back.

pub mod binding;
pub mod condition;
pub mod hierarchy;
pub mod manual;
pub mod mapping;
pub mod port;
pub mod root;
pub mod target;

use core::fmt;
use std::path::Path;

use openehr_mapping_core::diagnostic::Diagnostic;
use openehr_mapping_core::header::archetype::ArchetypeId;
use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::index::paths::FlatId;

use crate::model::ast::keyword::ConditionOperator;
use crate::model::ast::keyword::Direction;
use crate::resolve::program::binding::ModelBinding;
use crate::resolve::program::binding::ProfileBinding;
use crate::resolve::program::binding::ResourceType;
use crate::resolve::program::binding::TemplateBinding;
use crate::resolve::program::condition::Condition;
use crate::resolve::program::hierarchy::Hierarchy;
use crate::resolve::program::hierarchy::Preprocessor;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;
use crate::resolve::program::mapping::render_preprocessor;
use crate::resolve::program::root::Root;
use crate::tree::element::Move;
use openehr_mapping_core::party::PartyClass;

/// The most times one model mapping may stand on one slot chain.
///
/// A `slotArchetype` may name a model already on its chain, as a medication's
/// constituent is itself a medication: the recursion descends while the
/// template carries a node at the slot, ends where it carries none, and is
/// refused past this depth. FHIRconnect v1.0.0 is silent on a recursive slot
/// (`types-of-mappings/concept-type/SlotArchetypes.adoc`): our own design.
pub const SLOT_DEPTH_LIMIT: usize = 8;

/// One compiled context: the immutable program the interpreter runs.
///
/// Nothing mutates a program after [`crate::resolve::compile`] returns it: the
/// fields are private, every method takes `&self`, and the program is shared
/// behind an `Arc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    context: MappingName,
    profile: ProfileBinding,
    template: TemplateBinding,
    resource: ResourceType,
    start: MappingName,
    models: Vec<ModelBinding>,
    operational: Vec<MappingName>,
    first: Root,
    further: Vec<Root>,
    inbound: usize,
    warnings: Vec<Diagnostic>,
    party: Option<PartyClass>,
}

/// Everything a program carries, as the compiler assembles it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramParts {
    /// The `metadata.name` of the context mapping.
    pub context: MappingName,
    /// The profile the context maps.
    pub profile: ProfileBinding,
    /// The template the context maps.
    pub template: TemplateBinding,
    /// The resource type the start model mapping names.
    pub resource: ResourceType,
    /// The model mapping the context starts at.
    pub start: MappingName,
    /// Every model mapping compiled, in first-use order.
    pub models: Vec<ModelBinding>,
    /// The operational mappings the context declares.
    pub operational: Vec<MappingName>,
    /// The compiled preprocessor of the start model mapping and of every
    /// extension applied to it, in application order.
    pub preprocessors: Vec<Preprocessor>,
    /// The compiled mappings, in execution order.
    pub mappings: Vec<Mapping>,
}

impl Program {
    /// Assembles a program rooted at no template node, the parts'
    /// preprocessors and mappings its one root.
    #[must_use]
    pub fn new(parts: ProgramParts) -> Self {
        Self {
            context: parts.context,
            profile: parts.profile,
            template: parts.template,
            resource: parts.resource,
            start: parts.start,
            models: parts.models,
            operational: parts.operational,
            first: Root::new(None, Vec::new(), parts.preprocessors, parts.mappings),
            further: Vec::new(),
            inbound: 0,
            warnings: Vec::new(),
            party: None,
        }
    }

    /// Returns this program rooted at `first` and then at every root of
    /// `further`, in template order.
    #[must_use]
    pub(crate) fn with_roots(mut self, first: Root, further: Vec<Root>) -> Self {
        self.first = first;
        self.further = further;
        self.inbound = 0;
        self
    }

    /// Returns a copy of this program that writes an inbound resource under
    /// its root at `place` in template order, or `None` when it has no root
    /// there.
    ///
    /// A program writes under its first root unless it is told otherwise; an
    /// update of a resource whose entry sits under another root writes there,
    /// so the entry keeps its place. FHIRconnect v1.0.0 is silent on a start
    /// archetype carried at several template nodes: no specification governs
    /// this, our own design.
    #[must_use]
    pub fn writing_at(&self, place: usize) -> Option<Self> {
        self.root_at(place)?;
        let mut program = self.clone();
        program.inbound = place;
        Some(program)
    }

    /// Returns a copy of this program that maps `element` of its resource alone.
    ///
    /// A mapping on the resource itself stays, since its children or its
    /// `manual` may write the element.
    #[must_use]
    pub fn of_element(&self, element: &str) -> Self {
        let names = |mapping: &Mapping| {
            mapping
                .fhir()
                .and_then(|target| target.resolved().moves().first())
                .is_none_or(|first| match *first {
                    Move::Member(ref field) | Move::Choice { ref field, .. } => {
                        field.key() == element
                    }
                    _ => false,
                })
        };
        Self {
            first: self.first.only(names),
            further: self.further.iter().map(|root| root.only(names)).collect(),
            ..self.clone()
        }
    }

    /// Returns every root of the program, in template order.
    ///
    /// A context's start archetype the template carries at several nodes has
    /// one root per node; any other program has one root.
    pub fn roots(&self) -> impl Iterator<Item = &Root> {
        core::iter::once(&self.first).chain(&self.further)
    }

    /// Returns the first root in template order.
    #[must_use]
    pub const fn first_root(&self) -> &Root {
        &self.first
    }

    /// Returns the root at `place` in template order.
    #[must_use]
    pub fn root_at(&self, place: usize) -> Option<&Root> {
        match place.checked_sub(1) {
            None => Some(&self.first),
            Some(further) => self.further.get(further),
        }
    }

    /// Returns the place in template order of the root an inbound resource is
    /// written under.
    #[must_use]
    pub const fn inbound_place(&self) -> usize {
        self.inbound
    }

    /// Returns the root an inbound resource is written under.
    #[must_use]
    pub fn inbound_root(&self) -> &Root {
        self.root_at(self.inbound).unwrap_or(&self.first)
    }

    /// Returns the template node of the start model's first archetype root,
    /// `None` when the template holds no node at that path.
    #[must_use]
    pub fn root(&self) -> Option<&FlatId> {
        self.first.node()
    }

    /// Returns the repeating nodes on the way to the start model's first
    /// archetype root, the root itself included, outermost first.
    ///
    /// `$archetype` is "the root of the archetype" as `$resource` is the root
    /// of the resource
    /// (`docs/specs/fhirconnect/modules/ROOT/pages/basics/Variables.adoc`,
    /// §`$archetype` and `$resource`), so a run into openEHR writes one
    /// resource into one instance of the root and binds these axes to it
    /// before the first mapping runs.
    #[must_use]
    pub fn root_axes(&self) -> &[FlatId] {
        self.first.axes()
    }

    /// Returns this program as a party context rooted at `party`.
    #[must_use]
    pub(crate) const fn with_party(mut self, party: Option<PartyClass>) -> Self {
        self.party = party;
        self
    }

    /// Returns the demographic class the program is rooted at, when it
    /// compiled a party context, and `None` for a composition context.
    ///
    /// The class is the RM type of the operational template's root. No
    /// specification governs a party context: our own design.
    #[must_use]
    pub const fn party(&self) -> Option<PartyClass> {
        self.party
    }

    /// Returns this program with the warnings its compilation raised.
    #[must_use]
    pub(crate) fn with_warnings(mut self, warnings: Vec<Diagnostic>) -> Self {
        self.warnings = warnings;
        self
    }

    /// Returns the warnings the compilation raised: what it accepted and found
    /// worth reporting, in the order it found them.
    #[must_use]
    pub fn warnings(&self) -> &[Diagnostic] {
        &self.warnings
    }

    /// Returns the `metadata.name` of the context mapping.
    #[must_use]
    pub const fn context(&self) -> &MappingName {
        &self.context
    }

    /// Returns the profile the context maps.
    #[must_use]
    pub const fn profile(&self) -> &ProfileBinding {
        &self.profile
    }

    /// Returns the template the context maps.
    #[must_use]
    pub const fn template(&self) -> &TemplateBinding {
        &self.template
    }

    /// Returns the resource type the program reads and writes.
    #[must_use]
    pub const fn resource(&self) -> &ResourceType {
        &self.resource
    }

    /// Returns the model mapping the context starts at.
    #[must_use]
    pub const fn start(&self) -> &MappingName {
        &self.start
    }

    /// Returns every model mapping the program compiled, in first-use order.
    #[must_use]
    pub fn models(&self) -> &[ModelBinding] {
        &self.models
    }

    /// Returns the operational mappings the context declares.
    #[must_use]
    pub fn operational(&self) -> &[MappingName] {
        &self.operational
    }

    /// Returns the preprocessor of every file that gates this program, in
    /// application order: the start model mapping first, then its extensions.
    #[must_use]
    pub fn preprocessors(&self) -> &[Preprocessor] {
        self.first.preprocessors()
    }

    /// Returns the preprocessor of the start model mapping at the first root.
    #[must_use]
    pub fn preprocessor(&self) -> Option<&Preprocessor> {
        self.first.preprocessor(&self.start)
    }

    /// Returns the compiled hierarchy mapping, when the start model has one.
    #[must_use]
    pub fn hierarchy(&self) -> Option<&Hierarchy> {
        self.preprocessor().and_then(Preprocessor::hierarchy)
    }

    /// Returns the preprocessor condition of the start model mapping the FHIR
    /// to openEHR direction evaluates.
    #[must_use]
    pub fn fhir_condition(&self) -> Option<&Condition> {
        self.preprocessor().and_then(Preprocessor::fhir_condition)
    }

    /// Returns the condition the openEHR to FHIR direction evaluates at the start
    /// of the program ([`Root::openehr_condition`]).
    #[must_use]
    pub fn openehr_condition(&self) -> Option<&Condition> {
        self.first.openehr_condition(&self.start)
    }

    /// Returns the compiled mappings, in execution order.
    #[must_use]
    pub fn mappings(&self) -> &[Mapping] {
        self.first.mappings()
    }

    /// Whether the program only reads: every mapping of its context is
    /// `unidirectional: openehr->fhir`, so it writes nothing into openEHR and a
    /// run into it would build a composition that holds none of the resource
    /// (`docs/specs/fhirconnect/modules/ROOT/pages/basics/main.adoc`,
    /// §Direction; no specification governs the refusal: our own design).
    #[must_use]
    pub fn read_only(&self) -> bool {
        !self.mappings().is_empty()
            && self
                .mappings()
                .iter()
                .all(|mapping| mapping.direction() == Some(Direction::OpenehrToFhir))
    }

    /// Whether a run of this program out of openEHR creates the resource of
    /// every entry `other` starts at, so `other` adds none to what a
    /// composition of their template maps to.
    ///
    /// It does when at each root of `other` one of its `reference` mappings
    /// slots that node into the resource type of `other` by a model mapping
    /// of the same file `other` maps it by, and no condition of the record on the
    /// way there leaves one out: there is none, or two mappings share the
    /// record between them, as the event of a report and those of its panels.
    /// A mapping of another set says something else, even under the same name.
    /// FHIRconnect v1.0.0 is silent on two contexts over one template: our own
    /// design.
    #[must_use]
    pub fn creates_every(&self, other: &Self) -> bool {
        let shared = |model: &MappingName| {
            let mine = self.file_of(model);
            mine.is_some() && mine == other.file_of(model)
        };
        self.template.id() == other.template.id()
            && other.roots().all(|held| {
                held.node().is_some_and(|node| {
                    self.roots().any(|root| {
                        let mut found = Vec::new();
                        let wanted = (&other.resource, node);
                        creations(root.mappings(), wanted, &shared, (false, &[]), &mut found);
                        unconditional(root.preprocessors()) && cover(&found)
                    })
                })
            })
    }

    /// Returns the file the program compiled the model mapping `name` from.
    fn file_of(&self, name: &MappingName) -> Option<&Path> {
        self.models
            .iter()
            .find(|model| model.name() == name)?
            .file()
    }

    /// Returns the mapping method of this dotted name, at any depth.
    ///
    /// A method is addressed by its name, and "this can be also the child
    /// method. The path then would be `appendTo: parent.child`"
    /// (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mapping-files/extension-methods.adoc`,
    /// §Append), which is the name a compiled mapping carries.
    #[must_use]
    pub fn mapping_named(&self, name: &str) -> Option<&Mapping> {
        walk_mappings(self.first.mappings()).find(|mapping| mapping.name() == name)
    }
}

/// Whether no preprocessor asks a condition of the record.
fn unconditional(preprocessors: &[Preprocessor]) -> bool {
    preprocessors
        .iter()
        .all(|preprocessor| preprocessor.openehr_condition().is_none())
}

/// Adds to `found` the conditions of the record under which each of `mappings`,
/// or a mapping under one, hands the template node `node` over to a model mapping
/// that is `shared` as a `resource`: none where it always does.
///
/// `gates` are the conditions around `mappings`, and `inside` says whether they
/// make such a resource.
fn creations<'m>(
    mappings: &'m [Mapping],
    (resource, node): (&ResourceType, &FlatId),
    shared: &dyn Fn(&MappingName) -> bool,
    (inside, gates): (bool, &[&'m Condition]),
    found: &mut Vec<Vec<&'m Condition>>,
) {
    for mapping in mappings {
        if mapping.direction() == Some(Direction::FhirToOpenehr) {
            continue;
        }
        let mut gates = gates.to_vec();
        gates.extend(mapping.openehr_condition());
        if inside && slots(mapping, node, shared) {
            found.push(gates);
            continue;
        }
        let wanted = (resource, node);
        match mapping.method() {
            Method::Reference {
                resource: created,
                mappings,
            } => creations(
                mappings,
                wanted,
                shared,
                (created == resource, &gates),
                found,
            ),
            Method::Slot {
                preprocessors,
                mappings,
                ..
            }
            | Method::SlotContext {
                preprocessors,
                mappings,
                ..
            } => {
                if unconditional(preprocessors) {
                    creations(mappings, wanted, shared, (false, &gates), found);
                }
            }
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => {}
        }
        creations(
            mapping.followed_by(),
            wanted,
            shared,
            (inside, &gates),
            found,
        );
    }
}

/// Whether one list of the conditions `found` holds whatever the record says: one
/// asks nothing, or two conditions share the record between them and the lists
/// cover each half.
///
/// Two do when they ask one attribute for the same values, one that it holds one
/// of them and the other that it holds none.
fn cover(found: &[Vec<&Condition>]) -> bool {
    if found.iter().any(Vec::is_empty) {
        return true;
    }
    let of = |operator: ConditionOperator| {
        found
            .iter()
            .flatten()
            .copied()
            .filter(move |condition| condition.operator() == operator)
    };
    of(ConditionOperator::OneOf).any(|holds| {
        of(ConditionOperator::NotOf).any(|holds_none| {
            holds.attributes() == holds_none.attributes()
                && holds.criteria() == holds_none.criteria()
                && cover(&given(found, holds, holds_none))
                && cover(&given(found, holds_none, holds))
        })
    })
}

/// Returns the lists of `found` that can hold where `holds` does and `fails` does
/// not, each with what is left to ask.
fn given<'m>(
    found: &[Vec<&'m Condition>],
    holds: &Condition,
    fails: &Condition,
) -> Vec<Vec<&'m Condition>> {
    found
        .iter()
        .filter(|gates| !gates.contains(&fails))
        .map(|gates| {
            gates
                .iter()
                .copied()
                .filter(|gate| *gate != holds)
                .collect()
        })
        .collect()
}

/// Whether `mapping` hands the template node `node` over to a model mapping that
/// is `shared`, where its own condition holds.
fn slots(mapping: &Mapping, node: &FlatId, shared: &dyn Fn(&MappingName) -> bool) -> bool {
    matches!(
        mapping.method(),
        Method::Slot { model, preprocessors, .. }
        | Method::SlotContext { model, preprocessors, .. }
            if unconditional(preprocessors) && shared(model)
    ) && mapping
        .openehr()
        .is_some_and(|target| target.node().flat_id() == node)
}

/// Walks a mapping tree, parents first, through every nesting a method has.
pub(crate) fn walk_mappings(mappings: &[Mapping]) -> impl Iterator<Item = &Mapping> {
    let mut found: Vec<&Mapping> = Vec::new();
    let mut stack: Vec<&Mapping> = mappings.iter().rev().collect();
    while let Some(mapping) = stack.pop() {
        found.push(mapping);
        let nested = match *mapping.method() {
            Method::Reference { ref mappings, .. }
            | Method::Slot { ref mappings, .. }
            | Method::SlotContext { ref mappings, .. } => mappings.as_slice(),
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => &[][..],
        };
        for child in nested.iter().chain(mapping.followed_by()).rev() {
            stack.push(child);
        }
    }
    found.into_iter()
}

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "program {}", self.context)?;
        writeln!(f, "  profile {}", self.profile)?;
        writeln!(f, "  template {}", self.template)?;
        writeln!(f, "  resource {}", self.resource)?;
        writeln!(f, "  start {}", self.start)?;
        if let Some(party) = self.party {
            writeln!(f, "  party {party}")?;
        }
        if !self.first.axes().is_empty() {
            let axes: Vec<&str> = self.first.axes().iter().map(FlatId::as_str).collect();
            writeln!(f, "  root axes [{}]", axes.join(", "))?;
        }
        for model in &self.models {
            writeln!(
                f,
                "  model {} version {} archetype {} revision {}",
                model.name(),
                model.version(),
                model
                    .archetype()
                    .map_or_else(|| String::from("-"), ArchetypeId::to_string),
                model.revision()
            )?;
            for extension in model.extensions() {
                writeln!(f, "    extension {extension}")?;
            }
        }
        for operational in &self.operational {
            writeln!(f, "  operational {operational}")?;
        }
        for preprocessor in self.first.preprocessors() {
            render_preprocessor(f, "  ", preprocessor)?;
        }
        for mapping in self.first.mappings() {
            mapping.render(f, 1)?;
        }
        for root in &self.further {
            let axes: Vec<&str> = root.axes().iter().map(FlatId::as_str).collect();
            writeln!(
                f,
                "  further root {} axes [{}]",
                root.node().map_or("-", FlatId::as_str),
                axes.join(", ")
            )?;
            for preprocessor in root.preprocessors() {
                render_preprocessor(f, "    ", preprocessor)?;
            }
            for mapping in root.mappings() {
                mapping.render(f, 2)?;
            }
        }
        for warning in &self.warnings {
            writeln!(f, "  warning {}: {}", warning.code(), warning.message())?;
        }
        Ok(())
    }
}
