// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How often a template lets a node stand, and what it requires where its source
//! leaves that to a default.
//!
//! ADL 1.4 reads an object in a container that states no occurrences as `1..1`
//! (ADL 1.4 `master05` §Occurrences), and AOM2 as optional (AOM2 `master04.5`
//! §Occurrences inferencing rules). A template built over archetypes in their
//! published ADL 1.4 form so shows a mandatory node as an optional one, while a CDR
//! holds the converted form, which states them. No specification governs taking the
//! one from the other: our own design.

use openehr_rm::v1_2::paths::RmPath;

use crate::index::ResolvedNode;
use crate::index::WebTemplateIndex;
use crate::index::matching::matches_node;

/// The attribute of an `ELEMENT` its value node hangs at.
const VALUE: &str = "value";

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

    /// Returns whether the template allows one node at `path`, and no more, where the node
    /// above it stands. A path the template does not have allows none.
    ///
    /// It judges each node of the path by itself: where the template tells two nodes of one
    /// id apart by their name and allows each once, it says yes though two may stand there. A
    /// caller that pairs nodes by it compares their names too.
    ///
    /// An `ELEMENT` may be there as its value node alone, whose `aqlPath` ends in the
    /// attribute `value` (Simplified Formats, §Web Template, `aqlPath`).
    #[must_use]
    pub fn allows_one(&self, path: &RmPath) -> bool {
        let at = |node: &ResolvedNode| {
            let own = node.rm_path();
            matches_node(path, own, None)
                || own.segments.split_last().is_some_and(|(last, above)| {
                    let element = RmPath {
                        absolute: own.absolute,
                        segments: above.to_vec(),
                    };
                    last.attribute == VALUE && matches_node(path, &element, None)
                })
        };
        let mut nodes = self.nodes().filter(|node| at(node)).peekable();
        nodes.peek().is_some() && nodes.all(|node| !node.repeats())
    }
}
