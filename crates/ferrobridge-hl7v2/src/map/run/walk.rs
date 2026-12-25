// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The walk over the placed segments, in message order, through the
//! message map.

use std::collections::BTreeSet;
use std::sync::Arc;

use hl7v2_types::model::Max;

use crate::map::maps::{Map, Maps, Origin};
use crate::map::notation::Target;
use crate::map::run::segment::row_ref;
use crate::map::run::text;
use crate::map::run::{Base, Identity, Run, Scope, Visit, placed};
use crate::map::single::SegmentError;
use crate::map::{MapError, Outcome};
use crate::parse::{Item, Location, Segment};

impl<'a> Run<'a> {
    /// Records that the run applied `map`, and counts it as
    /// [`Outcome::Supplemented`] at `at` when it is a supplement the run has
    /// not counted yet.
    ///
    /// No specification governs this: our own design; once per map and
    /// message keeps the count a record of which supplements a message used.
    pub(super) fn applied(&mut self, map: &Map, at: &Location) {
        self.applied.insert(map.id);
        let Origin::Supplement { overrides } = map.origin else {
            return;
        };
        let counted = self.outcomes.iter().any(
            |outcome| matches!(outcome, Outcome::Supplemented { map: id, .. } if *id == map.id),
        );
        if !counted {
            self.outcomes.push(Outcome::Supplemented {
                at: at.clone(),
                map: String::from(map.id),
                overrides,
            });
        }
    }

    /// Returns the scope of the whole segment of `visit`, which stands at `at`.
    fn scope_of(&self, visit: &Visit<'a>, at: &Location) -> Scope<'a> {
        Scope {
            parsed: self.parsed,
            index: visit.index,
            definition: visit.definition,
            chain: Arc::clone(&visit.chain),
            at: at.clone(),
            repetition: None,
            datatype: None,
        }
    }

    /// Maps one placed segment through the message map rows naming it.
    pub(super) fn visit(&mut self, map: &'a Map, visit: &Visit<'a>) -> Result<(), MapError> {
        let at = self.parsed.location(visit.index);
        let Some(rows) = self.rows(map, visit, &at) else {
            self.outcomes.push(Outcome::UnmappedSegment { at });
            return Ok(());
        };
        self.applied(map, &at);
        let scope = self.scope_of(visit, &at);
        let Some(segment) = scope.segment() else {
            return Ok(());
        };
        let mut named = BTreeSet::new();
        let mut ran = false;
        for row in rows {
            let reference = row_ref(map, row);
            if !self.gate(&scope, row, &reference)? {
                continue;
            }
            let Ok(Target::Path { steps, .. }) = &row.target else {
                if let Err(error) = &row.target {
                    self.outcomes.push(Outcome::UnsupportedTarget {
                        at: at.clone(),
                        row: reference,
                        error: error.clone(),
                    });
                }
                continue;
            };
            let Some((head, rest)) = steps.split_first() else {
                continue;
            };
            let target_type = rest
                .last()
                .and_then(|step| step.reference.as_ref())
                .map_or(head.name.as_str(), |reference| reference.resource.as_str());
            let found = match spread_map(self.corpus, segment, target_type) {
                Some(map) => Ok(map),
                None => self.corpus.find("segment", segment.id(), target_type),
            };
            let segment_map = match found {
                Ok(found) => found,
                Err(candidates) => {
                    self.outcomes.push(Outcome::NoSegmentMap {
                        at: at.clone(),
                        resource: String::from(target_type),
                        candidates,
                    });
                    continue;
                }
            };
            let resource = if head.name == "Bundle" {
                0
            } else {
                self.message_resource(&head.name, head.label.clone(), &visit.key)
            };
            let base = Base {
                resource,
                slots: Vec::new(),
            };
            let base = match rest.iter().position(|step| step.reference.is_some()) {
                Some(position) if position.saturating_add(1) == rest.len() => {
                    let referencing = rest.get(..=position).unwrap_or_default();
                    let Some(created) = self.reference(&base, referencing, 0, &at, &reference)
                    else {
                        continue;
                    };
                    created
                }
                Some(_) => {
                    self.outcomes.push(Outcome::UnsupportedShape {
                        at: at.clone(),
                        row: reference,
                    });
                    continue;
                }
                // NOTE: `mapping_guidelines.md` §Message Spreadsheet: a sub-path such as
                // `Observation[2].note` repeats what the segment map's resource-rooted rows
                // already write, so the segment map runs at the resource root.
                None => base,
            };
            ran = true;
            if rest.is_empty() {
                self.placed_in(
                    (visit, segment),
                    (base.resource, head.name.as_str()),
                    &at,
                    &reference,
                );
            }
            self.segment(&scope, segment_map, &base, &mut named)?;
            self.facility_endpoints(&scope, segment_map, &base);
        }
        if ran {
            self.unmapped_fields(&scope, &named);
        }
        Ok(())
    }

    /// Maps the placed segment at `index` through its segment map into one
    /// new resource of `resource_type`, with no message map, and returns the
    /// resource's full url.
    ///
    /// # Errors
    ///
    /// Returns [`SegmentError::Unplaced`] when no placed segment is at
    /// `index`, [`SegmentError::NoSegmentMap`] when the corpus holds no single
    /// segment map from the segment to `resource_type`, and
    /// [`SegmentError::Map`] when a `NOT VALUED ERROR` condition holds.
    pub(in crate::map) fn single(
        &mut self,
        index: usize,
        resource_type: &str,
    ) -> Result<String, SegmentError> {
        let visit = placed(self.parsed)
            .into_iter()
            .find(|visit| visit.index == index)
            .ok_or(SegmentError::Unplaced { index })?;
        let at = self.parsed.location(index);
        let map = self
            .corpus
            .find("segment", &at.segment, resource_type)
            .map_err(|candidates| SegmentError::NoSegmentMap {
                segment: at.segment.to_string(),
                resource: String::from(resource_type),
                candidates,
            })?;
        let resource = self.create(
            resource_type,
            Identity::Message {
                label: None,
                key: visit.key.clone(),
            },
        );
        let scope = Scope {
            parsed: self.parsed,
            index,
            definition: visit.definition,
            chain: Arc::clone(&visit.chain),
            at,
            repetition: None,
            datatype: None,
        };
        if let Some(envelope) = self.resources.first_mut() {
            envelope.omitted = true;
        }
        let base = Base {
            resource,
            slots: Vec::new(),
        };
        let mut named = BTreeSet::new();
        self.segment(&scope, map, &base, &mut named)?;
        self.unmapped_fields(&scope, &named);
        Ok(self
            .resources
            .get(resource)
            .map_or_default(|built| built.full_url.clone()))
    }
}

/// Collects every placed segment in message order.
pub(super) fn collect<'p>(
    items: &'p [Item],
    structure: &str,
    path: &mut Vec<&'static str>,
    key: &mut Vec<usize>,
    chain: &mut Vec<&'p [Item]>,
    top: &'static [hl7v2_types::model::Node],
    visits: &mut Vec<Visit<'p>>,
) {
    chain.insert(0, items);
    for item in items {
        match item {
            Item::Segment(placed) => {
                let mut segment_key = key.clone();
                if repeats(placed.node.cardinality.max) {
                    segment_key.push(placed.occurrence);
                }
                let mut code = String::from(structure);
                for name in path.iter() {
                    code.push('.');
                    code.push_str(name);
                }
                code.push('.');
                code.push_str(placed.node.segment.id);
                let top_follow = if path.is_empty() {
                    preceding(top, placed.node.id, placed.node.segment.id)
                } else {
                    Vec::new()
                };
                visits.push(Visit {
                    index: placed.index,
                    definition: placed.node.segment,
                    code,
                    top_follow,
                    key: segment_key,
                    chain: Arc::from(chain.as_slice()),
                });
            }
            Item::Group(instance) => {
                path.push(instance.group.name);
                let pushed = repeats(instance.group.cardinality.max);
                if pushed {
                    key.push(instance.occurrence);
                }
                collect(&instance.items, structure, path, key, chain, top, visits);
                if pushed {
                    key.pop();
                }
                path.pop();
            }
        }
    }
    chain.remove(0);
}

