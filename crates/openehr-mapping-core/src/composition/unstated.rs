// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The walk that finds the filled times of a composition and leaves them out.
//!
//! Every read of a stored composition asks whether it holds a filled time, so
//! the answer comes from the `FEEDER_AUDIT` of the composition first, then from
//! that of each node, and nothing is allocated for it. What a filled time is
//! stands in [`super::filled`]. A filled composer goes with them.

use std::borrow::Cow;

use serde_json::Map;
use serde_json::Value;

use super::CanonicalComposition;
use super::audit::AUDIT;
use super::audit::COMPOSER;
use super::audit::composer_is_filled;
use super::audit::holds_filled_value;
use super::audit::is_named;
use super::audit::names_filled;
use super::filled::START;

/// The times a node names in an audit of its own, each with its name there.
const OWN: [(&str, &str); 2] = [("origin", "/origin"), ("time", "/time")];

impl CanonicalComposition {
    /// Returns this composition without the times and the composer nobody
    /// stated, for a run that needs the template beside it. One that holds
    /// neither is borrowed as it is.
    #[must_use]
    pub fn stated(&self) -> Cow<'_, Self> {
        if composer_is_filled(&self.value) || holds_filled(&self.value) {
            Cow::Owned(self.clone().into_stated())
        } else {
            Cow::Borrowed(self)
        }
    }

    /// Returns this composition for a reader that takes every value of it
    /// through [`crate::index::WebTemplateIndex::read`]: [`Self::stated`], but
    /// for a composer nobody stated, which is still there.
    ///
    /// The index reads no such composer, and most records FerroBRIDGE writes
    /// name one, so it alone costs that reader no copy.
    #[must_use]
    pub fn with_stated_times(&self) -> Cow<'_, Self> {
        if holds_filled(&self.value) {
            Cow::Owned(self.clone().into_stated())
        } else {
            Cow::Borrowed(self)
        }
    }

    /// Returns this composition without the times and the composer nobody
    /// stated, taken out in place, so nothing is copied.
    #[must_use]
    pub fn into_stated(mut self) -> Self {
        leave_out(&mut self.value);
        self
    }

    /// Returns whether nobody stated the composer of this composition, be it
    /// still there or left out.
    #[must_use]
    pub fn has_no_stated_composer(&self) -> bool {
        composer_is_filled(&self.value)
            || self.value.get("composer").is_none()
                && self
                    .value
                    .get(AUDIT)
                    .is_some_and(|audit| is_named(audit, COMPOSER))
    }

    /// Returns whether a time nobody stated was left out of this composition:
    /// an audit names one that is not there.
    #[must_use]
    pub fn leaves_a_time_out(&self) -> bool {
        let Value::Object(root) = &self.value else {
            return false;
        };
        let start = root
            .get("context")
            .and_then(Value::as_object)
            .is_some_and(|context| !context.contains_key("start_time"))
            && root.get(AUDIT).is_some_and(|audit| is_named(audit, START));
        start
            || any(root, "", &|_, members| {
                members.get(AUDIT).is_some_and(|audit| {
                    OWN.iter().any(|&(attribute, name)| {
                        !members.contains_key(attribute) && is_named(audit, name)
                    })
                })
            })
    }
}

/// Returns the mandatory time `members`, which is `attribute` of its parent,
/// holds, the start of a composition aside.
pub(super) fn time_of(members: &Map<String, Value>, attribute: &str) -> Option<&'static str> {
    let time = match attribute {
        "data" | "state" if members.contains_key("origin") => "origin",
        "events" => "time",
        _ if members.get("_type").and_then(Value::as_str) == Some("ACTION") => "time",
        _ => return None,
    };
    members.contains_key(time).then_some(time)
}

/// Returns the start of the composition `root`, when it holds one.
pub(super) fn start_of(root: &Value) -> Option<&str> {
    root.get("context")?
        .get("start_time")?
        .get("value")?
        .as_str()
}

/// Returns the start of the composition `root` when nobody stated it.
pub(super) fn filled_start(root: &Value) -> Option<&str> {
    let audit = root.get(AUDIT)?;
    start_of(root).filter(|start| names_filled(audit, START, start))
}

/// Returns the filled start of the composition `root` when a release up to
/// 0.0.43 filled it, so the audit holds no value beside the name.
///
/// Such a record names no other time it filled. Each was filled with the same
/// reading of the clock, so a time equal to this start is one of them. In every
/// other record the audit of a node alone says that its time was filled: a start
/// can be filled with a time the sender gave, and a stated time can equal that.
pub(super) fn earlier_start(root: &Value) -> Option<&str> {
    let audit = root.get(AUDIT)?;
    filled_start(root).filter(|_| !holds_filled_value(audit, START))
}

/// Returns whether `composition` holds a time nobody stated.
pub(super) fn holds_filled(composition: &Value) -> bool {
    filled_start(composition).is_some()
        || composition.as_object().is_some_and(|root| {
            any(root, "", &|attribute, members| {
                time_of(members, attribute).is_some_and(|time| is_filled(members, time, None))
            })
        })
}

