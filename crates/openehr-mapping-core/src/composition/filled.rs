// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The times of a composition that nobody stated.
//!
//! `EVENT_CONTEXT.start_time`, `HISTORY.origin`, `EVENT.time` and
//! `ACTION.time` are mandatory (openEHR RM Release 1.1.0), so a build fills
//! each one no value was given for with the time it handled the content at.
//! The `FEEDER_AUDIT` of the node that holds the time says so: it names the
//! time as a [`DEFAULTED`] item of `feeder_system_item_ids`, and its
//! `feeder_system_audit.time`, "Time of handling the item by this system",
//! is the value. An `EVENT_CONTEXT` is no `LOCATABLE` and has no audit, so
//! [`START`] is named in the one of the composition. Each node carries its own
//! record, so it stays true when the entry is cut out, replaced or moved. A
//! reader asks for the [`Stated`] of a composition, the one door to a time in
//! it, and finds no filled time there. No specification governs the record of a
//! filled time: our own design.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;

use serde_json::Map;
use serde_json::Value;
use serde_json::json;

use crate::composition::CanonicalComposition;
use crate::index::WebTemplateIndex;
use crate::template::PathError;

/// The `feeder_system_item_ids` type every defaulted field is recorded under.
///
/// No specification governs the spelling: our own design.
pub const DEFAULTED: &str = "defaulted";

/// The path the start of a composition is named by in its `FEEDER_AUDIT`.
pub const START: &str = "/context/start_time";

/// The attribute that holds the audit of a `LOCATABLE`.
const AUDIT: &str = "feeder_audit";

/// One mandatory time a composition holds.
#[derive(Debug)]
pub struct MandatoryTime {
    /// The path that names it in the composition.
    path: String,
    /// The JSON pointer of the object that holds it.
    holder: String,
    /// The attribute it is.
    attribute: &'static str,
    /// The JSON pointer of the history it stands in.
    history: Option<String>,
}

impl MandatoryTime {
    /// Returns the path that names the time in its composition.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the JSON pointer of the time.
    fn pointer(&self) -> String {
        format!("{}/{}", self.holder, self.attribute)
    }

    /// Returns the JSON pointer of the node whose audit names the time, and
    /// the name it has there.
    fn record(&self) -> (&str, String) {
        if self.path == START {
            ("", String::from(START))
        } else {
            (&self.holder, format!("/{}", self.attribute))
        }
    }

    /// Returns the value of the time in `composition`.
    fn value<'a>(&self, composition: &'a Value) -> Option<&'a str> {
        composition
            .pointer(&format!("{}/value", self.pointer()))
            .and_then(Value::as_str)
    }

    /// Returns whether `composition` names the time as filled.
    fn is_filled(&self, composition: &Value) -> bool {
        let (node, name) = self.record();
        composition
            .pointer(&format!("{node}/{AUDIT}"))
            .zip(self.value(composition))
            .is_some_and(|(audit, value)| names_filled(audit, &name, value))
    }
}

/// Returns the times of `composition` that nobody stated.
///
/// A build gives every time it fills one value, the reading of its clock. A
/// record of FerroBRIDGE 0.0.43 or earlier names its filled start alone, so a
/// time equal to that start was filled with it: a stated one is not equal to a
/// clock reading to the fraction of a second.
fn filled(composition: &Value) -> Vec<MandatoryTime> {
    let mut times = times(composition);
    let start = times
        .iter()
        .find(|time| time.path == START && time.is_filled(composition))
        .and_then(|time| time.value(composition));
    times.retain(|time| {
        time.is_filled(composition) || (start.is_some() && time.value(composition) == start)
    });
    times
}

/// A composition as a reader may take a time from it: without the times that
/// nobody stated.
///
/// Every reader of a stored composition that shows, compares or loads a time
/// goes through it, so a function that reads one takes a [`Stated`].
#[derive(Clone, PartialEq, Eq)]
pub struct Stated<'a>(Cow<'a, Value>);

// NOTE: no specification governs this: our own design; a composition is clinical data, so
// nothing of it reaches a log.
impl fmt::Debug for Stated<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stated").finish_non_exhaustive()
    }
}

