// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A PROGRAMMED mapping, run through the registered function its
//! `mappingCode` names.
//!
//! The mapping "will not auto-transform between the paths, since the mapping
//! logic is done in the program code"
//! (`docs/specs/fhirconnect/modules/ROOT/pages/types-of-mappings/concept-type/concept-mappings.adoc`,
//! §Programmed mappings), so no data-type cell runs: the function reads the
//! whole FHIR element going in and the values at its ports coming out, and
//! the engine writes what it returns where the binding places it.

use std::borrow::Cow;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use openehr_mapping_core::composition::PositionError;
use openehr_mapping_core::composition::RmPosition;

use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::SkipReason;
use crate::engine::outcome::Warning;
use crate::engine::traverse::functions::Datum;
use crate::engine::traverse::functions::MappingCodeError;
use crate::engine::traverse::functions::Ports;
use crate::model::ast::keyword::Direction;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::port::Port;
use crate::resolve::program::target::FhirTarget;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::Occurrence;
use crate::tree::element::Table;
use crate::tree::read::Match;

use crate::engine::traverse::Binding;
use crate::engine::traverse::Held;
use crate::engine::traverse::Run;
use crate::engine::traverse::Written;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::place::CODED_TEXT;
use crate::engine::traverse::place::TEXT;
use crate::engine::traverse::place::rm_positions;
use crate::engine::traverse::unread;

/// The class of a cluster, which a port reads with all it holds.
const CLUSTER: &str = "CLUSTER";

/// What one element stated for a node several elements share.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shared {
    /// The name of the port.
    port: &'static str,
    /// The instance of each repeating node above it.
    at: Vec<RmPosition>,
    /// The values stated there, in order.
    data: Vec<Datum>,
}

/// The inputs a function that chooses takes, and the loss of each other one it tells of.
type Chosen = (Vec<Occurrence>, Vec<(Occurrence, Loss)>);

/// What a function told of one input going out of openEHR.
struct Told {
    /// The FHIR element, `None` when the function writes nothing.
    element: Option<Value>,
    /// The nodes the function read for it.
    read: BTreeSet<unread::Instance>,
}

