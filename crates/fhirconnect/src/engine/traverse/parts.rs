// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What names a resource made from one part of an entry that has several, such
//! as one medicine of an order.
//!
//! A part has no name of its own in openEHR but its place in the list, and a
//! new version of the composition may take a part away. An id made of the place
//! would then come to mean another part, so the id is made of what the part
//! holds: it is found while the part is as it was, and never means another. An
//! entry with one part keeps the id it has, since a new version of it is a new
//! version of the same resource. FHIRconnect v1.0.0 is silent on parts
//! (`engine/id-management.adoc`): our own design.

use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::template::PathError;

use crate::engine::identity::base32;
use crate::engine::seam::identity::FramedDigest;
use crate::engine::traverse::Binding;
use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;
use crate::tree::element::Table;

impl<T: Table + ?Sized> Run<'_, T> {
    /// Returns the digest of what the instances `members` of `node` hold.
    pub(super) fn part_of(
        &self,
        name: &str,
        node: &ResolvedNode,
        members: &[Vec<RmPosition>],
    ) -> Result<String, EngineError> {
        let mut digest = FramedDigest::default();
        let Some(composition) = self.composition else {
            return Ok(base32(&digest.finish()));
        };
        for positions in members {
            let held = self
                .index
                .read(composition, node, positions)
                .map_err(refuse(name, node))?;
            digest.frame(held.map_or_default(|value| value.to_string()).as_bytes());
        }
        Ok(base32(&digest.finish()))
    }

    /// Returns the digest of the part a resource stands for whose `mappings`
    /// climb from `binding` to the entry around it, `None` where they do not
    /// climb or the entry has no other part.
    pub(super) fn climbed_from(
        &self,
        name: &str,
        mappings: &[Mapping],
        binding: &Binding,
    ) -> Result<Option<String>, EngineError> {
        let climbs = mappings.iter().any(|mapping| {
            matches!(
                mapping.method(),
                Method::Slot { .. } | Method::SlotContext { .. }
            ) && !Self::below(mapping, binding).is_empty()
        });
        let (Some(composition), Some(axis), Some((last, above))) = (
            self.composition,
            binding.axes.last().filter(|_| climbs),
            binding.openehr.split_last(),
        ) else {
            return Ok(None);
        };
        let node = self
            .index
            .node_by_flat_id(axis)
            .map_err(|source| EngineError::Build {
                source: Box::new(source),
            })?;
        let second = RmPosition::new(2).map_err(|source| EngineError::Position {
            mapping: String::from(name),
            source,
        })?;
        let mut beside = above.to_vec();
        beside.push(second);
        let alone = *last == RmPosition::first()
            && !self
                .index
                .holds(composition, node, &beside)
                .map_err(refuse(name, node))?;
        if alone {
            return Ok(None);
        }
        self.part_of(name, node, core::slice::from_ref(&binding.openehr))
            .map(Some)
    }
}

/// Returns the refusal of the mapping `name` for a `node` the template cannot
/// answer for.
fn refuse<'a>(name: &'a str, node: &'a ResolvedNode) -> impl Fn(PathError) -> EngineError + 'a {
    move |source| EngineError::Template {
        mapping: String::from(name),
        node: String::from(node.aql_path().as_str()),
        source: Box::new(source),
    }
}