impl<'a> Stated<'a> {
    /// Reads `composition`, canonical JSON, without its filled times.
    #[must_use]
    pub fn of(composition: &'a Value) -> Self {
        let filled = filled(composition);
        if filled.is_empty() {
            return Self(Cow::Borrowed(composition));
        }
        let mut stated = composition.clone();
        for time in filled {
            if let Some(holder) = stated
                .pointer_mut(&time.holder)
                .and_then(Value::as_object_mut)
            {
                holder.remove(time.attribute);
            }
        }
        Self(Cow::Owned(stated))
    }

    /// Returns the composition without its filled times.
    #[must_use]
    pub fn value(&self) -> &Value {
        &self.0
    }

    /// Returns the start of the composition, when somebody stated it.
    #[must_use]
    pub fn start(&self) -> Option<&str> {
        self.0
            .pointer("/context/start_time/value")
            .and_then(Value::as_str)
    }
}

/// Returns whether `audit`, a `FEEDER_AUDIT`, says that nobody stated the time
/// `value` it names `name`.
///
/// A time counts as filled while it holds the value it was filled with, so one
/// somebody corrected since is a stated one.
#[must_use]
pub fn names_filled(audit: &Value, name: &str, value: &str) -> bool {
    // NOTE: no specification governs this: our own design, an audit with no time was written
    // before the time was recorded, and there the name alone says that the time was filled.
    is_named(audit, name)
        && audit
            .pointer("/feeder_system_audit/time/value")
            .and_then(Value::as_str)
            .is_none_or(|handled| handled == value)
}

/// Returns whether `audit` names `name` as a defaulted field.
fn is_named(audit: &Value, name: &str) -> bool {
    audit
        .get("feeder_system_item_ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|item| {
            item.get("type").and_then(Value::as_str) == Some(DEFAULTED)
                && item.get("id").and_then(Value::as_str) == Some(name)
        })
}

impl CanonicalComposition {
    /// Returns each mandatory time none of `stated` gave, the JSON pointers of
    /// the times that were written.
    ///
    /// The origin of a history that holds one stated event is the earliest of
    /// its events (Simplified Formats master05 §OBSERVATION), and an event
    /// beside a stated origin is at that origin, so neither is filled.
    #[must_use]
    pub fn unstated_times(&self, stated: &BTreeSet<String>) -> Vec<MandatoryTime> {
        let within = |history: &str, below: &str| {
            let start = format!("{history}/{below}");
            stated.iter().any(|pointer| pointer.starts_with(&start))
        };
        times(&self.value)
            .into_iter()
            .filter(|time| {
                !stated.contains(&time.pointer())
                    && time.history.as_deref().is_none_or(|history| {
                        !within(history, "origin")
                            && (time.attribute != "origin" || !within(history, "events/"))
                    })
            })
            .collect()
    }

    /// Returns this composition as [`Stated`], for a run that needs the
    /// template beside it. One that holds no filled time is returned as it is.
    #[must_use]
    pub fn stated(&self) -> Cow<'_, Self> {
        match Stated::of(&self.value).0 {
            Cow::Borrowed(_) => Cow::Borrowed(self),
            Cow::Owned(value) => {
                Cow::Owned(Self::new(value, self.template_id.clone(), self.generation))
            }
        }
    }
}

impl WebTemplateIndex {
    /// Returns `composition` with each of `unstated` filled with `handled`, the
    /// time `system_id` handled the content at, and named as filled, validated
    /// against this template.
    ///
    /// Whatever value the build gave such a time, it was no statement about it,
    /// so the time of handling takes its place. A composition that carries no
    /// `FEEDER_AUDIT` is returned as it is, since nothing in it says who built
    /// it.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::InvalidComposition`] when the result does not
    /// validate.
    pub fn fill_times(
        &self,
        composition: CanonicalComposition,
        unstated: &[MandatoryTime],
        (handled, system_id): (&str, &str),
    ) -> Result<CanonicalComposition, PathError> {
        let mut value = composition.into_value();
        let Some(originating) = value
            .pointer("/feeder_audit/originating_system_audit/system_id")
            .and_then(Value::as_str)
            .map(String::from)
        else {
            return self.accept(value);
        };
        for time in unstated {
            if let Some(holder) = value
                .pointer_mut(&time.holder)
                .and_then(Value::as_object_mut)
            {
                holder.insert(String::from(time.attribute), date_time(handled));
            }
            let (node, name) = time.record();
            if let Some(node) = value.pointer_mut(node).and_then(Value::as_object_mut) {
                record(node, &name, handled, (system_id, &originating));
            }
        }
        self.accept(value)
    }
}

