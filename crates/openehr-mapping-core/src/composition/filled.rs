// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The times of a composition that nobody stated.
//!
//! `EVENT_CONTEXT.start_time`, `HISTORY.origin`, `EVENT.time` and
//! `ACTION.time` are mandatory (openEHR RM Release 1.1.0), so a build fills
//! each one no value was given for with the time it handled the content at, or
//! with the latest time the content can be of where the sender gives that.
//! The `FEEDER_AUDIT` of the node that holds the time says so
//! ([`super::audit`]). An `EVENT_CONTEXT` is no `LOCATABLE` and has no audit, so
//! [`START`] is named in the one of the composition. Each node carries its own
//! record, so it stays true when the entry is cut out, replaced or moved. A
//! reader asks for the [`Stated`] of a composition, the one door to a time or an
//! author in it, and finds no filled one there. No specification governs the record of a
//! filled time: our own design.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;

use serde_json::Map;
use serde_json::Value;

use crate::composition::CanonicalComposition;
use crate::composition::NodeValue;
use crate::composition::audit::AUDIT;
use crate::composition::audit::COMPOSER;
use crate::composition::audit::Handling;
use crate::composition::audit::composer_is_filled;
use crate::composition::audit::date_time;
use crate::composition::audit::forget;
use crate::composition::audit::forget_handling;
use crate::composition::audit::record_composer;
use crate::composition::audit::record_time;
use crate::composition::audit::record_words;
use crate::composition::unstated;
use crate::index::ResolvedNode;
use crate::index::WebTemplateIndex;
use crate::template::PathError;

/// The path the start of a composition is named by in its `FEEDER_AUDIT`.
pub const START: &str = "/context/start_time";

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
    /// The words somebody stated it in, where no date can hold them.
    words: Option<String>,
    /// The time it is filled with, where that is not the one of the build.
    with: Option<String>,
}

impl MandatoryTime {
    /// Returns the path that names the time in its composition.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Says that the time stands in `words` where it was stated, such as "as a
    /// child", so its node holds them beside what it is filled with.
    #[must_use]
    pub fn stated_as(mut self, words: Option<&str>) -> Self {
        self.words = words.map(String::from);
        self
    }

    /// Says that the time is filled with `time`, such as the start of a procedure
    /// whose end nobody stated, and not with the time the build fills the others with.
    #[must_use]
    pub fn filled_with(mut self, time: Option<&str>) -> Self {
        self.with = time.map(String::from);
        self
    }

    /// Returns the JSON pointer of the time.
    #[must_use]
    pub fn pointer(&self) -> String {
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
}

/// A composition as a reader may take a time or its author from it: without the
/// times and the composer that nobody stated.
///
/// Every reader of a stored composition that shows, compares or loads one goes
/// through it, so a function that reads one takes a [`Stated`].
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
    /// Reads `composition`, canonical JSON, without its filled times and
    /// without a filled composer.
    #[must_use]
    pub fn of(composition: &'a Value) -> Self {
        if !composer_is_filled(composition) && !unstated::holds_filled(composition) {
            return Self(Cow::Borrowed(composition));
        }
        let mut stated = composition.clone();
        unstated::leave_out(&mut stated);
        Self(Cow::Owned(stated))
    }

    /// Returns the composition without what nobody stated.
    #[must_use]
    pub fn value(&self) -> &Value {
        &self.0
    }

    /// Returns the start of the composition, when somebody stated it.
    #[must_use]
    pub fn start(&self) -> Option<&str> {
        unstated::start_of(&self.0)
    }

    /// Returns the start of `composition`, canonical JSON, when somebody
    /// stated it: [`Self::start`] for a reader that needs nothing else of it.
    #[must_use]
    pub fn start_in(composition: &'a Value) -> Option<&'a str> {
        unstated::start_of(composition).filter(|_| unstated::filled_start(composition).is_none())
    }
}

impl CanonicalComposition {
    /// Returns each mandatory time none of `stated` gave, the JSON pointers of
    /// the times that were written.
    ///
    /// The origin of a history that holds one stated event is the earliest of
    /// its events (Simplified Formats master05 §OBSERVATION), so it is not
    /// filled. An event beside a stated origin is: `HISTORY.origin` is the time
    /// the offsets are measured from (openEHR RM data structures), which is no
    /// statement of when an event was.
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
                    && (time.attribute != "origin"
                        || time
                            .history
                            .as_deref()
                            .is_none_or(|history| !within(history, "events/")))
            })
            .collect()
    }
}

