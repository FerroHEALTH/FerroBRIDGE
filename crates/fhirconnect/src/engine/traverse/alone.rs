// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A value of the record that FHIR has no form for, going out of openEHR.
//!
//! An `ELEMENT` can hold a value of a class its mapping does not read, such as a duration where
//! `Observation.value[x]` has none, or a proportion that is no percentage where the element is a
//! `Quantity`. [`without`] says what the resource is without it. Where it says less, the value
//! goes alone: the run declares it as [`Loss::Unread`] at the element it belongs in, and the value
//! of a result has a `dataAbsentReason` in its place. Where the resource would say something else,
//! the run refuses it ([`EngineError::NoForm`]). No specification governs it: our own design.
//!
//! [`Loss::Unread`]: crate::engine::outcome::Loss::Unread

#![expect(
    clippy::disallowed_types,
    reason = "what a composition holds is read from its canonical JSON"
)]

use core::str::FromStr as _;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use openehr_mapping_core::composition::RmPosition;
use openehr_rm::v1_2::data_types::quantity::proportion_kind::ProportionKind;

use crate::engine::absent::NO_FORM;
use crate::engine::absent::REASON;
use crate::engine::absent::is_for_no_form;
use crate::engine::kept::alone::Without;
use crate::engine::kept::alone::without;
use crate::engine::library::onset;
use crate::engine::rm::RmValue;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::target::FhirTarget;
use crate::resolve::program::target::OpenehrTarget;
use crate::tree::Occurrence;
use crate::tree::element::Table;
use crate::tree::path::FhirPath;
use crate::tree::write::write;

use crate::engine::traverse::Binding;
use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::unread;

/// The class that a `Quantity` holds as a percentage alone.
const PROPORTION: &str = "DV_PROPORTION";

/// The class of an amount of time.
const DURATION: &str = "DV_DURATION";

/// The code system of the reasons.
const REASONS: &str = "http://terminology.hl7.org/CodeSystem/data-absent-reason";

/// The reason, "The source system wasn't capable of supporting this element."
const UNSUPPORTED: &str = "unsupported";

/// How a value goes alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LeftOut {
    /// Nothing stands in its place.
    Untold,
    /// A reason stands in its place.
    Reasoned,
}