impl<T: Table + ?Sized> Run<'_, T> {
    /// Runs the registered function a `mappingCode` names over every
    /// admitted input occurrence.
    pub(super) fn programmed(
        &mut self,
        mapping: &Mapping,
        parent: &Binding,
        inputs: &[Occurrence],
        code: &str,
        ports: &[Port],
    ) -> Result<Vec<Binding>, EngineError> {
        if let Some(taken) = self.admitted(mapping, (code, ports), inputs)? {
            return self.values(mapping, parent, &taken);
        }
        if let Some((taken, aside)) = self.chosen(mapping, code, inputs)? {
            for (input, loss) in aside {
                let mut location = self.locate(mapping, &input);
                if matches!(loss, Loss::OtherWords)
                    && let Some(path) = location.fhir().map(|path| format!("{path}.display"))
                {
                    location = location.with_fhir(path);
                }
                self.warnings.push(Warning::new(loss, location));
            }
            return self.values(mapping, parent, &taken);
        }
        if self.seams.functions().takes_whole_list(code) {
            return self.programmed_list(mapping, parent, inputs, (code, ports));
        }
        if self.direction == Direction::OpenehrToFhir {
            return self.programmed_out(mapping, parent, inputs, (code, ports));
        }
        let bindings = self.bindings(mapping, parent, inputs)?;
        let members = self.seams.functions().reads(code);
        for (input, binding) in inputs.iter().zip(bindings.iter()) {
            let Some(target) = mapping.fhir() else {
                continue;
            };
            let Some(element) = self.fhir_element(mapping, target, input)? else {
                continue;
            };
            let held = held_members(&element, members);
            if members.is_empty() {
                self.arrives(mapping.name(), Some(target), (input, &binding.elements));
            }
            for member in &held {
                self.arrives(mapping.name(), Some(target), (input, &binding.elements));
                self.arrivals.narrow(member);
            }
            let taken = self.among(mapping, target, input, (code, &element))?;
            let wrote = self
                .programmed_in(mapping, code, ports, &taken, binding)
                .map_err(|refused| refused_over(refused, &self.locate(mapping, input)))?;
            if wrote && (members.is_empty() || !held.is_empty()) {
                self.takes(mapping, input, &held);
            }
            self.arrivals.end();
        }
        Ok(bindings)
    }

    /// Returns `element`, the one `input` names, as the function takes it beside
    /// the other entries of its list.
    fn among<'element>(
        &self,
        mapping: &Mapping,
        target: &FhirTarget,
        input: &Occurrence,
        (code, element): (&str, &'element Value),
    ) -> Result<Cow<'element, Value>, EngineError> {
        let above = |indices: &[usize]| indices.split_last().map(|(_, above)| above.to_vec());
        let list = above(input.indices());
        let matches = self.matches_of(mapping.name(), target)?;
        let others: Vec<(&Occurrence, &Value)> = matches
            .iter()
            .filter(|other| {
                let at = other.occurrence();
                at != input && list.is_some() && above(at.indices()) == list
            })
            .filter_map(|other| Some((other.occurrence(), other.value()?)))
            .collect();
        let functions = self.seams.functions();
        let beside: Vec<&Value> = others.iter().map(|&(_, other)| other).collect();
        let taken = functions.among(code, element, &beside).map_err(|source| {
            let refused = refusal(mapping, code, source);
            // The entry that is refused on its own is the one to name.
            let named = core::iter::once((input, element))
                .chain(others.iter().copied())
                .find(|&(_, entry)| functions.among(code, entry, &[]).is_err())
                .map(|(at, _)| self.locate(mapping, at));
            match named {
                Some(at) => refused_over(refused, &at),
                None => refused,
            }
        })?;
        Ok(taken.map_or(Cow::Borrowed(element), Cow::Owned))
    }

    /// Runs the function over every input going out of openEHR and writes the
    /// elements it returns.
    ///
    /// An input the function writes nothing for takes no place, so it neither
    /// leaves a gap in a list nor stands in the way of one before it.
    fn programmed_out(
        &mut self,
        mapping: &Mapping,
        parent: &Binding,
        inputs: &[Occurrence],
        (code, ports): (&str, &[Port]),
    ) -> Result<Vec<Binding>, EngineError> {
        let mut placed = Vec::with_capacity(inputs.len());
        let mut told = Vec::with_capacity(inputs.len());
        for input in inputs {
            let before = self.carried.take();
            let element = self.element_of(mapping, code, ports, input)?;
            let read = self.carried.replace(before);
            // A `followedBy` child runs under the binding of its input, with an element or without.
            if element.is_some() || !mapping.followed_by().is_empty() {
                placed.push(input.clone());
                told.push(Told { element, read });
            } else {
                self.carried.borrow_mut().extend(read);
            }
        }
        let bindings = self.bindings(mapping, parent, &placed)?;
        let Some(target) = mapping.fhir() else {
            return Ok(bindings);
        };
        let mut elements_at: Vec<(&Binding, Vec<Value>, BTreeSet<unread::Instance>)> = Vec::new();
        let joins = self.seams.functions().joins(code);
        for (binding, Told { element, read }) in bindings.iter().zip(told) {
            let Some(element) = element else {
                self.carried.borrow_mut().extend(read);
                continue;
            };
            match elements_at
                .iter_mut()
                .find(|(at, ..)| at.fhir == binding.fhir)
            {
                Some((_, elements, reads)) if joins => {
                    elements.push(element);
                    reads.extend(read);
                }
                // NOTE: TransformingList.adoc: "only the last entry of 0..n is mapped". It is mapped
                // whole, so no code of one entry stands beside the words of another.
                Some((_, elements, reads)) => {
                    *elements = vec![element];
                    *reads = read;
                }
                None => elements_at.push((binding, vec![element], read)),
            }
        }
        for (binding, elements, read) in elements_at {
            self.carried.borrow_mut().extend(read);
            if joins {
                let held = self.fhir_element(mapping, target, &binding.fhir)?;
                let joined = self
                    .seams
                    .functions()
                    .join(code, held.as_ref(), &elements)
                    .map_err(|source| refusal(mapping, code, source))?;
                self.write_at(mapping.name(), target, &binding.fhir, joined)?;
                continue;
            }
            for element in elements {
                self.merge_fhir(mapping, target, binding, element)?;
            }
        }
        Ok(bindings)
    }

    /// Returns the `inputs` a guard lets the row run over, and `None` for a function
    /// that is none.
    ///
    /// Looking at a value carries nothing of it, so what a closed guard holds back is
    /// named as left out.
    fn admitted(
        &self,
        mapping: &Mapping,
        (code, ports): (&str, &[Port]),
        inputs: &[Occurrence],
    ) -> Result<Option<Vec<Occurrence>>, EngineError> {
        let admits = |values: &Ports| {
            let functions = self.seams.functions();
            let admits = functions.admits(code, values);
            admits.map_err(|source| refusal(mapping, code, source))
        };
        if admits(&Ports::new())?.is_none() {
            return Ok(None);
        }
        if self.direction == Direction::FhirToOpenehr {
            return Ok(Some(inputs.to_vec()));
        }
        let mut taken = Vec::with_capacity(inputs.len());
        for input in inputs {
            let before = self.carried.take();
            let values = self.held_at(mapping, ports, input);
            self.carried.replace(before);
            if admits(&values?)? == Some(true) {
                taken.push(input.clone());
            }
        }
        Ok(Some(taken))
    }

    /// Returns the `inputs` a function that chooses among the entries of a list
    /// takes, every one coming out, with the loss of each other one it tells of, and `None`
    /// for any other function.
    fn chosen(
        &self,
        mapping: &Mapping,
        code: &str,
        inputs: &[Occurrence],
    ) -> Result<Option<Chosen>, EngineError> {
        let functions = self.seams.functions();
        if functions.chosen(code, &[], &Value::Null).is_none() {
            return Ok(None);
        }
        let (Direction::FhirToOpenehr, Some(target)) = (self.direction, mapping.fhir()) else {
            return Ok(Some((inputs.to_vec(), Vec::new())));
        };
        let mut entries = Vec::with_capacity(inputs.len());
        let mut held = Vec::with_capacity(inputs.len());
        for input in inputs {
            if let Some(entry) = self.fhir_element(mapping, target, input)? {
                entries.push(entry);
                held.push(input);
            }
        }
        if entries.len() > 1 {
            for entry in &mut entries {
                self.state_type(mapping, entry)?;
                if self.is_kept_by_name(mapping, entry)?
                    && let Value::Object(ref mut held) = *entry
                {
                    held.retain(|name, _| name != "reference");
                }
            }
        }
        let mut otherwise = Vec::new();
        if functions.asks_the_target(code) {
            for (entry, input) in entries.iter_mut().zip(&held) {
                if self.leave_the_name_to_the_target(mapping, entry)? {
                    otherwise.push(((*input).clone(), Loss::OtherWords));
                }
            }
        }
        let Some(places) = functions.chosen(code, &entries, self.document_for(target)) else {
            return Ok(None);
        };
        let (mut taken, mut aside) = (Vec::new(), otherwise);
        for (place, (input, entry)) in held.into_iter().zip(&entries).enumerate() {
            if places.contains(&place) {
                taken.push(input.clone());
            } else if let Some(loss) = functions.aside(code, entry) {
                aside.push((input.clone(), loss));
            }
        }
        Ok(Some((taken, aside)))
    }

    /// Runs a function that takes a whole list: over every entry of `inputs` at
    /// once going in, so each of them arrives in what it writes, and going out
    /// with each entry it returns at an element of its own. One entry alone
    /// converts through the engine's own cell where the function leaves it.
    fn programmed_list(
        &mut self,
        mapping: &Mapping,
        parent: &Binding,
        inputs: &[Occurrence],
        (code, ports): (&str, &[Port]),
    ) -> Result<Vec<Binding>, EngineError> {
        let (Some(target), Some(last)) = (mapping.fhir(), inputs.last()) else {
            return Ok(Vec::new());
        };
        let cell = self.seams.functions().leaves_one_to_the_cell(code)
            && mapping
                .openehr()
                .is_some_and(|target| [CODED_TEXT, TEXT].contains(&target.node().rm_type()));
        if self.direction == Direction::OpenehrToFhir {
            let mut all = Vec::new();
            for input in inputs {
                let produced = self.produced_out(mapping, code, ports, input)?;
                let Some(Value::Array(entries)) = produced else {
                    continue;
                };
                let several = vec![input.clone(); entries.len()];
                let bindings = self.bindings(mapping, parent, &several)?;
                if cell && entries.len() == 1 {
                    self.convert_each(mapping, &several, &bindings)?;
                    all.extend(bindings);
                    continue;
                }
                for (entry, binding) in entries.into_iter().zip(&bindings) {
                    self.merge_fhir(mapping, target, binding, entry)?;
                }
                all.extend(bindings);
            }
            return Ok(all);
        }
        let bindings = self.bindings(mapping, parent, core::slice::from_ref(last))?;
        if cell && inputs.len() == 1 {
            self.convert_each(mapping, inputs, &bindings)?;
            return Ok(bindings);
        }
        let mut entries = Vec::with_capacity(inputs.len());
        for input in inputs {
            entries.extend(self.fhir_element(mapping, target, input)?);
        }
        for binding in &bindings {
            if inputs.len() > 1 {
                self.joins(mapping, inputs, binding);
            }
            let members = self.seams.functions().reads(code);
            for input in inputs {
                if members.is_empty() {
                    self.arrives(mapping.name(), Some(target), (input, &binding.elements));
                }
                for member in members {
                    self.arrives(mapping.name(), Some(target), (input, &binding.elements));
                    self.arrivals.narrow(member);
                }
            }
            if self.gathered_in(mapping, (code, ports), &entries, binding)? {
                for input in inputs {
                    self.takes(mapping, input, members);
                }
            }
            self.arrivals.end();
        }
        Ok(bindings)
    }

    /// Records as read the element at `input` that a function wrote something
    /// of, or its `members` alone when the function reads no other.
    fn takes(&mut self, mapping: &Mapping, input: &Occurrence, members: &[&str]) {
        let location = self.locate(mapping, input);
        let Some(path) = location.fhir().map(String::from) else {
            return;
        };
        if members.is_empty() {
            self.reads.push(location);
            return;
        }
        for member in members {
            self.reads
                .push(location.clone().with_fhir(format!("{path}.{member}")));
        }
    }

    /// Runs the function over one FHIR element, writes each port it returns and
    /// says whether it returned anything.
    pub(super) fn programmed_in(
        &mut self,
        mapping: &Mapping,
        code: &str,
        ports: &[Port],
        element: &Value,
        binding: &Binding,
    ) -> Result<bool, EngineError> {
        if self.seams.functions().writes_subject(code) {
            let offered = self
                .seams
                .functions()
                .to_subject(code, element)
                .map_err(|source| refusal(mapping, code, source))?;
            let any = !offered.is_empty();
            self.subject.extend(offered);
            return Ok(any);
        }
        let produced = self
            .seams
            .functions()
            .to_openehr(code, element)
            .map_err(|source| refusal(mapping, code, source))?;
        let mut wrote = false;
        for (name, data) in produced.ports() {
            let port = ports
                .iter()
                .find(|port| port.name() == name)
                .ok_or_else(|| {
                    refusal(
                        mapping,
                        code,
                        MappingCodeError::UndeclaredPort {
                            code: String::from(code),
                            port: String::from(name),
                        },
                    )
                })?;
            if !port.repeats() && data.len() > 1 {
                return Err(refusal(
                    mapping,
                    code,
                    MappingCodeError::RepeatedPort {
                        code: String::from(code),
                        port: String::from(name),
                        count: data.len(),
                    },
                ));
            }
            self.states_for_all((mapping, code), port, data, &binding.openehr)?;
            for (index, datum) in data.iter().enumerate() {
                let node = admitted(port, datum.class()).ok_or_else(|| {
                    if let Some((_, target)) = port.values().next()
                        && element.as_array().is_some_and(|entries| entries.len() > 1)
                    {
                        return EngineError::SeveralInOne {
                            mapping: String::from(mapping.name()),
                            elements: self.arrivals.paths(&self.arrivals.now()),
                            node: String::from(target.node().aql_path().as_str()),
                        };
                    }
                    refusal(
                        mapping,
                        code,
                        MappingCodeError::UnadmittedClass {
                            code: String::from(code),
                            port: String::from(name),
                            class: String::from(datum.class()),
                        },
                    )
                })?;
                let mut positions = above(&binding.openehr, mapping, port, node);
                if port.repeats() {
                    positions.push(instance(mapping, index)?);
                }
                let written = Written {
                    flat_id: node.node().flat_id().clone(),
                    positions,
                    value: Held::Canonical(datum.value().clone()),
                    from: self.arrivals.now(),
                };
                self.store(mapping.name(), written)?;
                wrote = true;
            }
        }
        Ok(wrote)
    }

    /// Refuses a value for a node above the mapping's own when another element
    /// of the resource stated another one there, or none.
    ///
    /// Such a node holds one value for all of them, so a second value would
    /// take the place of the first, or stand beside it with nothing to say
    /// which element it belongs to. No specification governs this: our own
    /// design.
    fn states_for_all(
        &mut self,
        (mapping, code): (&Mapping, &str),
        port: &Port,
        data: &[Datum],
        bound: &[RmPosition],
    ) -> Result<(), EngineError> {
        let Some((_, node)) = port.values().next() else {
            return Ok(());
        };
        let at = above(bound, mapping, port, node);
        if at.len() == bound.len() {
            return Ok(());
        }
        let stated = Shared {
            port: port.name(),
            at,
            data: data.to_vec(),
        };
        let earlier = self
            .shared
            .iter()
            .find(|held| held.port == stated.port && held.at == stated.at);
        match earlier {
            Some(earlier) if *earlier != stated => Err(refusal(
                mapping,
                code,
                MappingCodeError::Shared {
                    code: String::from(code),
                    port: String::from(port.name()),
                },
            )),
            Some(_) => Ok(()),
            None => {
                self.shared.push(stated);
                Ok(())
            }
        }
    }

    /// Reads the values at the function's ports for one input instance and
    /// returns the FHIR element the function builds of them.
    fn element_of(
        &mut self,
        mapping: &Mapping,
        code: &str,
        ports: &[Port],
        input: &Occurrence,
    ) -> Result<Option<Value>, EngineError> {
        if self.seams.functions().writes_subject(code) {
            // NOTE: RM EHR IM Release 1.1.0 §EHR_STATUS: the subject lives in the EHR_STATUS, which
            // a run over a composition never reads, so the mapping is declared skipped.
            let location = self.locate(mapping, input);
            self.warnings.push(Warning::new(
                Loss::Skipped {
                    mapping: String::from(mapping.name()),
                    reason: SkipReason::EhrStatusSubject,
                },
                location,
            ));
            return Ok(None);
        }
        self.produced_out(mapping, code, ports, input)
    }

    /// Returns what the function makes of the values its ports hold for one
    /// input instance.
    fn produced_out(
        &self,
        mapping: &Mapping,
        code: &str,
        ports: &[Port],
        input: &Occurrence,
    ) -> Result<Option<Value>, EngineError> {
        let values = self.held_at(mapping, ports, input)?;
        self.seams
            .functions()
            .to_fhir(code, &values)
            .map_err(|source| refusal(mapping, code, source))
    }

    /// Returns the values the ports of a function hold for one input instance.
    fn held_at(
        &self,
        mapping: &Mapping,
        ports: &[Port],
        input: &Occurrence,
    ) -> Result<Ports, EngineError> {
        let mut values = Ports::new().of_several(self.is_one_of_several());
        if let Some(anchor) = mapping.openehr() {
            let positions = Self::positions_of(mapping, input, anchor)?;
            for port in ports {
                let mut data = Vec::new();
                for index in 0.. {
                    if !port.repeats() && index > 0 {
                        break;
                    }
                    let mut found = None;
                    for (class, node) in port.values() {
                        let mut at = above(&positions, mapping, port, node);
                        if port.repeats() {
                            at.push(instance(mapping, index)?);
                        }
                        // A node around the mapping's own holds what other mappings carry, so a
                        // function that looks at it takes none of it.
                        let around = stands_in(anchor, node);
                        let value = if around {
                            self.node_seen(mapping.name(), node, &at)?
                        } else {
                            self.node_value(mapping.name(), node, &at)?
                        };
                        if let Some(value) = value {
                            if class == CLUSTER && !around {
                                let read = unread::instance_of(node.node().flat_id(), &at);
                                self.whole.borrow_mut().push(read);
                            }
                            found = Some(Datum::new(class, value));
                            break;
                        }
                    }
                    let Some(datum) = found else {
                        break;
                    };
                    data.push(datum);
                }
                values = values.with_each(port.name(), data);
            }
        }
        Ok(values)
    }

    /// Returns the FHIR element one input occurrence names, `None` when the
    /// document holds none there.
    fn fhir_element(
        &self,
        mapping: &Mapping,
        target: &FhirTarget,
        occurrence: &Occurrence,
    ) -> Result<Option<Value>, EngineError> {
        let matches = self.matches_of(mapping.name(), target)?;
        Ok(matches
            .iter()
            .find(|matched| matched.occurrence() == occurrence)
            .and_then(Match::value)
            .cloned())
    }

    /// Writes a FHIR element a function built at the binding's occurrence,
    /// its members over the members the element already holds.
    ///
    /// Several functions write members of one element (`Timing.repeat` takes
    /// the frequency from one and the duration from another), so a function's
    /// element is merged rather than written over. No specification governs
    /// this: our own design.
    fn merge_fhir(
        &mut self,
        mapping: &Mapping,
        target: &FhirTarget,
        binding: &Binding,
        element: Value,
    ) -> Result<(), EngineError> {
        let held = self.fhir_element(mapping, target, &binding.fhir)?;
        let merged = match (held, element) {
            (Some(Value::Object(mut held)), Value::Object(produced)) => {
                held.extend(produced);
                Value::Object(held)
            }
            (_, element) => element,
        };
        self.write_at(mapping.name(), target, &binding.fhir, merged)
    }
}

