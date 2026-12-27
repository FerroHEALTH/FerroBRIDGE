// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The flag of a result that the record holds several values of.
//!
//! An R4 `Observation` gives one value and its `interpretation` is of that one
//! (<https://hl7.org/fhir/R4/observation.html>). A record may hold several values
//! and one flag beside them, which says of none that it is the one it flags. The
//! last value is given out (`recurrence/TransformingList.adoc`), so the flag of a
//! high 5.2 would stand beside a normal 7. It is left unread, which the answer
//! names. No specification governs this: our own design.

use crate::engine::traverse::Binding;
use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;
use crate::model::ast::keyword::Direction;
use crate::resolve::program::mapping::Mapping;
use crate::tree::Occurrence;
use crate::tree::element::Table;

/// The value of a result, and of a component of one.
const VALUES: [&str; 2] = ["Observation.value", "Observation.component.value"];

/// The flag of a result, and of a component of one.
const FLAGS: [&str; 2] = [
    "Observation.interpretation",
    "Observation.component.interpretation",
];

impl<T: Table + ?Sized> Run<'_, T> {
    /// Returns whether `mapping` gives out a flag under `parent` where an
    /// earlier mapping gave out one of several values. A mapping of a value
    /// notes whether `inputs` hold several.
    pub(super) fn flags_another_value(
        &mut self,
        mapping: &Mapping,
        parent: &Binding,
        inputs: &[Occurrence],
    ) -> Result<bool, EngineError> {
        if self.direction != Direction::OpenehrToFhir {
            return Ok(false);
        }
        let Some(target) = mapping.fhir() else {
            return Ok(false);
        };
        let element = target.resolved().leaf().trim_end_matches("[x]");
        if VALUES.contains(&element)
            && inputs.len() > 1
            && self.held_inputs(mapping, inputs)?.len() > 1
        {
            self.several_values.push(parent.clone());
        }
        Ok(FLAGS.contains(&element) && self.several_values.contains(parent))
    }
}
