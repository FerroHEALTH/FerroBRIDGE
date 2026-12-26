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
use openehr_mapping_core::index::paths::FlatId;
use openehr_mapping_core::template::PathError;

use crate::engine::identity::base32;
use crate::engine::seam::identity::FramedDigest;
use crate::engine::traverse::Binding;
use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;
use crate::tree::element::Table;

/// One part of an entry that has several, which a run makes resources of.
#[derive(Debug, Clone)]
pub(super) struct Part {
    /// The digest of what the part holds.
    digest: String,
    /// The order of the part among those that hold the same, from 1.
    alike: u32,
    /// The repeating nodes down to the part, outermost first.
    axes: Vec<FlatId>,
    /// The instances of `axes` the part is made of, each with what stands for
    /// it in an id.
    members: Vec<(Vec<RmPosition>, Vec<u32>)>,
    /// The part this one lies in.
    around: Option<Box<Self>>,
}

impl Part {
    /// Returns what stands in an id for the instance `positions` of `axes`,
    /// never the place of the part itself.
    ///
    /// The order among equal parts always stands first, so two parts that hold
    /// the same share no id. An instance the part does not hold is led by a `0`,
    /// which no member is numbered.
    fn places(&self, axes: &[FlatId], positions: &[RmPosition]) -> Vec<u32> {
        let depth = self.axes.len();
        let mut places = vec![self.alike];
        let member = self.members.iter().find(|(member, _)| {
            axes.get(..depth) == Some(self.axes.as_slice())
                && positions.get(..depth) == Some(member.as_slice())
        });
        if let Some((_, name)) = member {
            places.extend(name);
            places.extend(numbers(positions.get(depth..).unwrap_or_default()));
        } else {
            places.push(0);
            places.extend(places_in(self.around.as_deref(), axes, positions));
        }
        places
    }
}

/// Returns what stands in an id for the instance `positions` of `axes` while
/// the run makes a resource of `part`: the positions where there is none.
fn places_in(part: Option<&Part>, axes: &[FlatId], positions: &[RmPosition]) -> Vec<u32> {
    part.map_or_else(
        || numbers(positions).collect(),
        |part| part.places(axes, positions),
    )
}

/// Returns the 1-based numbers of `positions`.
fn numbers(positions: &[RmPosition]) -> impl Iterator<Item = u32> {
    positions.iter().map(|position| position.get())
}

impl<T: Table + ?Sized> Run<'_, T> {
    /// Returns the digest of the part the run makes a resource of now.
    pub(super) fn part_digest(&self) -> Option<&str> {
        self.part.as_ref().map(|part| part.digest.as_str())
    }

    /// Stands the run in the part the instances `members` of `axes` make, the
    /// `alike`th of those with this `digest`.
    pub(super) fn stand_in(
        &mut self,
        (digest, alike): (String, u32),
        axes: &[FlatId],
        members: &[Vec<RmPosition>],
    ) {
        let members = (1u32..)
            .zip(members)
            .map(|(number, positions)| (positions.clone(), vec![number]))
            .collect();
        self.part = Some(Part {
            digest,
            alike,
            axes: axes.to_vec(),
            members,
            around: self.part.take().map(Box::new),
        });
    }

    /// Returns the occurrence that names, in an id, the resource created at
    /// `binding`: its positions, less the place of the part the run stands in.
    ///
    /// That place moves when a part before it is removed, and the part is then
    /// still the same.
    pub(super) fn places(&self, binding: &Binding) -> Vec<u32> {
        places_in(self.part.as_ref(), &binding.axes, &binding.openehr)
    }

    /// Returns the digest of what the instances `members` of `node` hold,
    /// within the part the run stands in.
    pub(super) fn part_of(
        &self,
        name: &str,
        node: &ResolvedNode,
        members: &[Vec<RmPosition>],
    ) -> Result<String, EngineError> {
        let mut digest = FramedDigest::default();
        if let Some(ref around) = self.part {
            digest.frame(around.digest.as_bytes());
        }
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

    /// Returns the part a resource stands for whose `mappings` climb from
    /// `binding` to the entry around it, `None` where they do not climb or the
    /// entry has no other part.
    pub(super) fn climbed_from(
        &self,
        name: &str,
        mappings: &[Mapping],
        binding: &Binding,
    ) -> Result<Option<Part>, EngineError> {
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
        let mut beside = above.to_vec();
        beside.push(position(name, 2)?);
        let alone = *last == RmPosition::first()
            && !self
                .index
                .holds(composition, node, &beside)
                .map_err(refuse(name, node))?;
        if alone {
            return Ok(None);
        }
        let digest = self.part_of(name, node, core::slice::from_ref(&binding.openehr))?;
        let mut alike = 1u32;
        for place in 1..last.get() {
            let mut before = above.to_vec();
            before.push(position(name, place)?);
            if self.part_of(name, node, &[before])? == digest {
                alike = alike.saturating_add(1);
            }
        }
        let mut standing = vec![1];
        standing.extend(places_in(self.part.as_ref(), &binding.axes, above));
        Ok(Some(Part {
            digest,
            alike,
            axes: binding.axes.clone(),
            members: vec![(binding.openehr.clone(), standing)],
            around: self.part.clone().map(Box::new),
        }))
    }
}

/// Returns the 1-based `place` of an instance the mapping `name` reads.
fn position(name: &str, place: u32) -> Result<RmPosition, EngineError> {
    RmPosition::new(place).map_err(|source| EngineError::Position {
        mapping: String::from(name),
        source,
    })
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
