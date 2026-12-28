// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The decimal places a template admits of a number, and the `precision` of one
//! it does not admit.
//!
//! `DV_QUANTITY.precision` and `DV_PROPORTION.precision` are 0..1: the "number of
//! decimal places" the value "is expressed" to (openEHR RM Release 1.1.0,
//! `data_types` §Quantity Package). A template may constrain it, for each unit on its
//! own, and a constraint leaves an attribute as optional as the reference model has
//! it unless it states an existence (AM ADL 2.4 §Existence). So a number that was
//! sent with other places than the template admits is stored as it was sent, with no
//! `precision`: it is not rounded, and no precision is claimed that nobody stated. No
//! specification says what a sender's other number of places becomes: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a number is written as its canonical JSON"
)]

use std::borrow::Cow;

use openehr_sdt::flat::webtemplate::model::WebTemplateNode;
use openehr_sdt::flat::webtemplate::model::WebTemplateRange;
use serde_json::Value;

use crate::index::WebTemplateIndex;
use crate::index::paths::FlatId;

/// The attribute that states the places of a number.
const PRECISION: &str = "precision";

/// The decimal places a node admits of a number in one unit, or in any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Places {
    /// The unit the constraint is of, `None` where it is of every number.
    unit: Option<String>,
    /// The fewest places, where the constraint has a lower bound.
    least: Option<i64>,
    /// The most places, where the constraint has an upper bound.
    most: Option<i64>,
}

impl Places {
    /// Returns what `range` admits of a number in `unit`.
    fn new(unit: Option<&str>, range: &WebTemplateRange) -> Self {
        let bound = |side: &Option<Value>| side.as_ref().and_then(Value::as_i64);
        Self {
            unit: unit.map(String::from),
            least: bound(&range.min),
            most: bound(&range.max),
        }
    }

    /// Whether `number` states a precision this constraint is about and does not
    /// admit.
    fn refuses(&self, number: &Value) -> bool {
        let unit = number.get("units").and_then(Value::as_str);
        let concerns = self.unit.is_none() || self.unit.as_deref() == unit;
        concerns
            && number
                .get(PRECISION)
                .and_then(Value::as_i64)
                .is_some_and(|places| {
                    self.least.is_some_and(|least| places < least)
                        || self.most.is_some_and(|most| places > most)
                })
    }
}

/// Returns the places `node` admits: one constraint for every number, or one for
/// each unit that has one.
pub(super) fn admitted_by(node: &WebTemplateNode) -> Vec<Places> {
    let whole = node
        .inputs
        .iter()
        .find_map(|input| input.validation.as_ref()?.precision.as_ref());
    if let Some(range) = whole {
        return vec![Places::new(None, range)];
    }
    node.inputs
        .iter()
        .flat_map(|input| &input.list)
        .filter_map(|unit| {
            let range = unit.validation.as_ref()?.precision.as_ref()?;
            Some(Places::new(Some(&unit.value), range))
        })
        .collect()
}

impl WebTemplateIndex {
    /// Returns `value`, the canonical JSON to write at the node `flat_id`, without
    /// each `precision` the template does not admit there.
    ///
    /// The bounds of an interval are nodes of their own, so each is held to its own
    /// constraint.
    pub(crate) fn with_admitted_places<'v>(
        &self,
        flat_id: &FlatId,
        value: &'v Value,
    ) -> Cow<'v, Value> {
        let mut held = Cow::Borrowed(value);
        if self.places.is_empty() {
            return held;
        }
        let refused = |at: &FlatId, number: &Value| {
            self.places
                .get(at)
                .is_some_and(|admitted| admitted.iter().any(|places| places.refuses(number)))
        };
        if refused(flat_id, value)
            && let Some(number) = held.to_mut().as_object_mut()
        {
            number.remove(PRECISION);
        }
        for side in ["lower", "upper"] {
            let at = FlatId::new(format!("{}/{side}", flat_id.as_str()));
            if value.get(side).is_some_and(|bound| refused(&at, bound))
                && let Some(bound) = held.to_mut().get_mut(side).and_then(Value::as_object_mut)
            {
                bound.remove(PRECISION);
            }
        }
        held
    }
}
