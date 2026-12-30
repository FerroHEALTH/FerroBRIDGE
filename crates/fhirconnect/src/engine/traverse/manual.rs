// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `manual` entries of a model mapping.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIRconnect engine reads and writes openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use std::collections::BTreeMap;

use fhir_types::codec::Value;
use fhir_types::schema::ValueKind;

use crate::engine::absent::DATA_ABSENT_REASON;
use crate::engine::absent::absent_element;
use crate::engine::condition;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::SkipReason;
use crate::engine::outcome::Warning;
use crate::engine::rm;
use crate::engine::rm::RmValue;
use crate::engine::rm::carried::Carried;
use crate::model::ast::keyword::ConditionOperator;
use crate::model::ast::keyword::Direction;
use crate::resolve::program::manual::Manual;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::target::FhirTarget;
use crate::resolve::program::target::OpenehrTarget;
use crate::resolve::program::target::Target;
use crate::tree::Occurrence;

use crate::tree::element;
use crate::tree::element::Table;
use crate::tree::read::Selected;

use crate::engine::traverse::Binding;
use crate::engine::traverse::Held;
use crate::engine::traverse::Run;
use crate::engine::traverse::Written;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::frame::shared_instances;
use crate::engine::traverse::place::fhir_axes;
use crate::engine::traverse::tail::merge;

