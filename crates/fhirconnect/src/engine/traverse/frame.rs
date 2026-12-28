// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The frames of one run: where a loss is located, which document and pin a
//! target reads and writes, the read and write of a target in that document,
//! and the scope a nested mapping binds in.

use super::{Binding, Frame, Run, openehr_path};
use crate::engine::arrival::{Entered, Reached};
use crate::engine::condition;
use crate::engine::lens::Fallback;
use crate::engine::outcome::Location;
use crate::engine::outcome::Warning;
use crate::engine::shared::At;
use crate::engine::shared::ListPlace;
use crate::engine::shared::Split;
use crate::engine::shared::Stored;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::place::fhir_axes;
use crate::model::ast::keyword::Direction;
use crate::resolve::compile::openehr::occurrences;
use crate::resolve::program::condition::Condition;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::target::FhirTarget;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::Occurrence;
use crate::tree::element::Move;
use crate::tree::element::Table;
use crate::tree::locate::locate;
use crate::tree::read::Match;
use crate::tree::read::read;
use crate::tree::write::write;
use fhir_types::codec::Value;
use openehr_mapping_core::composition::{CanonicalComposition, RmPosition};
use std::collections::BTreeMap;

impl Binding {
    /// Returns the binding of the occurrence `fhir` of the input `read`, or of
    /// this binding's own element when a mapping reads none, that keeps this
    /// binding's openEHR instance, for a mapping with no openEHR node of its own.
    pub(super) fn keeping_openehr(&self, fhir: Occurrence, read: Option<&FhirTarget>) -> Self {
        Self {
            fhir_axes: self.fhir_axes_of(&fhir, read),
            fhir,
            openehr: self.openehr.clone(),
            axes: self.axes.clone(),
            elements: self.elements.clone(),
            lists: self.lists.clone(),
            level: read.map_or(self.level, FhirTarget::level),
        }
    }

    /// Returns the binding a document `level` references deep starts under,
    /// `fhir` the occurrence of `fhir_axes` it holds there.
    pub(super) fn entering(&self, fhir: Occurrence, fhir_axes: Vec<String>, level: usize) -> Self {
        Self {
            fhir,
            fhir_axes,
            level,
            ..self.clone()
        }
    }

    /// Returns the repeating elements the occurrence `fhir` of `read` holds an
    /// instance of, this binding's own when a mapping reads none.
    pub(super) fn fhir_axes_of(&self, fhir: &Occurrence, read: Option<&FhirTarget>) -> Vec<String> {
        if fhir.indices().is_empty() {
            return Vec::new();
        }
        read.map_or_else(|| self.fhir_axes.clone(), fhir_axes)
    }
}

/// Returns the leading instances of `held`, one per element of `held_axes`, that a
/// path through the repeating elements `wanted` shares.
///
/// `$resource` names the resource from anywhere (`basics/Variables.adoc`), so a
/// child may leave the element its parent is at, and only the repeating
/// elements the two share keep the parent's instance.
pub(super) fn shared_instances<'held>(
    held: &'held Occurrence,
    held_axes: &[String],
    wanted: &[String],
) -> &'held [usize] {
    let indices = held.indices();
    let shared = held_axes
        .iter()
        .zip(wanted)
        .take_while(|&(held, wanted)| held == wanted)
        .count();
    indices.get(..shared).unwrap_or(indices)
}

/// Returns the repeating elements `read` steps through and leaves open, up to
/// the first it names an entry of by its position.
fn open_axes(read: &FhirTarget) -> Vec<String> {
    let mut axes = fhir_axes(read);
    let moves = read.resolved().moves();
    if moves.iter().any(|step| matches!(step, Move::Index(_))) {
        let before = moves
            .iter()
            .take_while(|step| !matches!(step, Move::Index(_)))
            .filter(|step| match step {
                Move::Member(field) => field.repeats(),
                Move::Extension { .. } => true,
                _ => false,
            })
            .count();
        axes.truncate(before.saturating_sub(1));
    }
    axes
}