/// Takes every time and the composer nobody stated out of `composition`.
///
/// In a record of an earlier release that is also each time equal to its filled
/// start ([`earlier_start`]).
pub(super) fn leave_out(composition: &mut Value) {
    let filled = filled_start(composition).is_some();
    let earlier = earlier_start(composition).map(String::from);
    let composer = composer_is_filled(composition);
    let Value::Object(root) = composition else {
        return;
    };
    if composer {
        root.remove("composer");
    }
    if filled && let Some(context) = root.get_mut("context").and_then(Value::as_object_mut) {
        context.remove("start_time");
    }
    leave_out_below(root, "", earlier.as_deref());
}

/// Takes every filled time out of `members`, which is `attribute` of its
/// parent, and out of what is below it. `earlier` is the [`earlier_start`].
fn leave_out_below(members: &mut Map<String, Value>, attribute: &str, earlier: Option<&str>) {
    if let Some(time) = time_of(members, attribute)
        && is_filled(members, time, earlier)
    {
        members.remove(time);
    }
    for (name, member) in members.iter_mut().filter(|(name, _)| *name != AUDIT) {
        match member {
            Value::Object(member) => leave_out_below(member, name, earlier),
            Value::Array(items) => {
                for item in items.iter_mut().filter_map(Value::as_object_mut) {
                    leave_out_below(item, name, earlier);
                }
            }
            _ => {}
        }
    }
}

/// Returns whether nobody stated `time` of `members`: its audit says so, or the
/// time is the filled start of an `earlier` release.
fn is_filled(members: &Map<String, Value>, time: &str, earlier: Option<&str>) -> bool {
    let value = members
        .get(time)
        .and_then(|time| time.get("value"))
        .and_then(Value::as_str);
    value.is_some_and(|value| {
        earlier == Some(value)
            || members.get(AUDIT).is_some_and(|audit| {
                OWN.iter()
                    .any(|&(own, name)| own == time && names_filled(audit, name, value))
            })
    })
}

/// Returns whether `test` holds for `members`, which is `attribute` of its
/// parent, or for an object below it that is no part of an audit.
fn any(
    members: &Map<String, Value>,
    attribute: &str,
    test: &dyn Fn(&str, &Map<String, Value>) -> bool,
) -> bool {
    test(attribute, members)
        || members
            .iter()
            .filter(|(name, _)| *name != AUDIT)
            .any(|(name, member)| match member {
                Value::Object(member) => any(member, name, test),
                Value::Array(items) => items
                    .iter()
                    .filter_map(Value::as_object)
                    .any(|item| any(item, name, test)),
                _ => false,
            })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::composition::CanonicalComposition;
    use crate::template::Generation;

    /// A composition of one action, with `start` and `time` as its two times and
    /// the action named as filled with `handled`.
    fn composition(start: &str, time: &str, handled: &str) -> CanonicalComposition {
        let document = json!({
            "_type": "COMPOSITION",
            "context": {"start_time": {"value": start}},
            "content": [{
                "_type": "ACTION",
                "time": {"value": time},
                "feeder_audit": {
                    "feeder_system_item_ids": [{"id": "/time", "type": "defaulted"}],
                    "feeder_system_audit": {
                        "time": {"value": "2026-09-26"},
                        "other_details": {"items": [{
                            "archetype_node_id": "at0002",
                            "name": {"value": "/time"},
                            "value": {"value": handled}
                        }]}
                    }
                }
            }]
        });
        CanonicalComposition::new(document, "synthetic", Generation::Adl14)
    }

    #[test]
    fn a_time_taken_out_in_place_leaves_what_a_copy_leaves() {
        let held = composition("2019-03-01", "2026-09-25", "2026-09-25");
        let copied = held.stated().into_owned();
        assert_ne!(held, copied);
        assert_eq!(copied, held.into_stated());
    }

    #[test]
    fn a_composition_says_that_a_time_was_left_out_of_it() {
        let held = composition("2019-03-01", "2026-09-25", "2026-09-25");
        assert!(!held.leaves_a_time_out(), "the time is still there");
        let stated = held.into_stated();
        assert!(stated.leaves_a_time_out());
        assert!(
            matches!(stated.stated(), std::borrow::Cow::Borrowed(_)),
            "there is nothing left to take out"
        );
    }

    #[test]
    fn a_filled_composer_costs_a_reader_of_the_index_no_copy() {
        let document = json!({
            "_type": "COMPOSITION",
            "composer": {"name": "FerroBRIDGE"},
            "feeder_audit": {
                "feeder_system_item_ids": [{"id": "/composer", "type": "defaulted"}]
            }
        });
        let held = CanonicalComposition::new(document, "synthetic", Generation::Adl14);
        assert!(matches!(
            held.with_stated_times(),
            std::borrow::Cow::Borrowed(_)
        ));
        assert!(held.has_no_stated_composer());
        let stated = held.into_stated();
        assert!(stated.value().get("composer").is_none());
        assert!(stated.has_no_stated_composer());
    }

    #[test]
    fn a_corrected_time_is_neither_taken_out_nor_missing() {
        let held = composition("2019-03-01", "2019-03-02", "2026-09-25");
        let stated = held.clone().into_stated();
        assert_eq!(held, stated);
        assert!(!stated.leaves_a_time_out());
    }
}