/// Names each time of `merged` as filled that holds the filled start of
/// `standing`, the start itself among them.
///
/// A later version that keeps what stands and takes the audit of a new message
/// would lose who filled the start, and with it the times a record of
/// FerroBRIDGE 0.0.43 or earlier filled with the same value and does not name.
pub fn keep_filled_times(standing: &Value, merged: &mut Value) {
    let start = "/context/start_time/value";
    let (Some(audit), Some(filled)) = (
        standing.get(AUDIT),
        standing.pointer(start).and_then(Value::as_str),
    ) else {
        return;
    };
    if !names_filled(audit, START, filled) {
        return;
    }
    let system = |pointer: &str| audit.pointer(pointer).and_then(Value::as_str);
    let Some(originating) = system("/originating_system_audit/system_id") else {
        return;
    };
    let feeder = system("/feeder_system_audit/system_id").unwrap_or(originating);
    for time in times(merged) {
        if time.value(merged) != Some(filled) {
            continue;
        }
        let (node, name) = time.record();
        if let Some(node) = merged.pointer_mut(node).and_then(Value::as_object_mut) {
            record(node, &name, filled, (feeder, originating));
        }
    }
}

/// Returns `composition` without what says that a time in it was filled.
///
/// Two compositions of one message are one entry, whichever of them was made
/// before a filled time was recorded.
#[must_use]
pub fn unrecorded(mut composition: Value) -> Value {
    for time in times(&composition) {
        let (node, name) = time.record();
        let Some(node) = composition.pointer_mut(node).and_then(Value::as_object_mut) else {
            continue;
        };
        let Some(audit) = node.get_mut(AUDIT).and_then(Value::as_object_mut) else {
            continue;
        };
        if let Some(items) = audit
            .get_mut("feeder_system_item_ids")
            .and_then(Value::as_array_mut)
        {
            items.retain(|item| item.get("id").and_then(Value::as_str) != Some(name.as_str()));
            if items.is_empty() {
                audit.remove("feeder_system_item_ids");
            }
        }
        if let Some(feeder) = audit
            .get_mut("feeder_system_audit")
            .and_then(Value::as_object_mut)
        {
            feeder.remove("time");
        }
        let says_more = ["ids", "original_content"]
            .iter()
            .any(|end| audit.keys().any(|key| key.ends_with(end)));
        if name != START && !says_more {
            node.remove(AUDIT);
        }
    }
    composition
}

/// Returns `value` as a `DV_DATE_TIME`.
fn date_time(value: &str) -> Value {
    json!({"_type": "DV_DATE_TIME", "value": value})
}

/// Names the time `name` in the `FEEDER_AUDIT` of `node` as filled with
/// `handled` by the first of the two systems, the feeder and the originating
/// one, giving the node an audit when it has none.
fn record(
    node: &mut Map<String, Value>,
    name: &str,
    handled: &str,
    (system_id, originating): (&str, &str),
) {
    let audit = node.entry(AUDIT).or_insert_with(|| {
        json!({
            "_type": "FEEDER_AUDIT",
            "originating_system_audit": {
                "_type": "FEEDER_AUDIT_DETAILS", "system_id": originating
            }
        })
    });
    let named = is_named(audit, name);
    let Some(audit) = audit.as_object_mut() else {
        return;
    };
    if !named
        && let Some(items) = audit
            .entry("feeder_system_item_ids")
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
    {
        items.push(json!({
            "_type": "DV_IDENTIFIER", "issuer": system_id, "id": name, "type": DEFAULTED
        }));
    }
    if let Some(feeder) = audit
        .entry("feeder_system_audit")
        .or_insert_with(|| json!({"_type": "FEEDER_AUDIT_DETAILS", "system_id": system_id}))
        .as_object_mut()
    {
        feeder.insert(String::from("time"), date_time(handled));
    }
}