impl<T: Table + ?Sized> Run<'_, T> {
    /// Returns where a loss at `mapping` happened, its FHIR side at
    /// `occurrence`.
    ///
    /// The FHIR occurrence a binding carries is the input occurrence going
    /// into openEHR and the output occurrence coming out to FHIR, so the one
    /// rule locates the element the loss concerns in both directions.
    pub(super) fn locate(&self, mapping: &Mapping, occurrence: &Occurrence) -> Location {
        self.locate_targets(mapping.fhir(), occurrence, mapping.openehr())
    }

    /// Says that what is stored next, until the arrivals end, comes from the
    /// element of `fhir` at the occurrence of `at`, written by `writer` into the
    /// list element `at` names beside it.
    pub(super) fn arrives(
        &mut self,
        writer: &str,
        fhir: Option<&FhirTarget>,
        (occurrence, elements): (&Occurrence, &[RmPosition]),
    ) {
        let location = self.locate_targets(fhir, occurrence, None);
        let level = fhir.map_or(self.references.len(), FhirTarget::level);
        let reference = self.reached_by(level);
        self.arrivals
            .begin(writer, (occurrence, elements), reference, location);
    }

    /// Returns the element of `mapping` at `occurrence`: the reference its
    /// resource was reached through, and its path.
    fn at(&self, mapping: &Mapping, occurrence: &Occurrence) -> At {
        let location = self.locate_targets(mapping.fhir(), occurrence, None);
        let level = mapping
            .fhir()
            .map_or(self.references.len(), FhirTarget::level);
        (
            self.reached_by(level),
            location.fhir().map_or_default(String::from),
        )
    }

    /// Says that `mapping` writes each of `inputs`, entries of one list, into
    /// the one place `bindings` name.
    pub(super) fn shares(
        &mut self,
        mapping: &Mapping,
        inputs: &[Occurrence],
        bindings: &[Binding],
    ) {
        let Some(binding) = bindings.first() else {
            return;
        };
        let entries = inputs
            .iter()
            .map(|input| (input.clone(), self.at(mapping, input)))
            .collect();
        self.arrivals
            .share(mapping.name(), entries, place(mapping, binding));
    }

    /// Says that `mapping` makes one value of `inputs` at `binding`.
    pub(super) fn joins(&mut self, mapping: &Mapping, inputs: &[Occurrence], binding: &Binding) {
        let paths = inputs.iter().map(|input| self.at(mapping, input)).collect();
        self.arrivals.join(paths, place(mapping, binding));
    }

    /// Takes out each value of one entry of a list that would stand beside a
    /// value of another, wherever the two stand.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SeveralInOne`] when a value of one entry stands
    /// beside a value made of several, or beside a repeating node of another.
    pub(super) fn settle(&mut self) -> Result<(), EngineError> {
        let mut stored = Vec::with_capacity(self.written.len());
        for written in &self.written {
            let axes = if self.arrivals.is_shared(&written.from) {
                self.index
                    .node_by_flat_id(&written.flat_id)
                    .and_then(|node| occurrences(self.index, node))
                    .map_err(|source| EngineError::Build {
                        source: Box::new(source),
                    })?
            } else {
                Vec::new()
            };
            stored.push(Stored {
                positions: &written.positions,
                axes,
                from: &written.from,
            });
        }
        let same = |one: usize, other: usize| {
            self.written
                .get(one)
                .zip(self.written.get(other))
                .is_some_and(|(one, other)| {
                    one.flat_id == other.flat_id && one.value == other.value
                })
        };
        let gone = self.arrivals.settle(&stored, &same).map_err(several)?;
        let mut index = 0_usize;
        self.written.retain(|_| {
            let stays = !gone.contains(&index);
            index = index.saturating_add(1);
            stays
        });
        Ok(())
    }

    /// Refuses a run in which one entry of a list lost a value to another.
    ///
    /// A party is the record of a person, so its run refuses such a list.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::SeveralInOne`] naming the entries.
    pub(super) fn whole_entries(&self) -> Result<(), EngineError> {
        self.arrivals
            .lost_entry()
            .map_or(Ok(()), |split| Err(several(split)))
    }

    /// Returns the reference the resource of `level` was reached through,
    /// `None` for the run's own.
    pub(super) fn reached_by(&self, level: usize) -> Option<String> {
        level
            .checked_sub(1)
            .and_then(|outer| self.references.get(outer))
            .cloned()
    }

    /// Returns where in `built` each resource stands that the run reached
    /// through a reference and wrote into a node of its own.
    pub(super) fn reached(
        &self,
        built: &CanonicalComposition,
    ) -> Result<Vec<Reached>, EngineError> {
        let refuse = |source| EngineError::Build {
            source: Box::new(source),
        };
        let mut found = Vec::with_capacity(self.entered.len());
        for entered in &self.entered {
            let shared = self.entered.iter().any(|other| {
                other.reference != entered.reference
                    && other.node == entered.node
                    && other.positions == entered.positions
            });
            if shared || self.root_writes_in(entered) {
                continue;
            }
            let Some(positions) = self.built_positions(entered) else {
                continue;
            };
            let node = self.index.node_by_flat_id(&entered.node).map_err(refuse)?;
            // NOTE: a resource none of whose elements was written legitimately has no node.
            let pointer = self
                .index
                .entry_pointer(built, node, &positions)
                .map_err(refuse)?;
            if let Some(pointer) = pointer {
                found.push(Reached::new(entered.reference.clone(), pointer));
            }
        }
        Ok(found)
    }

    /// Returns the positions of the node instance `entered` names in the built
    /// composition, `None` when no value was written in it.
    ///
    /// An instance nothing was written in, such as one whose resource the record
    /// has no place for, is not built, so every later one stands a place earlier
    /// than it was written at.
    fn built_positions(&self, entered: &Entered) -> Option<Vec<RmPosition>> {
        let holds = |positions: &[RmPosition]| {
            self.written.iter().any(|written| {
                written.flat_id.lies_in(&entered.node) && written.positions.starts_with(positions)
            })
        };
        let mut positions = entered.positions.clone();
        if !holds(&positions) {
            return None;
        }
        let Some((last, above)) = entered.positions.split_last() else {
            return Some(positions);
        };
        let mut earlier: u32 = 0;
        for place in 1..last.get() {
            let mut at = above.to_vec();
            at.push(RmPosition::new(place).ok()?);
            if holds(&at) {
                earlier = earlier.saturating_add(1);
            }
        }
        *positions.last_mut()? = RmPosition::new(earlier.saturating_add(1)).ok()?;
        Some(positions)
    }

    /// Whether a value of the resource the run maps stands in the node instance
    /// `entered` names.
    fn root_writes_in(&self, entered: &Entered) -> bool {
        self.written.iter().any(|written| {
            written.flat_id.lies_in(&entered.node)
                && written.positions.starts_with(&entered.positions)
                && written.from.iter().any(|at| self.arrivals.of_the_root(*at))
        })
    }

    /// Warns of each one-way row a cell took for `mapping` at `occurrence`.
    pub(super) fn warn_fallbacks(
        &mut self,
        mapping: &Mapping,
        occurrence: &Occurrence,
        fallbacks: &[Fallback],
    ) {
        for taken in fallbacks {
            self.warnings
                .push(Warning::fallback(taken, self.locate(mapping, occurrence)));
        }
    }

    /// Returns the location of a FHIR and an openEHR target, either absent.
    pub(super) fn locate_targets(
        &self,
        fhir: Option<&FhirTarget>,
        occurrence: &Occurrence,
        openehr: Option<&OpenehrTarget>,
    ) -> Location {
        let mut location = Location::default();
        if let Some(target) = fhir {
            let document = self.document_for(target);
            location = location.with_fhir(locate(document, target.resolved(), occurrence));
            if let Some(reference) = reference_of(document) {
                location = location.with_resource(reference);
            }
        }
        if let Some(target) = openehr {
            location = location.with_openehr(openehr_path(target));
        }
        location
    }

    /// Returns the FHIR document `target` is rooted in: the current one, or
    /// the one an enclosing `reference` mapping left.
    pub(super) fn document_for(&self, target: &FhirTarget) -> &Value {
        self.frames
            .get(target.level())
            .map_or(&self.fhir, |frame| &frame.document)
    }

    /// Returns every match of `target` in the document it is rooted in, a
    /// refusal naming `mapping`, the mapping or model that reads it.
    pub(super) fn matches_of(
        &self,
        mapping: &str,
        target: &FhirTarget,
    ) -> Result<Vec<Match<'_>>, EngineError> {
        read(self.table, self.document_for(target), target.expression()).map_err(|source| {
            EngineError::Read {
                mapping: String::from(mapping),
                expression: String::from(target.expression().as_str()),
                source: Box::new(source),
            }
        })
    }

    /// Writes `value` at `occurrence` of `target` in the document it is
    /// rooted in, a refusal naming `mapping`, the mapping that writes it.
    pub(super) fn write_at(
        &mut self,
        mapping: &str,
        target: &FhirTarget,
        occurrence: &Occurrence,
        value: Value,
    ) -> Result<(), EngineError> {
        let table = self.table;
        write(
            table,
            self.document_for_mut(target),
            target.expression(),
            occurrence,
            value,
        )
        .map_err(|source| EngineError::Write {
            mapping: String::from(mapping),
            element: String::from(target.resolved().leaf()),
            source: Box::new(source),
        })
    }

    /// Returns the inputs a `fhirCondition` on another element admits, `None`
    /// when it admits none, or does not hold for a mapping whose input is not
    /// there.
    ///
    /// The condition is evaluated once per input, as an `openehrCondition` is,
    /// so one that shares a repeating element with the input answers for the
    /// input's own instance and any other answers the same for all of them.
    pub(super) fn gated(
        &self,
        mapping: &Mapping,
        gate: &Condition,
        parent: &Binding,
        inputs: Vec<Occurrence>,
    ) -> Result<Option<Vec<Occurrence>>, EngineError> {
        if inputs.is_empty() {
            let holds = self.fhir_holds(mapping.name(), gate, parent)?;
            return Ok(holds.then_some(inputs));
        }
        let mut admitted = Vec::with_capacity(inputs.len());
        for input in inputs {
            let binding = parent.keeping_openehr(input.clone(), mapping.fhir());
            if self.fhir_holds(mapping.name(), gate, &binding)? {
                admitted.push(input);
            }
        }
        Ok((!admitted.is_empty()).then_some(admitted))
    }

    /// Whether the `fhirCondition` `gate` admits what `binding` holds.
    ///
    /// "Conditions are always applied on the input data"
    /// (`basics/Conditions.adoc`), so of a repeating element the binding holds
    /// an instance of, the condition reads that instance alone, as an
    /// `openehrCondition` does. An element the binding does not lie under is
    /// read whole, "handled as simple true/false".
    pub(super) fn fhir_holds(
        &self,
        name: &str,
        gate: &Condition,
        binding: &Binding,
    ) -> Result<bool, EngineError> {
        condition::admits_at(self.table, self.condition_document(gate), gate, &|read| {
            self.held_occurrence(read, binding)
        })
        .map_err(|source| EngineError::Condition {
            mapping: String::from(name),
            source: Box::new(source),
        })
    }

    /// Returns the instance of each repeating element of `read` that `binding`
    /// or a split fixes, as far as the two share them.
    ///
    /// A path that names an entry by its position (`dosageInstruction[1]`)
    /// fixes that list itself, so no instance held of it applies.
    pub(super) fn held_occurrence(&self, read: &FhirTarget, binding: &Binding) -> Occurrence {
        let nowhere = Occurrence::default();
        let (held, held_axes) = if read.level() == binding.level {
            (&binding.fhir, binding.fhir_axes.as_slice())
        } else if let Some(frame) = self.frames.get(read.level()) {
            (&frame.occurrence, frame.axes.as_slice())
        } else {
            (&nowhere, [].as_slice())
        };
        let pinned = self.pin_for(read);
        if held_axes.is_empty() && pinned.is_none() {
            return Occurrence::default();
        }
        let axes = open_axes(read);
        let shared = shared_instances(held, held_axes, &axes);
        match pinned {
            Some((pinned, pin)) if pinned.len() > shared.len() && axes.starts_with(pinned) => {
                pin.clone()
            }
            _ => Occurrence::new(shared.to_vec()),
        }
    }

    /// Returns the FHIR document a condition's `targetRoot` is rooted in.
    pub(super) fn condition_document(&self, gate: &Condition) -> &Value {
        match *gate.target() {
            crate::resolve::program::target::Target::Fhir(ref target) => self.document_for(target),
            crate::resolve::program::target::Target::Openehr(_) => &self.fhir,
        }
    }

    /// Returns the FHIR document `target` is rooted in, to write.
    pub(super) fn document_for_mut(&mut self, target: &FhirTarget) -> &mut Value {
        match self.frames.get_mut(target.level()) {
            Some(frame) => &mut frame.document,
            None => &mut self.fhir,
        }
    }

    /// Returns the split pin of the document `target` is rooted in.
    pub(super) fn pin_for(&self, target: &FhirTarget) -> Option<&(Vec<String>, Occurrence)> {
        self.frames
            .get(target.level())
            .map_or(self.fhir_pin.as_ref(), |frame| frame.pin.as_ref())
    }

    /// Returns the split pin of the document of `level`, to set.
    pub(super) fn pin_at(&mut self, level: usize) -> &mut Option<(Vec<String>, Occurrence)> {
        match self.frames.get_mut(level) {
            Some(frame) => &mut frame.pin,
            None => &mut self.fhir_pin,
        }
    }

    /// Returns the instance counters of the document of `level`.
    pub(super) fn counters_at(&mut self, level: usize) -> &mut BTreeMap<(String, String), usize> {
        match self.frames.get_mut(level) {
            Some(frame) => &mut frame.counters,
            None => &mut self.counters,
        }
    }

    /// Returns the binding a mapping whose FHIR side is `target` runs under.
    ///
    /// A parent at the target's level binds it. A target a `^` run bound in
    /// an enclosing document lies under the occurrence that document's
    /// reference was entered at, whatever the parent inside the reference
    /// bound.
    pub(super) fn scoped(&self, target: Option<&FhirTarget>, parent: &Binding) -> Binding {
        let Some(target) = target.filter(|target| target.level() != parent.level) else {
            return parent.clone();
        };
        self.frames.get(target.level()).map_or_else(
            || parent.clone(),
            |frame| parent.entering(frame.occurrence.clone(), frame.axes.clone(), target.level()),
        )
    }

    /// Enters a document of its own for a `reference` mapping, keeping the
    /// current one as a frame, and returns the level of the entered one.
    ///
    /// Going into openEHR the FHIR side is the input, so the frame keeps the
    /// split pin and the counters stay with the openEHR output; coming out
    /// the FHIR side is the output, so the frame keeps the instance counters
    /// of the document left.
    pub(super) fn enter_frame(&mut self, document: Value, binding: &Binding) -> usize {
        // NOTE: no specification governs this: our own design, the document a
        // `^` run climbs back into is kept whole beside the occurrence it left.
        let document = core::mem::replace(&mut self.fhir, document);
        let (pin, counters) = match self.direction {
            Direction::FhirToOpenehr => (self.fhir_pin.take(), BTreeMap::new()),
            Direction::OpenehrToFhir => (None, core::mem::take(&mut self.counters)),
        };
        self.frames.push(Frame {
            document,
            occurrence: binding.fhir.clone(),
            axes: binding.fhir_axes.clone(),
            pin,
            counters,
        });
        self.frames.len()
    }

    /// Leaves the document [`Self::enter_frame`] entered, and returns it.
    #[expect(
        clippy::expect_used,
        reason = "every caller pairs this with the enter_frame it made in the same function, \
                  so a frame is always there to leave"
    )]
    pub(super) fn leave_frame(&mut self) -> Value {
        let frame = self
            .frames
            .pop()
            .expect("a reference should leave the frame it entered");
        match self.direction {
            Direction::FhirToOpenehr => self.fhir_pin = frame.pin,
            Direction::OpenehrToFhir => self.counters = frame.counters,
        }
        core::mem::replace(&mut self.fhir, frame.document)
    }
}