impl WebTemplateIndex {
    /// Builds a canonical composition from `values` as
    /// [`Self::build_composition`] does, with each time that `unstated` names in
    /// what was built filled with `filled` ([`Self::fill_times`]). With no
    /// `handling`, so no system to name, no time is filled.
    ///
    /// With a `part`, `values` say that node alone and another composition holds
    /// the rest. A mandatory node the template asks for outside `part` may then be
    /// missing, so the result is no composition to store: its node at `part` is
    /// what the caller puts into the other one. Every other finding refuses, and so
    /// does a mandatory node missing in `part` itself. No specification governs a
    /// composition built in part: our own design.
    ///
    /// The times are filled before the composition is validated, so it is
    /// validated once. What the audits say of them is written after: it repeats
    /// validated values in one fixed form.
    ///
    /// # Errors
    ///
    /// The errors of [`Self::build_composition`] and those of `unstated`.
    pub fn build_filled(
        &self,
        values: &[NodeValue],
        part: Option<&ResolvedNode>,
        filled: &str,
        handling: Option<Handling<'_>>,
        unstated: impl FnOnce(&CanonicalComposition) -> Result<Vec<MandatoryTime>, PathError>,
    ) -> Result<CanonicalComposition, PathError> {
        let draft = self.draft_composition(values, filled)?;
        let unstated = unstated(&draft)?;
        let accept = |value| match part {
            Some(part) => self.accept_part(value, part),
            None => self.accept(value),
        };
        match handling {
            Some(handling) => fill(draft.into_value(), &unstated, filled, handling, accept),
            None => accept(draft.into_value()),
        }
    }

    /// Returns `composition` with each of `unstated` filled with `filled` and
    /// named as filled by `handling`, validated against this template.
    ///
    /// Whatever value the build gave such a time, it was no statement about it,
    /// so `filled` takes its place. A composer the audit names as filled has
    /// what it was filled with recorded beside the times. A composition that carries no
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
        filled: &str,
        handling: Handling<'_>,
    ) -> Result<CanonicalComposition, PathError> {
        fill(
            composition.into_value(),
            unstated,
            filled,
            handling,
            |value| self.accept(value),
        )
    }
}

/// Fills each of `unstated` in `value` with `filled`, as
/// [`WebTemplateIndex::fill_times`] says, and has it validated by `accept` before
/// the audits name what was filled.
fn fill(
    mut value: Value,
    unstated: &[MandatoryTime],
    filled: &str,
    handling: Handling<'_>,
    accept: impl FnOnce(Value) -> Result<CanonicalComposition, PathError>,
) -> Result<CanonicalComposition, PathError> {
    let Some(originating) = value
        .pointer("/feeder_audit/originating_system_audit/system_id")
        .and_then(Value::as_str)
        .map(String::from)
    else {
        return accept(value);
    };
    for time in unstated {
        if let Some(holder) = value
            .pointer_mut(&time.holder)
            .and_then(Value::as_object_mut)
        {
            let filled = time.with.as_deref().unwrap_or(filled);
            holder.insert(String::from(time.attribute), date_time(filled));
        }
    }
    let mut built = accept(value)?;
    for time in unstated {
        let (node, name) = time.record();
        if let Some(node) = built.value.pointer_mut(node).and_then(Value::as_object_mut) {
            let filled = time.with.as_deref().unwrap_or(filled);
            record_time(node, (&name, filled), handling, &originating);
            if let Some(words) = time.words.as_deref() {
                record_words(node, &name, words);
            }
        }
    }
    record_composer(&mut built.value, handling);
    Ok(built)
}