/// The ids of the top-level segments before the node `id`, back to the
/// previous node of the same segment id.
fn preceding(
    nodes: &'static [hl7v2_types::model::Node],
    id: &str,
    segment: &str,
) -> Vec<&'static str> {
    let Some(position) = nodes.iter().position(
        |node| matches!(node, hl7v2_types::model::Node::Segment(reference) if reference.id == id),
    ) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for node in nodes.get(..position).unwrap_or_default().iter().rev() {
        if let hl7v2_types::model::Node::Segment(reference) = node {
            if reference.segment.id == segment {
                break;
            }
            ids.push(reference.segment.id);
        }
    }
    ids
}

/// Whether a node repeats.
pub(super) const fn repeats(max: Max) -> bool {
    match max {
        Max::Unbounded => true,
        Max::Bounded(bound) => bound > 1,
    }
}

/// The map that spreads an OBX with several values over the components of an
/// Observation, for a segment that has them.
///
/// The guide's message maps have two rows for an OBX, one for a single value
/// and one for several (`OBX-5 LST.count`), and name the map of neither. The
/// lines of a text are one value ([`text::is_lined`]), and `NA` repeats by its
/// own type (`segment-obx-to-observation`).
fn spread_map<'m>(corpus: &'m Maps, segment: &Segment, target_type: &str) -> Option<&'m Map> {
    let kind = segment.text(2).unwrap_or_default();
    let several = segment.id() == "OBX"
        && target_type == "Observation"
        && kind != "NA"
        && !text::is_lined(kind)
        && segment.field(5).is_some_and(|field| {
            field
                .repetitions()
                .iter()
                .filter(|one| one.is_valued())
                .count()
                > 1
        });
    several
        .then(|| corpus.get("segment-obx-component-to-observation"))
        .flatten()
}