/// Returns the refusal of the entries `split` names.
fn several(split: Split) -> EngineError {
    EngineError::SeveralInOne {
        mapping: split.mapping,
        elements: split.elements,
        node: split.node,
    }
}

/// Returns the place `mapping` writes into under `binding`.
fn place(mapping: &Mapping, binding: &Binding) -> ListPlace {
    ListPlace {
        node: mapping
            .openehr()
            .map(|target| String::from(target.node().aql_path().as_str())),
        positions: binding.openehr.clone(),
    }
}

/// Returns the relative literal reference of the resource `document` is, as
/// `Type/id` (<https://hl7.org/fhir/R4/references.html>), `None` when it
/// carries no `resourceType` or no `id`.
fn reference_of(document: &Value) -> Option<String> {
    let kind = document.get("resourceType").and_then(Value::as_str)?;
    let id = document.get("id").and_then(Value::as_str)?;
    Some(format!("{kind}/{id}"))
}

#[cfg(test)]
mod tests {
    use super::shared_instances;
    use crate::tree::Occurrence;

    /// Names the repeating elements of a path.
    fn axes(names: &[&str]) -> Vec<String> {
        names.iter().copied().map(String::from).collect()
    }

    #[test]
    fn a_path_below_the_element_held_keeps_every_instance() {
        let held = Occurrence::new(vec![2, 1]);
        let content = axes(&["Bundle.entry", "Bundle.entry.link"]);
        let below = axes(&["Bundle.entry", "Bundle.entry.link", "Bundle.entry.link.id"]);
        assert_eq!([2, 1], shared_instances(&held, &content, &below));
    }

    #[test]
    fn a_path_that_leaves_the_element_held_keeps_what_the_two_share() {
        // basics/Variables.adoc: `$resource` names the resource from anywhere.
        let held = Occurrence::new(vec![2, 1]);
        let link = axes(&["Bundle.entry", "Bundle.entry.link"]);
        let search = axes(&["Bundle.entry", "Bundle.entry.request"]);
        assert_eq!([2], shared_instances(&held, &link, &search));
        let none: [usize; 0] = [];
        assert_eq!(
            none,
            shared_instances(&held, &link, &axes(&["Bundle.link"]))
        );
        assert_eq!(none, shared_instances(&held, &link, &[]));
    }
}
