// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The occurrences of a context's start archetype in a composition, named
//! without running the program.
//!
//! [`super::to_fhir_each`] maps each occurrence on its own and names it by
//! its positions and its entry path. A caller that addresses one occurrence
//! later, such as the FHIR facade reading one resource of a composition,
//! needs the same names before it runs anything, so it derives the same
//! deterministic id ([`crate::engine::identity::deterministic_id`]) the
//! `$tofhir` operation answers for that occurrence. No specification governs
//! how an occurrence is named: our own design.

use fhir_types::codec::Value;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::paths::FlatId;

use crate::engine::context::CallContext;
use crate::engine::outcome::Outcome;
use crate::engine::seam::Seams;
use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::groups;
use crate::engine::traverse::groups::Standing;
use crate::engine::traverse::identified::{Name, Names, is_identified};
use crate::engine::traverse::others::Others;
use crate::engine::traverse::times;
use crate::model::ast::keyword::Direction;
use crate::resolve::program::Program;
use crate::resolve::program::hierarchy::Hierarchy;
use crate::resolve::program::root::Root;
use crate::tree::element::Table;

/// One occurrence of a context's start archetype in a composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOccurrence {
    /// The place in template order of the root the occurrence sits under.
    root: usize,
    /// The 1-based instance of each repeating axis down to the start
    /// archetype; empty when the start archetype is on no repeating axis.
    positions: Vec<u32>,
    /// The path of the occurrence in the composition.
    path: String,
    /// What the id of the occurrence is made of, where that is not its path.
    name: Option<String>,
    /// The JSON pointer of the occurrence in the composition.
    pointer: String,
    /// Whether the occurrence is about somebody else than the patient.
    another: bool,
    /// Whether the context's own condition holds at the occurrence.
    admitted: bool,
    /// How it stands to the results beside it, as an analyte of a panel.
    standing: Option<Standing>,
    /// The standing that makes its resource say less than the record.
    beside: Option<Standing>,
}

impl StartOccurrence {
    /// Returns the place in template order of the root the occurrence sits
    /// under ([`Program::roots`]).
    #[must_use]
    pub const fn root(&self) -> usize {
        self.root
    }

    /// Returns the 1-based instance of each repeating axis down to the start
    /// archetype.
    #[must_use]
    pub fn positions(&self) -> &[u32] {
        &self.positions
    }

    /// Whether the occurrence is about the person of the record
    /// ([`openehr_mapping_core::subject`]). One that is not maps to no
    /// resource.
    #[must_use]
    pub const fn is_about_patient(&self) -> bool {
        !self.another
    }

    /// Whether the context's own `openehrCondition` holds at the occurrence.
    /// One it does not hold at maps to no resource
    /// ([`EngineError::NotApplicable`]).
    #[must_use]
    pub const fn is_admitted(&self) -> bool {
        self.admitted
    }

    /// Returns how the occurrence stands to the results beside it, `None` for
    /// one that is no analyte of a panel ([`groups`]).
    #[must_use]
    pub const fn standing(&self) -> Option<Standing> {
        self.standing
    }

    /// Returns the standing for which a resource of the occurrence says less than the
    /// record, its own or that of a susceptibility it holds
    /// ([`Standing::uncarried`]); `None` where it says all of it.
    #[must_use]
    pub const fn beside(&self) -> Option<Standing> {
        self.beside
    }

    /// Returns the path of the occurrence in the composition
    /// ([`WebTemplateIndex::entry_path`]): the first instance at a
    /// repeating node keeps the template's predicate and a later one takes
    /// its 1-based place in the container, and a context whose start is the
    /// composition itself names [`crate::engine::identity::ROOT_PATH`].
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns what the id of the occurrence is made of, which
    /// [`super::to_fhir_each`] answers for it.
    ///
    /// That is its path, which stays when an entry is added behind it. The
    /// place of an analyte or a specimen of a laboratory report comes to be
    /// another one's when one before it is removed, so it is named by what
    /// identifies it, its code and its specimen or its identifiers, and never by
    /// its result while it stands alone. One of several identified alike is
    /// named by all it holds.
    #[must_use]
    pub fn name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.path)
    }

    /// Returns the JSON pointer of the occurrence in the composition it was
    /// read from ([`WebTemplateIndex::entry_pointer`]), empty for the
    /// composition itself. The path names the occurrence and the pointer finds
    /// it.
    #[must_use]
    pub fn pointer(&self) -> &str {
        &self.pointer
    }
}