/// Returns every mandatory time `composition` holds, in the order of the
/// document.
fn times(composition: &Value) -> Vec<MandatoryTime> {
    let mut found = Vec::new();
    if let Value::Object(members) = composition {
        let mut at = Place::default();
        visit(members, ("", &mut at), None, &mut found);
    }
    found
}

/// Where a walk over a composition stands: the path and the JSON pointer.
///
/// Both are written in place, since every read of a composition walks it.
#[derive(Default)]
struct Place {
    path: String,
    pointer: String,
}

impl Place {
    /// Runs `below` at `name`, at `index` where it is a list, and steps back
    /// out. The path names the step by its node `id`, or by its 1-based place.
    fn within(
        &mut self,
        (name, index, id): (&str, Option<usize>, Option<&str>),
        below: impl FnOnce(&mut Self),
    ) {
        let (path, pointer) = (self.path.len(), self.pointer.len());
        for held in [&mut self.path, &mut self.pointer] {
            held.push('/');
            held.push_str(name);
        }
        if let Some(index) = index {
            self.pointer.push('/');
            self.pointer.push_str(&index.to_string());
        }
        let place = index.filter(|_| id.is_none());
        let place = place.map(|index| index.saturating_add(1).to_string());
        if let Some(step) = id.or(place.as_deref()) {
            self.path.push('[');
            self.path.push_str(step);
            self.path.push(']');
        }
        below(self);
        self.path.truncate(path);
        self.pointer.truncate(pointer);
    }
}

/// Collects the times at and below the object `members`, which is `attribute`
/// of its parent and stands at `at` inside `history`.
fn visit(
    members: &Map<String, Value>,
    (attribute, at): (&str, &mut Place),
    history: Option<&str>,
    found: &mut Vec<MandatoryTime>,
) {
    let of = match attribute {
        "context" if at.pointer == "/context" => Some("start_time"),
        "data" | "state" if members.contains_key("origin") => Some("origin"),
        "events" => Some("time"),
        _ if members.get("_type").and_then(Value::as_str) == Some("ACTION") => Some("time"),
        _ => None,
    };
    let own = (of == Some("origin")).then(|| at.pointer.clone());
    let history = own.as_deref().or(history);
    if let Some(attribute) = of.filter(|attribute| members.contains_key(*attribute)) {
        found.push(MandatoryTime {
            path: format!("{}/{attribute}", at.path),
            holder: at.pointer.clone(),
            attribute,
            history: history.map(String::from),
        });
    }
    for (name, member) in members {
        if name == AUDIT {
            continue;
        }
        match member {
            Value::Object(member) => {
                at.within((name, None, node_id(member)), |at| {
                    visit(member, (name, at), history, found);
                });
            }
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    let Value::Object(item) = item else {
                        continue;
                    };
                    // NOTE: openEHR BASE 1.2.0 Paths and Locators, §Using Positional Parameters: a
                    // later sibling with the same node id is named by its 1-based place.
                    let earlier = |id: &str| {
                        items
                            .iter()
                            .take(index)
                            .filter_map(Value::as_object)
                            .any(|other| node_id(other) == Some(id))
                    };
                    let id = node_id(item).filter(|id| !earlier(id));
                    at.within((name, Some(index), id), |at| {
                        visit(item, (name, at), history, found);
                    });
                }
            }
            _ => {}
        }
    }
}

