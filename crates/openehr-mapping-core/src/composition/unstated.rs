// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The walk that finds the filled times of a composition and leaves them out.
//!
//! A mapping reads a composition as it is [`Shown`]: the audit of a node is
//! asked when a time that node holds is read, so nothing is searched or copied
//! beforehand. A reader that needs the whole document takes the filled times out
//! of it. What a filled time is stands in [`super::filled`]. A filled composer
//! goes with them.

use std::borrow::Cow;
use std::fmt;

use openehr_sdt::flat::navigate::InstanceStep;
use serde_json::Map;
use serde_json::Value;

use super::CanonicalComposition;
use super::CanonicalDocument;
use super::audit::AUDIT;
use super::audit::COMPOSER;
use super::audit::composer_is_filled;
use super::audit::holds_filled_value;
use super::audit::is_named;
use super::audit::names_filled;
use super::filled::START;

/// Where a composition says in which setting of care it was made (openEHR RM EHR IM, `EVENT_CONTEXT`).
pub const SETTING: &str = "/context/setting";

/// The times a node names in an audit of its own, each with its name there.
const OWN: [(&str, &str); 2] = [("origin", "/origin"), ("time", "/time")];

impl CanonicalComposition {
    /// Returns whether somebody stated the setting of care the composition was made in, which
    /// its audit does not name as one that was filled in.
    #[must_use]
    pub fn states_a_setting(&self) -> bool {
        let is_filled = (self.value.get(AUDIT)).is_some_and(|audit| is_named(audit, SETTING));
        !is_filled && self.value.pointer(SETTING).is_some_and(Value::is_object)
    }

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
    /// through [`crate::index::WebTemplateIndex::read`], which is given none that
    /// nobody stated.
    #[must_use]
    pub fn shown(&self) -> Shown<'_> {
        Shown {
            composition: self,
            unstated: Unstated {
                earlier: earlier_start(&self.value),
            },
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

/// A composition as a mapping is shown it: a time or a composer nobody stated
/// reads as none, and every other value where it stands.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    composition: &'a CanonicalComposition,
    unstated: Unstated<'a>,
}

// NOTE: no specification governs this: our own design; a composition is clinical data, so
// nothing of it reaches a log.
impl fmt::Debug for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shown").finish_non_exhaustive()
    }
}

impl Shown<'_> {
    /// Returns whether the composition lacks a time because nobody stated it, be
    /// it still there or left out.
    #[must_use]
    pub fn lacks_a_time(&self) -> bool {
        holds_filled(&self.composition.value) || self.composition.leaves_a_time_out()
    }
}

impl CanonicalDocument for Shown<'_> {
    fn document(&self) -> &Value {
        &self.composition.value
    }

    fn document_template_id(&self) -> &str {
        &self.composition.template_id
    }

    fn unstated(&self) -> Option<Unstated<'_>> {
        Some(self.unstated)
    }
}

/// What tells a time nobody stated from a stated one, where a reader is shown a
/// composition without the first.
#[derive(Clone, Copy)]
pub struct Unstated<'a> {
    /// The [`earlier_start`] of the composition.
    earlier: Option<&'a str>,
}

// NOTE: no specification governs this: our own design; a composition is clinical data, so
// nothing of it reaches a log.
impl fmt::Debug for Unstated<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Unstated").finish_non_exhaustive()
    }
}

impl Unstated<'_> {
    /// Returns whether what `steps` reach in the composition `root` is a time
    /// nobody stated, or a part of one.
    pub(super) fn hides(self, root: &Value, steps: &[InstanceStep<'_>]) -> bool {
        let (mut above, mut holder) = ("", root);
        for step in steps {
            let attribute = step.segment().attribute.as_str();
            let hidden = match attribute {
                "start_time" => above == "context" && filled_start(root).is_some(),
                "origin" | "time" => holder.as_object().is_some_and(|members| {
                    time_of(members, above) == Some(attribute)
                        && is_filled(members, attribute, self.earlier)
                }),
                _ => false,
            };
            if hidden {
                return true;
            }
            (above, holder) = (attribute, step.value());
        }
        false
    }

    /// Takes what nobody stated out of `value`, a copy of what `steps` reach in
    /// the composition `root`.
    pub(super) fn leave_out(self, value: &mut Value, root: &Value, steps: &[InstanceStep<'_>]) {
        let Some(step) = steps.last() else {
            leave_out(value);
            return;
        };
        let Value::Object(members) = value else {
            return;
        };
        let attribute = step.segment().attribute.as_str();
        if attribute == "context" {
            if filled_start(root).is_some() {
                members.remove("start_time");
            }
        } else if members.contains_key("archetype_node_id") {
            // Only a `LOCATABLE` holds one of these times, so a data value is not searched.
            leave_out_below(members, attribute, self.earlier);
        }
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

/// The attributes that lead from a composition to its mandatory times: those of
/// `COMPOSITION`, `SECTION`, `OBSERVATION` and `HISTORY` that hold a `HISTORY`, an
/// `EVENT` or an `ACTION` at the end (openEHR RM Release 1.1.0, EHR IM and Data
/// Structures IM), and the context.
const LEADS: [&str; 6] = ["content", "items", "data", "state", "events", "context"];

/// Returns whether a mandatory time can stand at or below `node`, the attribute
/// `name` of its parent, so that no walk goes where none can.
///
/// An `ITEM` and an `ITEM_STRUCTURE` stand under the same names and hold none.
pub(super) fn leads_to_time(name: &str, node: &Value) -> bool {
    const ITEMS: [&str; 6] = [
        "ELEMENT",
        "CLUSTER",
        "ITEM_TREE",
        "ITEM_LIST",
        "ITEM_SINGLE",
        "ITEM_TABLE",
    ];
    LEADS.contains(&name)
        && !node
            .get("_type")
            .and_then(Value::as_str)
            .is_some_and(|class| ITEMS.contains(&class))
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
    for (name, member) in members
        .iter_mut()
        .filter(|(name, member)| leads_to_time(name, member))
    {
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
/// parent, or for an object below it that can hold a mandatory time.
fn any(
    members: &Map<String, Value>,
    attribute: &str,
    test: &dyn Fn(&str, &Map<String, Value>) -> bool,
) -> bool {
    test(attribute, members)
        || members
            .iter()
            .filter(|(name, member)| leads_to_time(name, member))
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
    use crate::composition::CanonicalDocument as _;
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
        assert!(
            std::ptr::eq(held.value(), held.shown().document()),
            "nothing is copied"
        );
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
