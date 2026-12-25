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

use fhir_types::codec::Value;
use openehr_mapping_core::composition::PositionError;
use openehr_mapping_core::composition::RmPosition;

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
        let bindings = self.bindings(mapping, parent, inputs)?;
        for (input, binding) in inputs.iter().zip(bindings.iter()) {
            match self.direction {
                Direction::FhirToOpenehr => {
                    self.programmed_in(mapping, code, ports, input, binding)?;
                    self.arrivals.end();
                }
                Direction::OpenehrToFhir => {
                    self.programmed_out(mapping, code, ports, input, binding)?;
                }
            }
        }
        Ok(bindings)
    }

    /// Runs the function over one FHIR element and writes each port it
    /// returns.
    fn programmed_in(
        &mut self,
        mapping: &Mapping,
        code: &str,
        ports: &[Port],
        input: &Occurrence,
        binding: &Binding,
    ) -> Result<(), EngineError> {
        let Some(target) = mapping.fhir() else {
            return Ok(());
        };
        let Some(element) = self.fhir_element(mapping, target, input)? else {
            return Ok(());
        };
        if self.seams.functions().writes_subject(code) {
            let offered = self
                .seams
                .functions()
                .to_subject(code, &element)
                .map_err(|source| refusal(mapping, code, source))?;
            self.subject.extend(offered);
            return Ok(());
        }
        let members = self.seams.functions().members(code);
        let at = (input, binding.elements.as_slice());
        if members.is_empty() {
            self.arrives(mapping.name(), mapping.fhir(), at);
        } else {
            self.members_arrive(mapping.name(), target, at, &held_members(&element, members));
        }
        let produced = self
            .seams
            .functions()
            .to_openehr(code, &element)
            .map_err(|source| refusal(mapping, code, source))?;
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
            self.shares(mapping, code, port, data, &binding.openehr)?;
            for (index, datum) in data.iter().enumerate() {
                let node = port.value_of(datum.class()).ok_or_else(|| {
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
                self.store(Written {
                    flat_id: node.node().flat_id().clone(),
                    positions,
                    value: Held::Canonical(datum.value().clone()),
                    from: self.arrivals.now(),
                });
            }
        }
        Ok(())
    }

    /// Refuses a value for a node above the mapping's own when another element
    /// of the resource stated another one there, or none.
    ///
    /// Such a node holds one value for all of them, so a second value would
    /// take the place of the first, or stand beside it with nothing to say
    /// which element it belongs to. No specification governs this: our own
    /// design.
    fn shares(
        &mut self,
        mapping: &Mapping,
        code: &str,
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
    /// merges the FHIR element the function returns into the output.
    fn programmed_out(
        &mut self,
        mapping: &Mapping,
        code: &str,
        ports: &[Port],
        input: &Occurrence,
        binding: &Binding,
    ) -> Result<(), EngineError> {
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
            return Ok(());
        }
        let mut values = Ports::new();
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
                        if let Some(value) = self.node_value(mapping.name(), node, &at)? {
                            if class == CLUSTER {
                                let read = unread::instance_of(node.node().flat_id(), &at);
                                self.whole.push(read);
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
        let produced = self
            .seams
            .functions()
            .to_fhir(code, &values)
            .map_err(|source| refusal(mapping, code, source))?;
        let (Some(element), Some(target)) = (produced, mapping.fhir()) else {
            return Ok(());
        };
        self.merge_fhir(mapping, target, binding, element)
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

/// Returns `bound` as far as the node of `port` stands in it: each axis below a
/// node above the one the mapping binds is dropped, and so is the port's own.
fn above(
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
fn refusal(mapping: &Mapping, code: &str, source: MappingCodeError) -> EngineError {
    EngineError::MappingCode {
        mapping: String::from(mapping.name()),
        code: String::from(code),
        source: Box::new(source),
    }
}
