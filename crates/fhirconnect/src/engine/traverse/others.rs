// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The entries of a composition that are about somebody else than the person
//! of the record, which no run out to FHIR reads.
//!
//! A mapped resource names the patient as its subject, so an entry about a
//! mother or an unborn child would say of the patient what was said of
//! another. FHIRconnect v1.0.0 is silent on `ENTRY.subject`: the rule is
//! [`openehr_mapping_core::subject`]'s, and where the run applies it is our own
//! design. An entry about somebody else is no input of any mapping, at the
//! start archetype or anywhere else a path reaches it, and every other
//! instance keeps its place.

use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::paths::FlatId;
use openehr_mapping_core::subject;
use openehr_mapping_core::subject::Subject;
use openehr_rm::v1_2::model;

use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::occurrence;
use crate::resolve::compile::openehr::occurrences;

/// The entries of one composition that are about somebody else.
#[derive(Debug, Clone, Default)]
pub(super) struct Others {
    entries: Vec<Other>,
    /// Whether the composition holds no entry about the patient.
    alone: bool,
}

/// One entry about somebody else.
#[derive(Debug, Clone)]
struct Other {
    /// The template node of the entry.
    node: FlatId,
    /// The instance of each repeating node down to the entry.
    positions: Vec<RmPosition>,
    /// The archetype of the entry.
    archetype: String,
    /// The path that names the entry in the composition.
    path: String,
}

impl Others {
    /// Reads whom each entry of `composition` is about, for a run of
    /// `context`.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::NoSubject`] for an entry that names no subject,
    /// and [`EngineError::Template`] or [`EngineError::Position`] when the
    /// template cannot answer for an entry's instances.
    pub(super) fn of(
        context: &str,
        index: &WebTemplateIndex,
        composition: &CanonicalComposition,
    ) -> Result<Self, EngineError> {
        let (mut own, mut another) = (false, false);
        for entry in subject::entries(composition.value()) {
            match subject::of_entry(entry) {
                Ok(Subject::Patient) => own = true,
                Ok(Subject::Another) => another = true,
                Err(source) => {
                    return Err(EngineError::NoSubject {
                        context: String::from(context),
                        source,
                    });
                }
            }
        }
        if !another {
            return Ok(Self::default());
        }
        let mut entries = Vec::new();
        for node in index
            .nodes()
            .filter(|node| model::is_a(node.rm_type(), subject::ENTRY))
        {
            Self::at(context, index, composition, node, &mut entries)?;
        }
        Ok(Self {
            entries,
            alone: !own,
        })
    }

    /// Adds to `found` each instance of the entry node `node` that is about
    /// somebody else.
    fn at(
        context: &str,
        index: &WebTemplateIndex,
        composition: &CanonicalComposition,
        node: &ResolvedNode,
        found: &mut Vec<Other>,
    ) -> Result<(), EngineError> {
        let refuse = |source| EngineError::Template {
            mapping: String::from(context),
            node: String::from(node.aql_path().as_str()),
            source: Box::new(source),
        };
        let axes = occurrences(index, node).map_err(refuse)?;
        for positions in occurrence::instances_of(context, &axes, index, composition)? {
            let Some(path) = index
                .entry_path(composition, node, &positions)
                .map_err(refuse)?
            else {
                continue;
            };
            // The path names the entry as the template does and not always as the data does, so
            // the entry is read where the walk found it, and one not found there is nobody's.
            let entry = index
                .entry_pointer(composition, node, &positions)
                .map_err(refuse)?
                .and_then(|pointer| composition.value().pointer(&pointer));
            if entry.map(subject::of_entry) == Some(Ok(Subject::Patient)) {
                continue;
            }
            found.push(Other {
                node: node.flat_id().clone(),
                positions,
                archetype: String::from(node.node_id().unwrap_or(node.rm_type())),
                path: path.to_string(),
            });
        }
        Ok(())
    }

    /// Whether the instance `positions` names of the node `node` is an entry
    /// about somebody else, or lies in one.
    pub(super) fn holds(&self, node: &FlatId, positions: &[RmPosition]) -> bool {
        self.entries.iter().any(|other| {
            (*node == other.node || is_below(&other.node, node))
                && positions.get(..other.positions.len()) == Some(other.positions.as_slice())
        })
    }

    /// Whether a resource of the root at `node` would be about somebody else: the
    /// instance `positions` names is such an entry, lies in one, or is the
    /// composition or a section of one that says nothing of the patient.
    pub(super) fn own(&self, node: &FlatId, positions: &[RmPosition]) -> bool {
        self.holds(node, positions)
            || (self.alone && self.entries.iter().any(|other| is_below(node, &other.node)))
    }

    /// Returns one loss for each entry below the node `root` a run rooted there
    /// left out, at its place. The caller of a run rooted at an entry counts
    /// the others.
    pub(super) fn losses(&self, root: &FlatId) -> impl Iterator<Item = Warning> {
        let below = self
            .entries
            .iter()
            .filter(|other| is_below(root, &other.node));
        below.map(|other| {
            Warning::new(
                Loss::AnotherSubject {
                    archetype: other.archetype.clone(),
                    count: 1,
                },
                Location::default().with_openehr(other.path.clone()),
            )
        })
    }
}

/// Whether `node` is a template node strictly below `ancestor`: a flat id is
/// the `/`-joined chain of node ids from the root of the template.
pub(super) fn is_below(ancestor: &FlatId, node: &FlatId) -> bool {
    node.as_str()
        .strip_prefix(ancestor.as_str())
        .is_some_and(|below| below.starts_with('/'))
}