/// Names the start of `merged` as filled when it is the filled one of
/// `standing`.
///
/// A start `merged` has from `standing` that somebody stated is named
/// by nothing, and neither is one that `said`, the content that changed it,
/// states.
///
/// A later version that keeps what stands and takes the audit of a new message
/// would lose who filled the start. Every other time has that in its own node,
/// which moves with it. A record of FerroBRIDGE 0.0.43 or earlier names its start
/// alone, so there each time equal to that start is named too.
pub fn keep_filled_times(standing: &Value, said: &Value, merged: &mut Value) {
    let start = unstated::start_of(merged);
    let stood = unstated::filled_start(standing);
    let said = start.is_some() && Stated::start_in(said) == start;
    let stated = said || stood.is_none() && start == unstated::start_of(standing);
    if stated && let Some(audit) = merged.get_mut(AUDIT) {
        forget(audit, START);
    }
    let Some((audit, filled)) = standing.get(AUDIT).zip(stood) else {
        return;
    };
    let system = |pointer: &str| audit.pointer(pointer).and_then(Value::as_str);
    let Some(originating) = system("/originating_system_audit/system_id") else {
        return;
    };
    // NOTE: no specification governs this: our own design; a release up to 0.0.43 recorded no
    // time of handling and filled each time with it.
    let handling = Handling {
        system_id: system("/feeder_system_audit/system_id").unwrap_or(originating),
        at: system("/feeder_system_audit/time/value").unwrap_or(filled),
    };
    let earlier = unstated::earlier_start(standing).is_some();
    for time in times(merged) {
        let named = if time.path == START { !stated } else { earlier };
        if !named || time.value(merged) != Some(filled) {
            continue;
        }
        let (node, name) = time.record();
        if let Some(node) = merged.pointer_mut(node).and_then(Value::as_object_mut) {
            record_time(node, (&name, filled), handling, originating);
        }
    }
}

