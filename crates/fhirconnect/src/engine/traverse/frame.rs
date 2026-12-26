// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The frames of one run: where a loss is located, which document and pin a
//! target reads and writes, the read and write of a target in that document,
//! and the scope a nested mapping binds in.

use super::{Binding, Frame, Run, openehr_path};
use crate::engine::arrival::{Entered, Reached};
use crate::engine::lens::Fallback;
use crate::engine::outcome::Location;
use crate::engine::outcome::Warning;
use crate::engine::shared::At;
use crate::engine::shared::Place;
use crate::engine::shared::Split;
use crate::engine::shared::Stored;
use crate::engine::traverse::error::EngineError;
use crate::model::ast::keyword::Direction;
use crate::resolve::compile::openehr::occurrences;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::target::FhirTarget;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::Occurrence;
use crate::tree::element::Table;
use crate::tree::locate::locate;
use crate::tree::read::Match;
use crate::tree::read::read;
use crate::tree::write::write;
use fhir_types::codec::Value;
use openehr_mapping_core::composition::{CanonicalComposition, RmPosition};
use std::collections::BTreeMap;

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
    /// A party has no outcome that names what it lost, so its run refuses.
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
    fn reached_by(&self, level: usize) -> Option<String> {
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
            let node = self.index.node_by_flat_id(&entered.node).map_err(refuse)?;
            // NOTE: a resource none of whose elements was written legitimately has no node.
            let pointer = self
                .index
                .entry_pointer(built, node, &entered.positions)
                .map_err(refuse)?;
            if let Some(pointer) = pointer {
                found.push(Reached::new(entered.reference.clone(), pointer));
            }
        }
        Ok(found)
    }

    /// Whether a value of the resource the run maps stands in the node instance
    /// `entered` names.
    fn root_writes_in(&self, entered: &Entered) -> bool {
        self.written.iter().any(|written| {
            let below = written
                .flat_id
                .as_str()
                .strip_prefix(entered.node.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
            below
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

    /// Returns the FHIR document a condition's `targetRoot` is rooted in.
    pub(super) fn condition_document(
        &self,
        gate: &crate::resolve::program::condition::Condition,
    ) -> &Value {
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
            |frame| parent.keeping_openehr(frame.occurrence.clone(), target.level()),
        )
    }

    /// Enters a document of its own for a `reference` mapping, keeping the
    /// current one as a frame, and returns the level of the entered one.
    ///
    /// Going into openEHR the FHIR side is the input, so the frame keeps the
    /// split pin and the counters stay with the openEHR output; coming out
    /// the FHIR side is the output, so the frame keeps the instance counters
    /// of the document left.
    pub(super) fn enter_frame(&mut self, document: Value, occurrence: Occurrence) -> usize {
        // NOTE: no specification governs this: our own design, the document a
        // `^` run climbs back into is kept whole beside the occurrence it left.
        let document = core::mem::replace(&mut self.fhir, document);
        let (pin, counters) = match self.direction {
            Direction::FhirToOpenehr => (self.fhir_pin.take(), BTreeMap::new()),
            Direction::OpenehrToFhir => (None, core::mem::take(&mut self.counters)),
        };
        self.frames.push(Frame {
            document,
            occurrence,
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
fn place(mapping: &Mapping, binding: &Binding) -> Place {
    Place {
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
