// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a template requires, where its source leaves that to a default.
//!
//! ADL 1.4 reads an object in a container that states no occurrences as `1..1`
//! (ADL 1.4 `master05` §Occurrences), and AOM2 as optional (AOM2 `master04.5`
//! §Occurrences inferencing rules). A template built over archetypes in their
//! published ADL 1.4 form so shows a mandatory node as an optional one, while a CDR
//! holds the converted form, which states them. No specification governs taking the
//! one from the other: our own design.

use crate::index::ResolvedNode;
use crate::index::WebTemplateIndex;

impl WebTemplateIndex {
    /// Returns this index with the nodes `stored` requires, the same template in the form a
    /// CDR stores, required too.
    #[must_use]
    pub fn requiring(mut self, stored: &Self) -> Self {
        let mandatory = stored.nodes().filter(|node| stored.requires(node));
        self.required = mandatory.map(|node| node.aql_path().clone()).collect();
        self
    }

    /// Returns whether the template requires `node` where the node above it stands.
    #[must_use]
    pub fn requires(&self, node: &ResolvedNode) -> bool {
        node.min().is_some_and(|min| min >= 1) || self.required.contains(node.aql_path())
    }
}