/// Returns every occurrence of `program`'s start archetype `composition`
/// holds, in document order, exactly as [`super::to_fhir_each`] names them.
///
/// A composition holding no occurrence answers an empty list.
///
/// # Errors
///
/// Returns [`EngineError::PartyProgram`] for a party program, and
/// [`EngineError::Template`] or [`EngineError::Position`] when the template
/// cannot answer for the start archetype's axes, and
/// [`EngineError::NoSubject`] for an entry that does not say whom it is about,
/// and [`EngineError::Condition`] when the context's condition cannot be read.
pub fn occurrences<T: Table + ?Sized>(
    program: &Program,
    table: &T,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<Vec<StartOccurrence>, EngineError> {
    super::composition_program(program)?;
    let others = Others::of(program.context().as_str(), index, composition)?;
    let names = names(program, index, composition)?;
    let told = groups::told(composition);
    let standings = groups::standings(composition.value());
    let mut found = Vec::new();
    for (place, root, instance) in root_instances(program, index, composition)? {
        // NOTE: an instance of the axes that holds no start archetype root is
        // no occurrence of it, a legitimate absence, as `to_fhir_each` reads
        // it; no specification governs this, our own design.
        let Some((path, pointer)) = entry_path(program, root, index, composition, &instance)?
        else {
            continue;
        };
        found.push(StartOccurrence {
            root: place,
            positions: instance.iter().map(|position| position.get()).collect(),
            name: names.at(&pointer).map(Name::as_path),
            standing: standings.get(&pointer).copied(),
            beside: groups::beside(&standings, &pointer),
            path,
            pointer,
            another: about_another(root, &others, &instance),
            admitted: admitted((program, root), table, index, &told, &instance)?,
        });
    }
    Ok(found)
}

/// Returns the names of the analytes and specimens of `composition` when
/// `program` starts at one, and none otherwise.
pub(super) fn names(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<Names, EngineError> {
    for root in program.roots().filter_map(Root::node) {
        let node = index
            .node_by_flat_id(root)
            .map_err(|source| EngineError::Template {
                mapping: String::from(program.context().as_str()),
                node: String::from(root.as_str()),
                source: Box::new(source),
            })?;
        if node.node_id().is_some_and(is_identified) {
            return Ok(Names::below(composition.value(), ""));
        }
    }
    Ok(Names::default())
}

/// Whether the context's own `openehrCondition` holds at the instance
/// `instance` of `root`, as a run over that instance decides it.
fn admitted<T: Table + ?Sized>(
    (program, root): (&Program, &Root),
    table: &T,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    instance: &[RmPosition],
) -> Result<bool, EngineError> {
    if root.openehr_condition(program.start()).is_none() {
        return Ok(true);
    }
    let context = CallContext::new();
    let shown = composition.shown();
    let mut run = Run::new(
        program,
        root,
        table,
        index,
        Direction::OpenehrToFhir,
        Seams::default(),
        &context,
        Value::Null,
        Some(&shown),
    );
    run.pin_root(instance);
    match run.admits_context() {
        Ok(()) => Ok(true),
        Err(EngineError::NotApplicable { .. }) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Whether a resource of the instance `instance` of `root` would be about
/// somebody else than the patient (`Others::own`).
pub(super) fn about_another(root: &Root, others: &Others, instance: &[RmPosition]) -> bool {
    root.node().is_some_and(|node| others.own(node, instance))
}

/// Returns how many resources of its own type `program` gives for the entry
/// `composition` is narrowed to.
///
/// That is one, or one for each instance of the node its start file splits by
/// (`types-of-mappings/concept-type/HierarchyMappings.adoc`, §split).
///
/// A caller that writes one resource back into the entry asks this first, since
/// the resource says nothing of the other instances. Values a split keeps
/// together by `unique` are counted apart, so the count is never too low.
///
/// # Errors
///
/// Returns [`EngineError::Template`] or [`EngineError::Position`] when the
/// template cannot answer for the instances.
pub fn split_into(
    program: &Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<usize, EngineError> {
    let Some(node) = program
        .hierarchy()
        .filter(|hierarchy| hierarchy.split_fhir().is_some())
        .and_then(Hierarchy::openehr)
    else {
        return Ok(1);
    };
    let context = program.context().as_str();
    Ok(
        instances_of(context, node.occurrences(), index, composition)?
            .len()
            .max(1),
    )
}

/// Runs `program` over the one occurrence `occurrence` names, producing its
/// resource, as [`super::to_fhir_each`] runs each occurrence.
///
/// A caller that maps the occurrences one at a time does so to hand each run
/// seams of its own, such as an identity sink anchored at that occurrence. A
/// time the composition names as filled is no value of it, as in
/// [`super::to_fhir`].
///
/// # Errors
///
/// [`EngineError`] for any element the occurrence cannot map, including
/// [`EngineError::NotApplicable`] when the context's condition does not hold
/// at it, and [`EngineError::AnotherSubject`] when it is about somebody else
/// than the patient.
pub fn to_fhir_at<T: Table + ?Sized>(
    program: &Program,
    table: &T,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    seams: &Seams<'_>,
    context: &CallContext,
    occurrence: &StartOccurrence,
) -> Result<Outcome<Value>, EngineError> {
    super::composition_program(program)?;
    let mut instance = Vec::with_capacity(occurrence.positions.len());
    for position in &occurrence.positions {
        instance.push(
            RmPosition::new(*position).map_err(|source| EngineError::Position {
                mapping: String::from(program.context().as_str()),
                source,
            })?,
        );
    }
    let root = program
        .root_at(occurrence.root)
        .ok_or_else(|| EngineError::UnknownRoot {
            context: String::from(program.context().as_str()),
            place: occurrence.root,
        })?;
    let mut outcome = super::read_out(
        program,
        root,
        table,
        index,
        &groups::told(composition).shown(),
        Some(composition),
        seams,
        context,
        &instance,
    )?;
    times::unknown(&mut outcome, composition);
    Ok(outcome)
}

/// One instance of a start archetype: the place in template order of the root
/// it sits under, that root, and the positions of the root's repeating axes.
pub(super) type RootInstance<'p> = (usize, &'p Root, Vec<RmPosition>);

/// Returns every instance of the program's start archetype the composition
/// holds, each with the place and the root it sits under: the roots in
/// template order, and the instances of one root as the positions of its
/// repeating axes, in document order.
///
/// A root on no repeating axis has the one instance `[]`.
pub(super) fn root_instances<'p>(
    program: &'p Program,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<Vec<RootInstance<'p>>, EngineError> {
    let context = program.context().as_str();
    let mut all = Vec::new();
    for (place, root) in program.roots().enumerate() {
        for instance in instances_of(context, root.axes(), index, composition)? {
            all.push((place, root, instance));
        }
    }
    Ok(all)
}

/// Returns every instance the composition holds of the node below the repeating
/// nodes `axes`, as its position at each, in document order.
pub(super) fn instances_of(
    context: &str,
    axes: &[FlatId],
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<Vec<Vec<RmPosition>>, EngineError> {
    let mut found: Vec<Vec<RmPosition>> = vec![Vec::new()];
    for axis in axes {
        let refuse = |source| EngineError::Template {
            mapping: String::from(context),
            node: String::from(axis.as_str()),
            source: Box::new(source),
        };
        let node = index.node_by_flat_id(axis).map_err(refuse)?;
        let mut deeper = Vec::new();
        for prefix in found {
            let mut instance = 1u32;
            while instance <= super::INSTANCE_CEILING {
                let mut positions = prefix.clone();
                positions.push(RmPosition::new(instance).map_err(|source| {
                    EngineError::Position {
                        mapping: String::from(context),
                        source,
                    }
                })?);
                if !index.holds(composition, node, &positions).map_err(refuse)? {
                    break;
                }
                deeper.push(positions);
                instance = instance.saturating_add(1);
            }
        }
        found = deeper;
    }
    Ok(found)
}

/// Returns the path that names one instance of the program's start archetype
/// root in `composition` and the JSON pointer it is at, or `None` when the instance holds no root.
///
/// A program with no root node in its template, a context whose start is the
/// composition itself, names [`crate::engine::identity::ROOT_PATH`].
pub(super) fn entry_path(
    program: &Program,
    root: &Root,
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    instance: &[RmPosition],
) -> Result<Option<(String, String)>, EngineError> {
    let Some(root) = root.node() else {
        return Ok(Some((
            String::from(crate::engine::identity::ROOT_PATH),
            String::new(),
        )));
    };
    let refuse = |source| EngineError::Template {
        mapping: String::from(program.context().as_str()),
        node: String::from(root.as_str()),
        source: Box::new(source),
    };
    let node = index.node_by_flat_id(root).map_err(refuse)?;
    let named = index
        .entry_path(composition, node, instance)
        .map_err(refuse)?;
    let pointer = index
        .entry_pointer(composition, node, instance)
        .map_err(refuse)?;
    Ok(named.zip(pointer).map(|(path, pointer)| {
        let rendered = path.to_string();
        if rendered.is_empty() {
            (String::from(crate::engine::identity::ROOT_PATH), pointer)
        } else {
            (rendered, pointer)
        }
    }))
}