impl<T: Table + ?Sized> Run<'_, T> {
    /// Whether `node` holds a proportion that is no percentage, which no `Quantity` says: a titre
    /// or a fraction written as one would be another number.
    pub(super) fn is_no_quantity(
        &self,
        mapping: &Mapping,
        node: &OpenehrTarget,
        positions: &[RmPosition],
    ) -> Result<bool, EngineError> {
        if node.node().rm_type() != PROPORTION || !node.tail().segments.is_empty() {
            return Ok(false);
        }
        let held = self.node_seen(mapping.name(), node, positions)?;
        let kind = held.as_ref().and_then(|held| held.get("type")?.as_i64());
        Ok(kind.is_some_and(|kind| kind != i64::from(ProportionKind::PkPercent.value())))
    }

    /// Returns how the value of `mapping` at `positions` goes alone, which no pair of it
    /// writes into `target`.
    ///
    /// The tag that names what a resource does not carry stands on the resource of the run alone,
    /// so a value of one it creates beside that goes alone only with a reason in its place.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::NoForm`] when the resource would say something else without the
    /// value, or when nothing would name it.
    pub(super) fn left_out(
        &self,
        mapping: &Mapping,
        target: &FhirTarget,
        (node, positions): (&OpenehrTarget, &[RmPosition]),
    ) -> Result<LeftOut, EngineError> {
        let is_own = target.level() == 0 && self.frames.is_empty() && self.part.is_none();
        let is_named = node.node().node_id().is_some()
            && self
                .root
                .node()
                .is_none_or(|root| node.node().flat_id().lies_in(root));
        let left = match without(target.resolved()) {
            _ if self.program.party().is_some() => None,
            Without::Reasoned => Some(LeftOut::Reasoned),
            Without::Less if is_own && is_named && mapping.followed_by().is_empty() => {
                Some(LeftOut::Untold)
            }
            Without::Less | Without::Another => None,
        };
        let left = left.ok_or_else(|| no_form(mapping, target, node))?;
        self.left.borrow_mut().insert(
            unread::instance_of(node.node().flat_id(), positions),
            String::from(target.resolved().leaf().trim_end_matches("[x]")),
        );
        Ok(left)
    }

    /// Writes why the result at `binding` has no value, which `node` holds at `positions`.
    ///
    /// The reason holds the value in words where these say all of it, for a reader of the
    /// result: neither a log nor an error does.
    pub(super) fn give_reason(
        &mut self,
        mapping: &Mapping,
        target: &FhirTarget,
        (node, positions): (&OpenehrTarget, &[RmPosition]),
        binding: &Binding,
    ) -> Result<(), EngineError> {
        let text = match self.in_words(mapping, node, positions)? {
            Some(words) => format!("The record holds {words}, {NO_FORM}"),
            None => format!("The record holds a value, {NO_FORM}"),
        };
        let coding = object([
            ("system", Value::String(String::from(REASONS))),
            ("code", Value::String(String::from(UNSUPPORTED))),
        ]);
        let reason = object([
            ("coding", Value::Array(vec![coding])),
            ("text", Value::String(text)),
        ]);
        let element = target.resolved().leaf();
        let (path, depth) = if element.starts_with("Observation.component.") {
            (format!("$resource.component.{REASON}"), 1)
        } else {
            (format!("$resource.{REASON}"), 0)
        };
        let indices = binding.fhir.indices();
        let at = Occurrence::new(indices.iter().copied().take(depth).collect::<Vec<usize>>());
        let path = FhirPath::from_str(&path).map_err(|_refused| EngineError::UnknownElement {
            mapping: String::from(mapping.name()),
            element: path.clone(),
        })?;
        let table = self.table;
        write(table, self.document_for_mut(target), &path, &at, reason).map_err(|source| {
            EngineError::Write {
                mapping: String::from(mapping.name()),
                element: String::from(REASON),
                source: Box::new(source),
            }
        })?;
        self.reasoned.push(binding.clone());
        Ok(())
    }

    /// Returns the value `node` holds as a person reads it, `None` for a class whose words
    /// would not say all of it.
    fn in_words(
        &self,
        mapping: &Mapping,
        node: &OpenehrTarget,
        positions: &[RmPosition],
    ) -> Result<Option<String>, EngineError> {
        let Some(held) = self.node_seen(mapping.name(), node, positions)? else {
            return Ok(None);
        };
        let class = |of: &serde_json::Value| of.get("_type")?.as_str().map(String::from);
        let value = match class(&held).as_deref() {
            Some("ELEMENT") => held.get("value").unwrap_or(&serde_json::Value::Null),
            _ => &held,
        };
        let Some(class) = class(value).filter(|class| [DURATION, PROPORTION].contains(&&**class))
        else {
            return Ok(None);
        };
        let path = node.node().aql_path().as_str();
        let read = RmValue::from_canonical(&class, path, value)
            .map_err(EngineError::rm(mapping, node.node()))?;
        Ok(match read {
            RmValue::Duration(held) => Some(onset::said(*held)),
            RmValue::Proportion(held)
                if ProportionKind::from_value(held.r#type) == ProportionKind::PkRatio =>
            {
                let status = held.magnitude_status.filter(|status| status != "=");
                let status = status.map_or_else(String::new, |status| format!("{status} "));
                Some(format!("{status}{}:{}", held.numerator, held.denominator))
            }
            _ => None,
        })
    }
}

/// Returns the refusal of a value at `node` without which the resource of `target` would say
/// something else.
pub(super) fn no_form(mapping: &Mapping, target: &FhirTarget, node: &OpenehrTarget) -> EngineError {
    EngineError::NoForm {
        mapping: String::from(mapping.name()),
        element: String::from(target.resolved().leaf()),
        node: String::from(node.node().aql_path().as_str()),
    }
}

/// Takes the reason of [`Run::give_reason`] out of `document`, and out of each component of it,
/// where another mapping wrote the value: "dataAbsentReason SHALL only be present if
/// Observation.value\[x\] is not present" (R4 `obs-6`).
pub(super) fn settle(document: &mut Value) {
    let Value::Object(result) = document else {
        return;
    };
    if result.get("resourceType").and_then(Value::as_str) != Some("Observation") {
        return;
    }
    unsay(result);
    if let Some(Value::Array(components)) = result.get_mut("component") {
        for component in components {
            if let Value::Object(component) = component {
                unsay(component);
            }
        }
    }
}

/// Takes the reason out of `result` when it has a value.
fn unsay(result: &mut Object) {
    let has_value = result.iter().any(|(name, _)| name.starts_with("value"));
    if has_value && is_for_no_form(result) {
        result.remove(REASON);
    }
}

/// Returns the object of `members`.
fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    Value::Object(
        members
            .into_iter()
            .map(|(name, value)| (String::from(name), value))
            .collect(),
    )
}
