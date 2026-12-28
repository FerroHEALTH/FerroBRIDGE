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
//!
//! An analyte or a specimen of a laboratory report, and a medicine of an order,
//! is a part that something identifies, so its id is made of that alone
//! ([`identified`]) and stays when its value or its dose is changed, unless
//! another one is identified alike.

use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::index::paths::FlatId;
use openehr_mapping_core::subject::ENTRY;
use openehr_mapping_core::template::PathError;
use openehr_rm::v1_2::model;

use crate::engine::identity::base32;
use crate::engine::seam::identity::FramedDigest;
use crate::engine::traverse::Binding;
use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::identified;
use crate::engine::traverse::others::is_below;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::element::Table;

/// The class of the parts of an order (openEHR RM EHR, §ACTIVITY).
const ACTIVITY: &str = "ACTIVITY";

/// The openEHR RM class of an event of a history.
const EVENT: &str = "EVENT";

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
    /// Whether it is the analyte or specimen the run starts at, which its own resource is of.
    is_start: bool,
    /// The part this one lies in.
    around: Option<Box<Self>>,
}

impl Part {
    /// Returns what stands in an id for the member of the part the instance
    /// `positions` of `axes` is or lies in, `None` where it is in none.
    fn member(&self, axes: &[FlatId], positions: &[RmPosition]) -> Option<&[u32]> {
        let depth = self.axes.len();
        if axes.get(..depth) != Some(self.axes.as_slice()) {
            return None;
        }
        self.members
            .iter()
            .find(|(member, _)| positions.get(..depth) == Some(member.as_slice()))
            .map(|(_, name)| name.as_slice())
    }

    /// Returns what stands in an id for the instance `positions` of `axes`,
    /// never the place of the part itself.
    ///
    /// The order among equal parts always stands first, so two parts that hold
    /// the same share no id. An instance the part does not hold is led by a `0`,
    /// which no member is numbered.
    fn places(&self, axes: &[FlatId], positions: &[RmPosition]) -> Vec<u32> {
        let depth = self.axes.len();
        let mut places = vec![self.alike];
        if let Some(name) = self.member(axes, positions) {
            places.extend(name);
            places.extend(numbers(positions.get(depth..).unwrap_or_default()));
        } else {
            places.push(0);
            places.extend(places_in(self.around.as_deref(), axes, positions));
        }
        places
    }
}