impl<T: Table + ?Sized> Run<'_, T> {
    /// Writes one manual entry, merging every path it names into one element.
    pub(super) fn manual(
        &mut self,
        mapping: &Mapping,
        entry: &Manual,
        binding: &Binding,
    ) -> Result<(), EngineError> {
        if let Some(only) = entry.direction()
            && only != self.direction
        {
            let location = self.locate_entry(entry, binding);
            self.warnings.push(Warning::new(
                Loss::Skipped {
                    mapping: format!("{}.{}", mapping.name(), entry.name()),
                    reason: SkipReason::Unidirectional,
                },
                location,
            ));
            return Ok(());
        }
        if !self.manual_admits(mapping, entry, binding)? {
            return Ok(());
        }
        match self.direction {
            Direction::FhirToOpenehr => {
                self.manual_reads(mapping, entry, binding)?;
                // The place the entry is bound to says itself what its condition asked for, such
                // as that a device made a comment, so the element is held without a value.
                if entry.openehr().is_empty() && entry.fhir_condition().is_some() {
                    self.arrivals.keep(None);
                }
                self.manual_openehr(mapping, entry, binding)
            }
            Direction::OpenehrToFhir => self.manual_fhir(mapping, entry, binding),
        }
    }

    /// Returns where a loss of a manual entry happened: its first FHIR path at
    /// the binding's occurrence and its first openEHR path.
    ///
    /// The paths of one entry build one element (`manual.adoc`), so the first
    /// of each side names it.
    fn locate_entry(&self, entry: &Manual, binding: &Binding) -> Location {
        let fhir = entry.fhir().iter().find_map(|path| match *path.target() {
            Target::Fhir(ref target) => Some(target.as_ref()),
            Target::Openehr(_) => None,
        });
        let openehr = entry
            .openehr()
            .iter()
            .find_map(|path| match *path.target() {
                Target::Openehr(ref target) => Some(target.as_ref()),
                Target::Fhir(_) => None,
            });
        self.locate_targets(fhir, &binding.fhir, openehr)
    }

    /// Records as read each FHIR path of a manual entry that writes going into
    /// openEHR, at the binding's occurrence.
    ///
    /// The FHIR paths of an entry name the element the entry stands for
    /// (`types-of-mappings/concept-type/manual.adoc`), so an admitted entry
    /// carries that element. Of a repeating element below the binding it reads
    /// each instance that holds the fixed value, and names the element with no
    /// index where none does. An entry with no FHIR path reads nothing. No
    /// specification defines a read: our own design.
    fn manual_reads(
        &mut self,
        mapping: &Mapping,
        entry: &Manual,
        binding: &Binding,
    ) -> Result<(), EngineError> {
        for path in entry.fhir() {
            let Target::Fhir(ref target) = *path.target() else {
                continue;
            };
            let writer = format!("{}.{}", mapping.name(), entry.name());
            self.arrives(
                &writer,
                Some(target.as_ref()),
                (&binding.fhir, &binding.elements),
            );
            let mut holding = Vec::new();
            if fhir_axes(target).len() > binding.fhir.depth() {
                let fixed = self.manual_text(mapping, entry, path.value())?;
                for matched in self.matches_of(mapping.name(), target)? {
                    if matched
                        .occurrence()
                        .indices()
                        .starts_with(binding.fhir.indices())
                        && let Selected::Value(value) = *matched.selected()
                        && condition::scalar(value).as_deref() == Some(fixed)
                    {
                        holding.push(matched.occurrence().clone());
                    }
                }
            }
            if holding.is_empty() {
                holding.push(binding.fhir.clone());
            }
            for occurrence in holding {
                let mut location = self.locate_targets(Some(target.as_ref()), &occurrence, None);
                if location.resource().is_none()
                    && let Some(reference) = self.reached_by(target.level())
                {
                    location = location.with_reference(reference);
                }
                self.reads.push(location);
            }
        }
        Ok(())
    }

    /// Returns whether the input-side conditions admit a manual entry.
    ///
    /// Either condition is evaluated at the instance the mapping bound, the
    /// rule a mapping's own condition follows (`basics/Conditions.adoc`,
    /// "conditions are always applied on the input data").
    fn manual_admits(
        &self,
        mapping: &Mapping,
        entry: &Manual,
        binding: &Binding,
    ) -> Result<bool, EngineError> {
        let gate = match self.direction {
            Direction::FhirToOpenehr => entry.fhir_condition(),
            Direction::OpenehrToFhir => entry.openehr_condition(),
        };
        let Some(gate) = gate.filter(|gate| condition::runs(gate, self.direction)) else {
            return Ok(true);
        };
        match self.direction {
            Direction::FhirToOpenehr => self.fhir_holds(mapping.name(), gate, binding),
            Direction::OpenehrToFhir => {
                // NOTE: manual.adoc: an entry's fixed FHIR values stand for the code its
                // `openehrCondition` matched, so the element it read is carried when it holds.
                let (holds, read) = self.openehr_condition(mapping.name(), gate, binding)?;
                if holds && gate.operator() == ConditionOperator::NotOf {
                    self.ruled_out.borrow_mut().extend(read);
                } else if holds {
                    self.carried.borrow_mut().extend(read);
                }
                Ok(holds)
            }
        }
    }

    /// Writes the openEHR paths of one manual entry, one value per node.
    ///
    /// "Full FHIR or openEHR elements are created from all given paths"
    /// (`types-of-mappings/concept-type/manual.adoc`): the paths that reach
    /// one data element merge into it, and paths that reach two (the
    /// `current_state` and `careflow_step` below one `ism_transition`) write
    /// two, in the order the entry first names each.
    fn manual_openehr(
        &mut self,
        mapping: &Mapping,
        entry: &Manual,
        binding: &Binding,
    ) -> Result<(), EngineError> {
        let mut elements: Vec<(&OpenehrTarget, serde_json::Map<String, serde_json::Value>)> =
            Vec::new();
        // A fixed number, or a code of `DV_ORDERED.normal_status`, is one attribute of a value other
        // mappings fill, never a value of its own.
        let mut part = false;
        for path in entry.openehr() {
            let Target::Openehr(ref target) = *path.target() else {
                continue;
            };
            let target: &OpenehrTarget = target.as_ref();
            let segments: Vec<&str> = target
                .tail()
                .segments
                .iter()
                .map(|segment| segment.attribute.as_str())
                .collect();
            // NOTE: DV_PROPORTION.adoc leaves `type`, an integer, to a manual; no specification
            // governs the rest: our own design, a tail that ends on neither a string nor an
            // integer refuses, and an empty one writes the node's `value`.
            let written: &[&str] = if segments.is_empty() {
                &["value"]
            } else {
                &segments
            };
            let unsupported = || EngineError::UnsupportedTail {
                mapping: format!("{}.{}", mapping.name(), entry.name()),
                node: String::from(target.node().aql_path().as_str()),
                tail: target.tail().to_string(),
            };
            let text = self.manual_text(mapping, entry, path.value())?;
            let value = match rm::carried::carried(target.value_class(), written) {
                Some((_, Carried::Text)) => {
                    part |= written.first() == Some(&"normal_status");
                    serde_json::Value::String(String::from(text))
                }
                Some((_, Carried::Integer)) => {
                    part = true;
                    let number = text.parse::<i64>().map_err(|_refused| unsupported())?;
                    serde_json::Value::Number(number.into())
                }
                _ => return Err(unsupported()),
            };
            let flat_id = target.node().flat_id();
            let merged = if let Some(at) = elements
                .iter()
                .position(|(seen, _)| seen.node().flat_id() == flat_id)
            {
                elements.get_mut(at).map(|(_, merged)| merged)
            } else {
                elements.push((target, serde_json::Map::new()));
                elements.last_mut().map(|(_, merged)| merged)
            };
            if let Some(merged) = merged {
                merge(merged, target.value_class(), written, value).map_err(|source| {
                    EngineError::TailWrite {
                        mapping: format!("{}.{}", mapping.name(), entry.name()),
                        node: String::from(target.node().aql_path().as_str()),
                        source: Box::new(source),
                    }
                })?;
            }
        }
        for (target, written) in elements {
            let rm_type = target.value_class();
            // A repeating node below the one the mapping bound, such as a comment of its event, takes
            // its first instance.
            let positions = if binding.openehr.len() < target.occurrences().len() {
                self.bound_positions(target, binding)
            } else {
                binding.openehr.clone()
            };
            let mut merged = if part {
                self.held_object(&positions, target.node().flat_id())
                    .map_err(EngineError::rm(mapping, target.node()))?
            } else {
                serde_json::Map::new()
            };
            lay_over(&mut merged, written);
            merged.insert(
                String::from("_type"),
                serde_json::Value::String(String::from(rm_type)),
            );
            // NOTE: a structural node such as an ADDRESS is no data value, so what a manual
            // writes below it (its `name`) is held as its members (`family::name`).
            let structural =
                openehr_rm::v1_2::model::is_a(rm_type, crate::resolve::derive::STRUCTURAL);
            let value = if part || structural {
                Held::Partial(merged)
            } else {
                let read = RmValue::from_canonical(
                    rm_type,
                    target.node().aql_path().as_str(),
                    &serde_json::Value::Object(merged),
                );
                Held::Value(read.map_err(|source| EngineError::Rm {
                    mapping: format!("{}.{}", mapping.name(), entry.name()),
                    node: String::from(target.node().aql_path().as_str()),
                    source: Box::new(source),
                })?)
            };
            let written = Written {
                flat_id: target.node().flat_id().clone(),
                positions,
                value,
                from: self.arrivals.now(),
            };
            self.store(mapping.name(), written)?;
        }
        Ok(())
    }

    /// Writes the FHIR paths of one manual entry into one element.
    fn manual_fhir(
        &mut self,
        mapping: &Mapping,
        entry: &Manual,
        binding: &Binding,
    ) -> Result<(), EngineError> {
        let mut shared: BTreeMap<String, usize> = BTreeMap::new();
        let mut absent: Option<&FhirTarget> = None;
        let mut reason = String::new();
        for path in entry.fhir() {
            let Target::Fhir(ref target) = *path.target() else {
                continue;
            };
            let scoped = self.scoped(Some(target), binding);
            let occurrence = self.entry_occurrence(target, &scoped, &mut shared);
            let element = String::from(target.resolved().leaf());
            let written = String::from(self.manual_text(mapping, entry, path.value())?);
            let leaf = element.rsplit('.').next().unwrap_or(&element);
            if leaf == "url" && written == DATA_ABSENT_REASON {
                absent = Some(target);
            } else if leaf == "valueCode" || leaf == "value[x]" {
                reason.clone_from(&written);
            }
            let value = fixed(target.resolved().location(), written);
            self.write_at(
                &format!("{}.{}", mapping.name(), entry.name()),
                target,
                &occurrence,
                value,
            )?;
        }
        if let Some(url) = absent {
            let location = self.locate_targets(Some(url), &binding.fhir, None);
            let location = match location.fhir() {
                Some(path) => Location::default().with_fhir(absent_element(path)),
                None => location,
            };
            self.warnings
                .push(Warning::new(Loss::Absent { reason }, location));
        }
        Ok(())
    }

    /// Returns the occurrence one path of a manual entry writes at.
    ///
    /// "Full FHIR or openEHR elements are created from all given paths"
    /// (`types-of-mappings/concept-type/manual.adoc`), so every path of one
    /// entry that passes the same repeating element takes the same instance
    /// of it.
    fn entry_occurrence(
        &mut self,
        target: &FhirTarget,
        binding: &Binding,
        shared: &mut BTreeMap<String, usize>,
    ) -> Occurrence {
        let axes = fhir_axes(target);
        let mut indices: Vec<usize> =
            shared_instances(&binding.fhir, &binding.fhir_axes, &axes).to_vec();
        for axis in axes.iter().skip(indices.len()) {
            let index = if let Some(&taken) = shared.get(axis) {
                taken
            } else {
                let taken = self.next_index(target.level(), axis, &indices);
                shared.insert(axis.clone(), taken);
                taken
            };
            indices.push(index);
        }
        Occurrence::new(indices)
    }
}