/// Returns the value node of `port` that holds a value of `class`.
///
/// An open coded node holds a `DV_TEXT` too (Simplified Formats, §Open
/// Value-Sets), as `text_place` reads it for a cell.
pub(super) fn admitted<'port>(port: &'port Port, class: &str) -> Option<&'port OpenehrTarget> {
    port.value_of(class).or_else(|| {
        port.value_of(CODED_TEXT)
            .filter(|target| class == TEXT && target.node().list_open())
    })
}

/// Whether the node of `anchor` stands below `node`.
fn stands_in(anchor: &OpenehrTarget, node: &OpenehrTarget) -> bool {
    anchor
        .node()
        .flat_id()
        .as_str()
        .strip_prefix(node.node().flat_id().as_str())
        .is_some_and(|below| below.starts_with('/'))
}

/// Returns `bound` as far as the node of `port` stands in it: each axis below a
/// node above the one the mapping binds is dropped, and so is the port's own.
pub(super) fn above(
    bound: &[RmPosition],
    mapping: &Mapping,
    port: &Port,
    node: &OpenehrTarget,
) -> Vec<RmPosition> {
    let own = usize::from(port.repeats());
    let depth = node.occurrences().len().saturating_sub(own);
    let mut positions = bound.to_vec();
    if mapping
        .openehr()
        .is_some_and(|anchor| depth < anchor.occurrences().len())
    {
        positions.truncate(depth);
    }
    positions
}