/// Returns `composition` without what says that a time in it or its composer
/// was filled.
///
/// Two compositions of one message are one entry, whichever of them was made
/// before a filled time was recorded. A release up to 0.0.43 listed a composer
/// the message stated too.
#[must_use]
pub fn unrecorded(mut composition: Value) -> Value {
    for time in times(&composition) {
        let (node, name) = time.record();
        let Some(node) = composition.pointer_mut(node).and_then(Value::as_object_mut) else {
            continue;
        };
        let Some(audit) = node.get_mut(AUDIT) else {
            continue;
        };
        forget(audit, &name);
        forget_handling(audit);
        let audit = audit.as_object();
        let says_more = ["ids", "original_content"]
            .iter()
            .any(|end| audit.is_some_and(|audit| audit.keys().any(|key| key.ends_with(end))));
        if name != START && !says_more {
            node.remove(AUDIT);
        }
    }
    if let Some(audit) = composition.get_mut(AUDIT) {
        forget(audit, COMPOSER);
    }
    composition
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
    let of = if at.pointer == "/context" {
        members.contains_key("start_time").then_some("start_time")
    } else {
        unstated::time_of(members, attribute)
    };
    let own = (of == Some("origin")).then(|| at.pointer.clone());
    let history = own.as_deref().or(history);
    if let Some(attribute) = of {
        found.push(MandatoryTime {
            path: format!("{}/{attribute}", at.path),
            holder: at.pointer.clone(),
            attribute,
            history: history.map(String::from),
            words: None,
            with: None,
        });
    }
    for (name, member) in members {
        if !unstated::leads_to_time(name, member) {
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
    use super::keep_filled_times;
    use super::unrecorded;
    use crate::composition::CanonicalComposition;
    use crate::composition::audit::Handling;
    use crate::composition::audit::date_time;
    use crate::composition::audit::record_time;
    use crate::template::Generation;

    /// The time the bridge handled the record at.
    const HANDLED: &str = "2026-09-25T10:00:00Z";
    /// A time a sender stated.
    const STATED: &str = "2019-03-01T08:00:00Z";
    /// The bridge, which the content also came from.
    const BRIDGE: Handling<'static> = Handling {
        system_id: "bridge",
        at: "2026-09-25T10:00:01Z",
    };

    /// A composition with two actions and an observation of two events, each
    /// time `value`, that names each time at `filled` as filled with `with`.
    fn composition(value: &str, filled: &[&str], with: &str) -> CanonicalComposition {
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
                mark(&mut document, &time, with);
            }
        }
        CanonicalComposition::new(document, "synthetic", Generation::Adl14)
    }

    fn mark(document: &mut Value, time: &MandatoryTime, with: &str) {
        let (node, name) = time.record();
        let node = document.pointer_mut(node).and_then(Value::as_object_mut);
        let node = node.expect("the node");
        record_time(node, (&name, with), BRIDGE, BRIDGE.system_id);
    }

    /// The composition as FerroBRIDGE 0.0.43 stored it: each time filled, and
    /// the start alone named, with no value beside the name.
    fn earlier() -> Value {
        let mut value = composition(HANDLED, &[START], HANDLED).into_value();
        let audit = value["feeder_audit"]["feeder_system_audit"]
            .as_object_mut()
            .expect("the audit");
        audit.remove("time");
        audit.remove("other_details");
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
    fn an_event_beside_a_stated_origin_is_filled() {
        let filled = unstated(&["/content/2/data/origin"]);
        assert!(!filled.contains(EVERY[2]), "{filled:?}");
        assert!(filled.contains(EVERY[3]), "{filled:?}");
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
        let said = merged.clone();
        keep_filled_times(&standing, &said, &mut merged);
        let stated = Stated::of(&merged);
        assert_eq!(Some(STATED), stated.start());
        assert!(stated.value().pointer("/content/0/time").is_none());
        assert!(stated.value().pointer("/content/2/data/origin").is_none());
    }

    #[test]
    fn a_time_stated_equal_to_the_filled_start_that_stays_is_stated() {
        let standing = composition(STATED, &EVERY, STATED).into_value();
        let said = composition(STATED, &[START], STATED).into_value();
        let mut merged = composition(STATED, &[], STATED).into_value();
        keep_filled_times(&standing, &said, &mut merged);
        let stated = Stated::of(&merged);
        assert_eq!(None, stated.start(), "nobody stated the start");
        for time in super::times(&composition(STATED, &[], STATED).into_value()) {
            let left = time.value(stated.value());
            let expected = (time.path != START).then_some(STATED);
            assert_eq!(expected, left, "{}", time.path);
        }
    }

    #[test]
    fn a_start_stated_as_the_filled_one_is_stated() {
        let said = composition(STATED, &[], STATED).into_value();
        for standing in [composition(STATED, &EVERY, STATED).into_value(), earlier()] {
            let mut merged = said.clone();
            merged["feeder_audit"] = standing["feeder_audit"].clone();
            keep_filled_times(&standing, &said, &mut merged);
            let stated = Stated::of(&merged);
            for part in ["context", "content"] {
                assert_eq!(said[part], stated.value()[part], "{merged}");
            }
        }
    }

    #[test]
    fn a_composition_of_another_application_is_read_as_it_is() {
        let held = composition(HANDLED, &[], HANDLED);
        assert_eq!(&held, held.stated().as_ref());
    }

    #[test]
    fn a_kept_start_stays_filled_under_the_audit_of_a_later_message() {
        let standing = composition(HANDLED, &[START], HANDLED).into_value();
        let later = "2026-09-26T10:00:00Z";
        let said = composition(later, &[START], later).into_value();
        let mut merged = composition(HANDLED, &[START], later).into_value();
        keep_filled_times(&standing, &said, &mut merged);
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
        let said = composition(HANDLED, &[START], HANDLED).into_value();
        keep_filled_times(&standing, &said, &mut merged);
        assert!(
            !merged["feeder_audit"].to_string().contains(START),
            "nothing says that the start was filled: {merged}"
        );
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

    #[test]
    fn without_its_record_a_stated_composer_is_the_one_an_earlier_release_listed() {
        let stated = composition(HANDLED, &[], HANDLED).into_value();
        let mut earlier = stated.clone();
        earlier["feeder_audit"]["feeder_system_item_ids"] = json!([
            {"_type": "DV_IDENTIFIER", "issuer": "bridge", "id": "/composer", "type": "defaulted"}
        ]);
        assert_eq!(unrecorded(stated), unrecorded(earlier));
    }
}
