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
use crate::tree::Occurrence;
use crate::tree::element::Table;
use crate::tree::read::Match;

use crate::engine::traverse::Binding;
use crate::engine::traverse::Held;
use crate::engine::traverse::Run;
use crate::engine::traverse::Written;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::place::rm_positions;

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
        if self.seams.functions().takes_whole_list(code) {
            return match self.direction {
                Direction::FhirToOpenehr => {
                    self.programmed_list(mapping, parent, inputs, (code, ports))
                }
                Direction::OpenehrToFhir => {
                    self.programmed_list_out(mapping, parent, inputs, (code, ports))
                }
            };
        }
        let bindings = self.bindings(mapping, parent, inputs)?;
        for (input, binding) in inputs.iter().zip(bindings.iter()) {
            match self.direction {
                Direction::FhirToOpenehr => {
                    self.arrives(mapping.name(), mapping.fhir(), (input, &binding.elements));
                    if let Some(target) = mapping.fhir()
                        && let Some(element) = self.fhir_element(mapping, target, input)?
                    {
                        self.programmed_in(mapping, code, ports, &element, binding)?;
                    }
                    self.arrivals.end();
                }
                Direction::OpenehrToFhir => {
                    self.programmed_out(mapping, code, ports, input, binding)?;
                }
            }
        }
        Ok(bindings)
    }

    /// Runs a function that takes a whole list over every entry of `inputs` at
    /// once, so each of them arrives in what it writes.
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
        let bindings = self.bindings(mapping, parent, core::slice::from_ref(last))?;
        let mut entries = Vec::with_capacity(inputs.len());
        for input in inputs {
            entries.extend(self.fhir_element(mapping, target, input)?);
        }
        for binding in &bindings {
            for input in inputs {
                self.arrives(mapping.name(), Some(target), (input, &binding.elements));
            }
            let entries = Value::Array(entries.clone());
            self.programmed_in(mapping, code, ports, &entries, binding)?;
            self.arrivals.end();
        }
        Ok(bindings)
    }

    /// Runs a function that writes a whole list over the values at its ports,
    /// and writes each entry it returns at an element of its own.
    fn programmed_list_out(
        &mut self,
        mapping: &Mapping,
        parent: &Binding,
        inputs: &[Occurrence],
        (code, ports): (&str, &[Port]),
    ) -> Result<Vec<Binding>, EngineError> {
        let mut all = Vec::new();
        for input in inputs {
            let values = self.port_values(mapping, ports, input)?;
            let produced = self
                .seams
                .functions()
                .to_fhir(code, &values)
                .map_err(|source| refusal(mapping, code, source))?;
            let (Some(Value::Array(entries)), Some(target)) = (produced, mapping.fhir()) else {
                continue;
            };
            let bindings = self.bindings(mapping, parent, &vec![input.clone(); entries.len()])?;
            for (entry, binding) in entries.into_iter().zip(&bindings) {
                self.merge_fhir(mapping, target, binding, entry)?;
            }
            all.extend(bindings);
        }
        Ok(all)
    }

    /// Runs the function over one FHIR element and writes each port it
    /// returns.
    fn programmed_in(
        &mut self,
        mapping: &Mapping,
        code: &str,
        ports: &[Port],
        element: &Value,
        binding: &Binding,
    ) -> Result<(), EngineError> {
        if self.seams.functions().writes_subject(code) {
            let offered = self
                .seams
                .functions()
                .to_subject(code, element)
                .map_err(|source| refusal(mapping, code, source))?;
            self.subject.extend(offered);
            return Ok(());
        }
        let produced = self
            .seams
            .functions()
            .to_openehr(code, element)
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
                let mut positions = binding.openehr.clone();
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
            }
        }
        Ok(())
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
        let values = self.port_values(mapping, ports, input)?;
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

    /// Returns the values the node of each port holds for one input instance.
    fn port_values(
        &self,
        mapping: &Mapping,
        ports: &[Port],
        input: &Occurrence,
    ) -> Result<Ports, EngineError> {
        let mut values = Ports::new();
        if let Some(anchor) = mapping.openehr() {
            let positions = Self::positions_of(mapping, input, anchor)?;
            for port in ports {
                let mut data = Vec::new();
                for index in 0.. {
                    let mut at = positions.clone();
                    if port.repeats() {
                        at.push(instance(mapping, index)?);
                    } else if index > 0 {
                        break;
                    }
                    let mut found = None;
                    for (class, node) in port.values() {
                        if let Some(value) = self.node_value(mapping.name(), node, &at)? {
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