/// Returns each of `members` that `element` holds, a choice by its name
/// without the type.
fn held_members(element: &Value, members: &[&'static str]) -> Vec<&'static str> {
    let Value::Object(held) = element else {
        return Vec::new();
    };
    let holds = |member: &str| {
        held.keys().any(|key| {
            key.strip_prefix(member).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(|first: char| first.is_ascii_uppercase())
            })
        })
    };
    members
        .iter()
        .copied()
        .filter(|member| holds(member))
        .collect()
}

/// Returns the position of the `index`th instance, counted from zero, of a
/// repeating port's node.
fn instance(mapping: &Mapping, index: usize) -> Result<RmPosition, EngineError> {
    let ordinal = index.checked_add(1).ok_or(EngineError::Position {
        mapping: String::from(mapping.name()),
        source: PositionError::Overflow,
    })?;
    let positions = rm_positions(mapping.name(), &[ordinal])?;
    positions.into_iter().next().ok_or(EngineError::Position {
        mapping: String::from(mapping.name()),
        source: PositionError::Overflow,
    })
}

/// Wraps a function's refusal with the mapping that called it.
pub(super) fn refusal(mapping: &Mapping, code: &str, source: MappingCodeError) -> EngineError {
    EngineError::MappingCode {
        mapping: String::from(mapping.name()),
        code: String::from(code),
        element: None,
        source: Box::new(source),
    }
}

/// Returns `refused` with the element at `location` named in it. An element that
/// is not admitted is what is wrong, so its refusal names no mapping and no function.
fn refused_over(mut refused: EngineError, location: &Location) -> EngineError {
    if let EngineError::MappingCode {
        element: ref mut over,
        ref source,
        ..
    } = refused
    {
        let named = location.fhir().map(|path| {
            location
                .resource()
                .map_or_else(|| path.to_owned(), |held| format!("{path} of {held}"))
        });
        if let (&MappingCodeError::NotAdmitted { reason }, Some(element)) =
            (&**source, named.as_ref())
        {
            return EngineError::NotAdmitted {
                element: element.clone(),
                reason,
            };
        }
        *over = named;
    }
    refused
}