/// Adds to `rows` the node each of `mappings` reads, in the resource they fill
/// alone and not in one they create.
fn rows_of<'m>(mappings: &'m [Mapping], rows: &mut Vec<&'m FlatId>) {
    for mapping in mappings {
        rows.extend(mapping.openehr().map(|target| target.node().flat_id()));
        rows_of(mapping.followed_by(), rows);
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

impl<'a, T: Table + ?Sized> Run<'a, T> {
    /// Returns the digest of the part the run makes a resource of now.
    pub(super) fn part_digest(&self) -> Option<&str> {
        self.part.as_ref().map(|part| part.digest.as_str())
    }

    /// Whether the run stands in no part but the one it starts at.
    pub(super) fn is_at_start(&self) -> bool {
        self.part.as_ref().is_none_or(|part| part.is_start)
    }

    /// Whether the run makes a resource of one part of an entry that has several.
    pub(super) const fn is_one_of_several(&self) -> bool {
        self.part.is_some()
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
            is_start: false,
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
    ///
    /// # Errors
    ///
    /// [`EngineError::UnreadPart`] for an instance that reads as nothing.
    pub(super) fn part_of(
        &self,
        name: &str,
        node: &ResolvedNode,
        members: &[Vec<RmPosition>],
    ) -> Result<String, EngineError> {
        self.held_by(name, node, members)?
            .ok_or_else(|| EngineError::UnreadPart {
                mapping: String::from(name),
                node: String::from(node.aql_path().as_str()),
            })
    }

    /// Returns the digest [`Self::part_of`] names the instances by, `None` where
    /// one of them reads as nothing.
    fn held_by(
        &self,
        name: &str,
        node: &ResolvedNode,
        members: &[Vec<RmPosition>],
    ) -> Result<Option<String>, EngineError> {
        let Some(composition) = self.composition else {
            return Ok(None);
        };
        let mut digest = FramedDigest::default();
        if let Some(ref around) = self.part {
            digest.frame(around.digest.as_bytes());
        }
        for positions in members {
            let held = self
                .index
                .read(composition, node, positions)
                .map_err(refuse(name, node))?;
            let Some(held) = held else {
                return Ok(None);
            };
            digest.frame(held.to_string().as_bytes());
        }
        Ok(Some(base32(&digest.finish())))
    }

    /// Whether `mappings`, which fill a resource made at `binding`, also read
    /// the entry around the repeating node `axis` they are bound to: through a
    /// slot, or by a row of their own.
    fn climbs(&self, mappings: &[Mapping], binding: &Binding, axis: &FlatId) -> bool {
        let slotted = mappings.iter().any(|mapping| {
            matches!(
                mapping.method(),
                Method::Slot { .. } | Method::SlotContext { .. }
            ) && !Self::below(mapping, binding).is_empty()
        });
        if slotted {
            return true;
        }
        let mut rows = Vec::new();
        rows_of(mappings, &mut rows);
        rows.retain(|row| *row != axis && !is_below(axis, row));
        !rows.is_empty()
            && self
                .index
                .nodes()
                .filter(|node| is_below(node.flat_id(), axis) && model::is_a(node.rm_type(), ENTRY))
                .any(|entry| {
                    rows.iter()
                        .any(|row| *row == entry.flat_id() || is_below(entry.flat_id(), row))
                })
    }

    /// Stands the run in the analyte or specimen its context starts at, the
    /// instance `instance` of the root, so what the run creates below it is
    /// not named by its place.
    ///
    /// The occurrence itself is named by its entry path ([`identified`]), so
    /// its order among those identified alike is not named again.
    ///
    /// # Errors
    ///
    /// [`EngineError::Template`] when the template cannot answer for the root.
    pub(super) fn stand_at_start(&mut self, instance: &[RmPosition]) -> Result<(), EngineError> {
        let Some(node) = self.start_node()? else {
            return Ok(());
        };
        if !node.node_id().is_some_and(identified::is_identified) {
            return Ok(());
        }
        let name = self.program.context().as_str();
        let Some(held) = self.named_at(name, node, instance)? else {
            return Ok(());
        };
        self.part = Some(Part {
            digest: held.digest,
            alike: 1,
            axes: self.root.axes().to_vec(),
            members: vec![(instance.to_vec(), vec![1])],
            is_start: true,
            around: None,
        });
        Ok(())
    }

    /// Returns the template node the run's start archetype is at, `None` for a
    /// context that starts at the composition.
    fn start_node(&self) -> Result<Option<&'a ResolvedNode>, EngineError> {
        let index = self.index;
        self.root
            .node()
            .map(|root| index.node_by_flat_id(root))
            .transpose()
            .map_err(|source| EngineError::Build {
                source: Box::new(source),
            })
    }

    /// Returns what stands in an id for the analyte or specimen at the instance
    /// `positions` of `node`, named among those of the occurrence of the start
    /// archetype the run reads, `None` where there is none.
    ///
    /// Only that occurrence is read, since the FHIR facade maps it with every
    /// other one taken out and `$tofhir` with them in place, and both give one
    /// id.
    fn named_at(
        &self,
        name: &str,
        node: &ResolvedNode,
        positions: &[RmPosition],
    ) -> Result<Option<identified::Name>, EngineError> {
        let Some(composition) = self.composition else {
            return Ok(None);
        };
        let pointer = self
            .index
            .entry_pointer(composition, node, positions)
            .map_err(refuse(name, node))?;
        let Some(pointer) = pointer else {
            return Ok(None);
        };
        if self.identified.get().is_none() {
            let scope = match self.start_node()? {
                Some(start) => {
                    let instance: Vec<RmPosition> = self
                        .root
                        .axes()
                        .iter()
                        .map(|axis| self.pin(axis.as_str()).unwrap_or(RmPosition::first()))
                        .collect();
                    self.index
                        .entry_pointer(composition, start, &instance)
                        .map_err(refuse(name, start))?
                        .unwrap_or_default()
                }
                None => String::new(),
            };
            self.identified
                .get_or_init(|| identified::Names::below(composition.document(), &scope));
        }
        Ok(self
            .identified
            .get()
            .and_then(|names| names.at(&pointer))
            .cloned())
    }

    /// Returns `digest` within the part the run stands in.
    fn within(&self, digest: String) -> String {
        let Some(around) = self.part.as_ref() else {
            return digest;
        };
        let mut framed = FramedDigest::default();
        framed.frame(around.digest.as_bytes());
        framed.frame(digest.as_bytes());
        base32(&framed.finish())
    }

    /// Returns the digest that names the medicine at the instance `positions` of
    /// `node`, with its order among those of the same digest, `None` where that
    /// is no medicine of an order that has several.
    pub(super) fn medicine_at(
        &self,
        name: &str,
        node: &ResolvedNode,
        positions: &[RmPosition],
    ) -> Result<Option<(String, u32)>, EngineError> {
        if node.rm_type() != ACTIVITY {
            return Ok(None);
        }
        let held = self.named_at(name, node, positions)?;
        Ok(held.map(|held| (self.within(held.digest), held.order)))
    }

    /// Returns the part a resource stands for that one of `mappings` makes of
    /// the analyte, the specimen or the event of a report at `binding`, `None`
    /// where it is none of them.
    fn identified_at(
        &self,
        name: &str,
        mappings: &[Mapping],
        binding: &Binding,
    ) -> Result<Option<Part>, EngineError> {
        let node = mappings
            .iter()
            .filter_map(Mapping::openehr)
            .find(|target| {
                target.occurrences() == binding.axes
                    && target
                        .node()
                        .node_id()
                        .is_some_and(identified::is_identified)
            })
            .map(OpenehrTarget::node);
        // The event of a panel is read by the rows below it, so its own axis names it.
        let node = match (node, binding.axes.last()) {
            (Some(node), _) => node,
            (None, Some(axis)) => {
                let node =
                    self.index
                        .node_by_flat_id(axis)
                        .map_err(|source| EngineError::Build {
                            source: Box::new(source),
                        })?;
                if !model::is_a(node.rm_type(), EVENT) {
                    return Ok(None);
                }
                node
            }
            (None, None) => return Ok(None),
        };
        let Some(held) = self.named_at(name, node, &binding.openehr)? else {
            return Ok(None);
        };
        Ok(Some(Part {
            digest: self.within(held.digest),
            alike: held.order,
            axes: binding.axes.clone(),
            members: vec![(binding.openehr.clone(), vec![held.among])],
            is_start: false,
            around: self.part.clone().map(Box::new),
        }))
    }

    /// Returns the digest of what the instance `positions` of `node` holds, with
    /// its order among those before it that hold the same.
    fn held_among(
        &self,
        name: &str,
        node: &ResolvedNode,
        positions: &[RmPosition],
    ) -> Result<(String, u32), EngineError> {
        let digest = self.part_of(name, node, &[positions.to_vec()])?;
        let mut alike = 1u32;
        let Some((last, above)) = positions.split_last() else {
            return Ok((digest, alike));
        };
        for place in 1..last.get() {
            let mut before = above.to_vec();
            before.push(position(name, place)?);
            // A sibling with no value, such as an element of a null flavour, is like none.
            if self.held_by(name, node, &[before])?.as_ref() == Some(&digest) {
                alike = alike.saturating_add(1);
            }
        }
        Ok((digest, alike))
    }

    /// Returns the part a resource stands for whose `mappings` climb from
    /// `binding` to the entry around it, `None` where they do not climb, the
    /// entry has no other part or the run stands in this one already.
    /// An analyte, a specimen or an event of a report is a part however it is mapped
    /// ([`Self::identified_at`]).
    pub(super) fn climbed_from(
        &self,
        name: &str,
        mappings: &[Mapping],
        binding: &Binding,
    ) -> Result<Option<Part>, EngineError> {
        let standing = self.part.as_ref().is_some_and(|part| {
            part.axes == binding.axes && part.member(&binding.axes, &binding.openehr).is_some()
        });
        if !standing && let Some(part) = self.identified_at(name, mappings, binding)? {
            return Ok(Some(part));
        }
        let (Some(composition), Some(axis), Some((last, above))) = (
            self.composition,
            binding
                .axes
                .last()
                .filter(|axis| !standing && self.climbs(mappings, binding, axis)),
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
        let (digest, alike) = match self.medicine_at(name, node, &binding.openehr)? {
            Some(named) => named,
            None => self.held_among(name, node, &binding.openehr)?,
        };
        let mut place = vec![1];
        place.extend(places_in(self.part.as_ref(), &binding.axes, above));
        Ok(Some(Part {
            digest,
            alike,
            axes: binding.axes.clone(),
            members: vec![(binding.openehr.clone(), place)],
            is_start: false,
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