/// Returns the archetype node id of an object, when it has one.
fn node_id(members: &Map<String, Value>) -> Option<&str> {
    members.get("archetype_node_id").and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::Value;
    use serde_json::json;

    use super::MandatoryTime;
    use super::START;
    use super::Stated;
    use super::date_time;
    use super::keep_filled_times;
    use super::record;
    use super::unrecorded;
    use crate::composition::CanonicalComposition;
    use crate::template::Generation;

    /// The time the bridge handled the record at.
    const HANDLED: &str = "2026-09-25T10:00:00Z";
    /// A time a sender stated.
    const STATED: &str = "2019-03-01T08:00:00Z";
    /// The bridge, which the content also came from.
    const SYSTEMS: (&str, &str) = ("bridge", "bridge");

    /// A composition with two actions and an observation of two events, each
    /// time `value`, that names each time at `filled` as filled at `handled`.
    fn composition(value: &str, filled: &[&str], handled: &str) -> CanonicalComposition {
        let action = json!({
            "_type": "ACTION", "archetype_node_id": "openEHR-EHR-ACTION.procedure.v1",
            "time": date_time(value)
        });
        let mut document = json!({
            "_type": "COMPOSITION",
            "context": {"_type": "EVENT_CONTEXT", "start_time": date_time(value)},
            "content": [action, action, {
                "_type": "OBSERVATION", "archetype_node_id": "openEHR-EHR-OBSERVATION.body_weight.v2",
                "data": {
                    "_type": "HISTORY", "archetype_node_id": "at0002", "origin": date_time(value),
                    "events": [
                        {"_type": "POINT_EVENT", "archetype_node_id": "at0003", "time": date_time(value)},
                        {"_type": "POINT_EVENT", "archetype_node_id": "at0003", "time": date_time(value)}
                    ]
                }
            }],
            "feeder_audit": {
                "_type": "FEEDER_AUDIT",
                "originating_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "bridge"}
            }
        });
        for time in super::times(&document) {
            if filled.contains(&time.path()) {
                mark(&mut document, &time, handled);
            }
        }
        CanonicalComposition::new(document, "synthetic", Generation::Adl14)
    }

    fn mark(document: &mut Value, time: &MandatoryTime, handled: &str) {
        let (node, name) = time.record();
        let node = document.pointer_mut(node).and_then(Value::as_object_mut);
        record(node.expect("the node"), &name, handled, SYSTEMS);
    }

    /// The composition as FerroBRIDGE 0.0.43 stored it: each time filled, and
    /// the start alone named, with no time beside the name.
    fn earlier() -> Value {
        let mut value = composition(HANDLED, &[START], HANDLED).into_value();
        value["feeder_audit"]["feeder_system_audit"]
            .as_object_mut()
            .expect("the audit")
            .remove("time");
        value
    }

    /// Every time of [`composition`], by its path.
    const EVERY: [&str; 6] = [
        "/content[openEHR-EHR-ACTION.procedure.v1]/time",
        "/content[2]/time",
        "/content[openEHR-EHR-OBSERVATION.body_weight.v2]/data[at0002]/origin",
        "/content[openEHR-EHR-OBSERVATION.body_weight.v2]/data[at0002]/events[at0003]/time",
        "/content[openEHR-EHR-OBSERVATION.body_weight.v2]/data[at0002]/events[2]/time",
        START,
    ];

    fn unstated(stated: &[&str]) -> BTreeSet<String> {
        let stated = stated.iter().copied().map(String::from).collect();
        composition(HANDLED, &[], HANDLED)
            .unstated_times(&stated)
            .into_iter()
            .map(|time| time.path)
            .collect()
    }

    #[test]
    fn with_nothing_stated_every_time_is_filled() {
        assert_eq!(
            EVERY.map(String::from).into_iter().collect::<BTreeSet<_>>(),
            unstated(&[])
        );
    }

    #[test]
    fn an_origin_with_one_stated_event_is_derived_and_the_other_event_is_filled() {
        let filled = unstated(&["/content/2/data/events/0/time"]);
        assert!(!filled.contains(EVERY[2]), "{filled:?}");
        assert!(!filled.contains(EVERY[3]), "{filled:?}");
        assert!(filled.contains(EVERY[4]), "{filled:?}");
    }

    #[test]
    fn a_filled_time_is_not_in_what_is_stated() {
        let held = composition(HANDLED, &EVERY, HANDLED);
        let stated = held.stated();
        let left = |pointer: &str| stated.value().pointer(pointer).is_some();
        assert!(!left("/context/start_time"));
        assert!(!left("/content/0/time"));
        assert!(!left("/content/1/time"));
        assert!(!left("/content/2/data/origin"));
        assert!(!left("/content/2/data/events/1/time"));
    }

    #[test]
    fn only_the_named_one_of_two_actions_is_filled() {
        let held = composition(HANDLED, &[EVERY[1]], HANDLED);
        let stated = held.stated();
        assert!(stated.value().pointer("/content/0/time").is_some());
        assert!(stated.value().pointer("/content/1/time").is_none());
    }

    #[test]
    fn a_filled_time_moves_with_its_entry() {
        let mut value = composition(HANDLED, &[EVERY[1], EVERY[4]], HANDLED).into_value();
        let content = value["content"].as_array_mut().expect("the content");
        content.remove(0);
        content.insert(0, json!({"_type": "EVALUATION", "archetype_node_id": "x"}));
        content.insert(0, json!({"_type": "EVALUATION", "archetype_node_id": "x"}));
        content[3]["data"]["events"]
            .as_array_mut()
            .expect("the events")
            .remove(0);
        let held = CanonicalComposition::new(value, "synthetic", Generation::Adl14);
        let stated = held.stated();
        assert!(stated.value().pointer("/content/2/time").is_none());
        assert!(
            stated
                .value()
                .pointer("/content/3/data/events/0/time")
                .is_none()
        );
    }

    #[test]
    fn a_time_corrected_since_is_stated() {
        let held = composition(STATED, &EVERY, HANDLED);
        assert_eq!(&held, held.stated().as_ref());
    }

    #[test]
    fn a_record_of_an_earlier_release_was_filled_wherever_it_holds_its_filled_start() {
        let mut value = earlier();
        value["content"][1]["time"] = date_time(STATED);
        let stated = Stated::of(&value);
        let left = |pointer: &str| stated.value().pointer(pointer).is_some();
        assert_eq!(None, stated.start());
        assert!(!left("/content/0/time"));
        assert!(!left("/content/2/data/origin"));
        assert!(!left("/content/2/data/events/0/time"));
        assert!(left("/content/1/time"), "a stated time is kept");
    }

    #[test]
    fn a_time_equal_to_a_stated_start_is_stated() {
        let value = composition(STATED, &[], HANDLED).into_value();
        let stated = Stated::of(&value);
        assert_eq!(&value, stated.value());
        assert_eq!(Some(STATED), stated.start());
    }

    #[test]
    fn a_later_version_names_what_an_earlier_release_filled() {
        let standing = earlier();
        let mut merged = composition(HANDLED, &[], HANDLED).into_value();
        merged["context"]["start_time"] = date_time(STATED);
        keep_filled_times(&standing, &mut merged);
        let stated = Stated::of(&merged);
        assert_eq!(Some(STATED), stated.start());
        assert!(stated.value().pointer("/content/0/time").is_none());
        assert!(stated.value().pointer("/content/2/data/origin").is_none());
    }

    #[test]
    fn a_composition_of_another_application_is_read_as_it_is() {
        let held = composition(HANDLED, &[], HANDLED);
        assert_eq!(&held, held.stated().as_ref());
    }

    #[test]
    fn a_kept_start_stays_filled_under_the_audit_of_a_later_message() {
        let standing = composition(HANDLED, &[START], HANDLED).into_value();
        let mut merged = composition(HANDLED, &[START], "2026-09-26T10:00:00Z").into_value();
        keep_filled_times(&standing, &mut merged);
        let held = CanonicalComposition::new(merged, "synthetic", Generation::Adl14);
        assert!(
            held.stated()
                .value()
                .pointer("/context/start_time")
                .is_none()
        );
    }

    #[test]
    fn a_stated_start_stays_stated_under_the_audit_of_a_later_message() {
        let standing = composition(STATED, &[], HANDLED).into_value();
        let mut merged = composition(STATED, &[START], HANDLED).into_value();
        keep_filled_times(&standing, &mut merged);
        let held = CanonicalComposition::new(merged, "synthetic", Generation::Adl14);
        assert!(
            held.stated()
                .value()
                .pointer("/context/start_time")
                .is_some()
        );
    }

    #[test]
    fn without_its_record_a_composition_is_the_one_of_an_earlier_release() {
        let nodes: Vec<&str> = EVERY.into_iter().filter(|path| *path != START).collect();
        let recorded = composition(HANDLED, &nodes, HANDLED).into_value();
        let earlier = composition(HANDLED, &[], HANDLED).into_value();
        assert_ne!(recorded, earlier);
        assert_eq!(earlier, unrecorded(recorded));
    }
}
