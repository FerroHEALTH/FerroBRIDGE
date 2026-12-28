// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! One template node a context's start archetype is rooted at.
//!
//! A template may place the start archetype at several nodes, as a patient
//! summary holds one problem archetype under both its problem list and its
//! past problems. FHIRconnect v1.0.0 is silent on a start archetype carried
//! at several template nodes, so the program holds one [`Root`] per node, in
//! template order, each compiled against its own node: no specification
//! governs this, our own design.

use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::index::paths::FlatId;

use crate::resolve::program::condition::Condition;
use crate::resolve::program::hierarchy::Hierarchy;
use crate::resolve::program::hierarchy::Preprocessor;
use crate::resolve::program::mapping::Mapping;

/// One template node the start archetype is rooted at, with the
/// preprocessors and mappings compiled against it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    node: Option<FlatId>,
    axes: Vec<FlatId>,
    preprocessors: Vec<Preprocessor>,
    mappings: Vec<Mapping>,
}

impl Root {
    /// Assembles a root from what the compiler resolved at one node.
    #[must_use]
    pub(crate) const fn new(
        node: Option<FlatId>,
        axes: Vec<FlatId>,
        preprocessors: Vec<Preprocessor>,
        mappings: Vec<Mapping>,
    ) -> Self {
        Self {
            node,
            axes,
            preprocessors,
            mappings,
        }
    }

    /// Returns a copy of this root with the mappings `kept` admits.
    pub(crate) fn only(&self, kept: impl Fn(&Mapping) -> bool) -> Self {
        let mappings = self.mappings.iter().filter(|mapping| kept(mapping));
        Self {
            mappings: mappings.cloned().collect(),
            ..self.clone()
        }
    }

    /// Returns the template node of this root, `None` when the template
    /// holds no node at the archetype's path.
    #[must_use]
    pub const fn node(&self) -> Option<&FlatId> {
        self.node.as_ref()
    }

    /// Returns the repeating nodes on the way to this root, the root itself
    /// included, outermost first.
    #[must_use]
    pub fn axes(&self) -> &[FlatId] {
        &self.axes
    }

    /// Returns the preprocessor of every file that gates this root, in
    /// application order: the start model mapping first, then its extensions.
    #[must_use]
    pub fn preprocessors(&self) -> &[Preprocessor] {
        &self.preprocessors
    }

    /// Returns the compiled mappings of this root, in execution order.
    #[must_use]
    pub fn mappings(&self) -> &[Mapping] {
        &self.mappings
    }

    /// Returns the preprocessor of the start model mapping `start`.
    #[must_use]
    pub fn preprocessor(&self, start: &MappingName) -> Option<&Preprocessor> {
        self.preprocessors
            .iter()
            .find(|preprocessor| preprocessor.model() == start)
    }

    /// Returns the hierarchy mapping of the start model mapping `start`.
    #[must_use]
    pub fn hierarchy(&self, start: &MappingName) -> Option<&Hierarchy> {
        self.preprocessor(start).and_then(Preprocessor::hierarchy)
    }

    /// Returns the condition of the start model mapping `start` the FHIR to
    /// openEHR direction evaluates.
    #[must_use]
    pub fn fhir_condition(&self, start: &MappingName) -> Option<&Condition> {
        self.preprocessor(start)
            .and_then(Preprocessor::fhir_condition)
    }

    /// Returns the condition the openEHR to FHIR direction evaluates: the one of
    /// the start model mapping `start`, or else of the first extension that has
    /// one, so a context can leave out what the same model gives in another.
    #[must_use]
    pub fn openehr_condition(&self, start: &MappingName) -> Option<&Condition> {
        self.preprocessor(start)
            .and_then(Preprocessor::openehr_condition)
            .or_else(|| {
                self.preprocessors
                    .iter()
                    .find_map(Preprocessor::openehr_condition)
            })
    }
}