/// Returns the fixed value `text` as the element at `location` holds one.
///
/// A boolean travels as a JSON boolean (FHIR R4 `json.html`, Primitive Types), and
/// every other value as it is written, which the write refuses where the element
/// admits none.
fn fixed(location: &element::Location, text: String) -> Value {
    match (location, text.as_str()) {
        (element::Location::Primitive(ValueKind::Boolean), "true") => Value::Bool(true),
        (element::Location::Primitive(ValueKind::Boolean), "false") => Value::Bool(false),
        _ => Value::String(text),
    }
}

/// Writes the members of `written` into `held`, going into an object both
/// have, so a fixed attribute leaves the ones beside it as another mapping
/// wrote them.
fn lay_over(
    held: &mut serde_json::Map<String, serde_json::Value>,
    written: serde_json::Map<String, serde_json::Value>,
) {
    for (name, value) in written {
        match (held.get_mut(&name), value) {
            (Some(serde_json::Value::Object(inner)), serde_json::Value::Object(value)) => {
                lay_over(inner, value);
            }
            (_, value) => {
                held.insert(name, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;
    use fhir_types::schema::ValueKind;

    use super::fixed;
    use super::lay_over;
    use crate::tree::element::Location;

    /// `text` as the members of a JSON object.
    fn members(text: &str) -> serde_json::Map<String, serde_json::Value> {
        serde_json::from_str(text).expect("a JSON object")
    }

    #[test]
    fn a_fixed_value_is_a_boolean_where_the_element_is_one() {
        let boolean = Location::Primitive(ValueKind::Boolean);
        assert_eq!(Value::Bool(true), fixed(&boolean, String::from("true")));
        assert_eq!(Value::Bool(false), fixed(&boolean, String::from("false")));
        let text = Location::Primitive(ValueKind::Text);
        assert_eq!(
            Value::String(String::from("true")),
            fixed(&text, String::from("true")),
            "the text of a string stays one"
        );
        assert_eq!(
            Value::String(String::from("yes")),
            fixed(&boolean, String::from("yes")),
            "a value no boolean has is left for the write to refuse"
        );
    }

    #[test]
    fn a_fixed_attribute_leaves_the_ones_beside_it() {
        let mut held = members(r#"{"magnitude":5,"normal_status":{"code_string":"H"}}"#);
        lay_over(
            &mut held,
            members(r#"{"normal_status":{"terminology_id":{"value":"t"}},"magnitude":6}"#),
        );
        assert_eq!(
            members(
                r#"{"magnitude":6,"normal_status":{"code_string":"H","terminology_id":{"value":"t"}}}"#
            ),
            held
        );
    }
}
