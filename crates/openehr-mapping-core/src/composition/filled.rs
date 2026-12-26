// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The times of a composition that nobody stated.
//!
//! `EVENT_CONTEXT.start_time`, `HISTORY.origin`, `EVENT.time` and
//! `ACTION.time` are mandatory (openEHR RM Release 1.1.0), so a build fills
//! each one no value was given for. A filled time is named by its path as a
//! [`DEFAULTED`] item of `FEEDER_AUDIT.feeder_system_item_ids`, and
//! `feeder_system_audit.time`, "Time of handling the item by this system",
//! holds the value it was filled with. A reader asks for
//! [`CanonicalComposition::stated`] and finds no filled time in it. No
//! specification governs the record of a filled time: our own design.

use std::borrow::Cow;
use std::collections::BTreeSet;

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

/// One mandatory time a composition holds.
#[derive(Debug)]
struct Time {
    /// The path that names it.
    path: String,
    /// The JSON pointer of the object that holds it.
    holder: String,
    /// The attribute it is.
    attribute: &'static str,
    /// The JSON pointer of the history it stands in.
    history: Option<String>,
}

impl Time {
    /// Returns the JSON pointer of the time.
    fn pointer(&self) -> String {
        format!("{}/{}", self.holder, self.attribute)
    }
}

impl CanonicalComposition {
    /// Returns the path of each mandatory time none of `stated` gave, the JSON
    /// pointers of the times that were written.
    ///
    /// The origin of a history that holds one stated event is the earliest of
    /// its events (Simplified Formats master05 §OBSERVATION), and an event
    /// beside a stated origin is at that origin, so neither is filled.
    #[must_use]
    pub fn unstated_times(&self, stated: &BTreeSet<String>) -> Vec<String> {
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
            .map(|time| time.path)
            .collect()
    }

    /// Returns this composition without the times that were filled.
    ///
    /// A time counts as filled while it is named as one and holds the value it
    /// was filled with, so a time somebody corrected since is a stated one. A
    /// composition that names none is returned as it is.
    #[must_use]
    pub fn stated(&self) -> Cow<'_, Self> {
        let audit = self.value.get("feeder_audit");
        let named: BTreeSet<&str> = audit
            .and_then(|audit| audit.get("feeder_system_item_ids"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|item| item.get("type").and_then(Value::as_str) == Some(DEFAULTED))
            .filter_map(|item| item.get("id").and_then(Value::as_str))
            .collect();
        if named.is_empty() {
            return Cow::Borrowed(self);
        }
        // NOTE: no specification governs this: our own design, an audit with no time was written
        // before the time was recorded, and there the name alone says that the time was filled.
        let handled = audit.and_then(|audit| audit.pointer("/feeder_system_audit/time/value"));
        let filled: Vec<Time> = times(&self.value)
            .into_iter()
            .filter(|time| {
                named.contains(time.path.as_str())
                    && handled.is_none_or(|handled| {
                        self.value.pointer(&format!("{}/value", time.pointer())) == Some(handled)
                    })
            })
            .collect();
        if filled.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut stated = self.clone();
        for time in filled {
            if let Some(holder) = stated
                .value
                .pointer_mut(&time.holder)
                .and_then(Value::as_object_mut)
            {
                holder.remove(time.attribute);
            }
        }
        Cow::Owned(stated)
    }
}

impl WebTemplateIndex {
    /// Returns `composition` with each of `fields` named as filled by
    /// `system_id` with the time `handled`, validated against this template.
    ///
    /// A composition that carries no `FEEDER_AUDIT` is returned as it is, since
    /// nothing in it says who built it.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::InvalidComposition`] when the result does not
    /// validate.
    pub fn record_filled(
        &self,
        composition: CanonicalComposition,
        fields: &[String],
        (handled, system_id): (&str, &str),
    ) -> Result<CanonicalComposition, PathError> {
        let mut value = composition.into_value();
        let Some(audit) = value.get_mut("feeder_audit").and_then(Value::as_object_mut) else {
            return self.accept(value);
        };
        if !fields.is_empty()
            && let Some(items) = audit
                .entry("feeder_system_item_ids")
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
        {
            items.extend(fields.iter().map(|field| {
                json!({
                    "_type": "DV_IDENTIFIER",
                    "issuer": system_id,
                    "id": field,
                    "type": DEFAULTED
                })
            }));
        }
        if let Some(feeder) = audit
            .entry("feeder_system_audit")
            .or_insert_with(|| json!({"_type": "FEEDER_AUDIT_DETAILS", "system_id": system_id}))
            .as_object_mut()
        {
            feeder.insert(
                String::from("time"),
                json!({"_type": "DV_DATE_TIME", "value": handled}),
            );
        }
        self.accept(value)
    }
}

/// Returns every mandatory time `composition` holds, in the order of the
/// document.
fn times(composition: &Value) -> Vec<Time> {
    let mut found = Vec::new();
    if let Value::Object(members) = composition {
        visit(members, (String::new(), String::new()), None, &mut found);
    }
    found
}

/// Collects the times at and below the object `members`, which stands at
/// `(path, pointer)` inside `history`.
fn visit(
    members: &Map<String, Value>,
    (path, pointer): (String, String),
    history: Option<&str>,
    found: &mut Vec<Time>,
) {
    let attribute = pointer
        .rsplit('/')
        .find(|step| step.parse::<usize>().is_err())
        .unwrap_or_default();
    let of = match attribute {
        "context" if pointer == "/context" => Some("start_time"),
        "data" if members.contains_key("origin") => Some("origin"),
        "events" => Some("time"),
        _ if members.get("_type").and_then(Value::as_str) == Some("ACTION") => Some("time"),
        _ => None,
    };
    let own = (of == Some("origin")).then(|| pointer.clone());
    let history = own.as_deref().or(history);
    if let Some(attribute) = of.filter(|attribute| members.contains_key(*attribute)) {
        found.push(Time {
            path: format!("{path}/{attribute}"),
            holder: pointer.clone(),
            attribute,
            history: history.map(String::from),
        });
    }
    for (name, member) in members {
        if name == "feeder_audit" {
            continue;
        }
        let at = format!("{pointer}/{name}");
        match member {
            Value::Object(member) => {
                let step = node_id(member).map_or_default(|id| format!("[{id}]"));
                visit(member, (format!("{path}/{name}{step}"), at), history, found);
            }
            Value::Array(items) => {
                let mut seen = BTreeSet::new();
                for (index, item) in items.iter().enumerate() {
                    let Value::Object(item) = item else {
                        continue;
                    };
                    // NOTE: openEHR BASE 1.2.0 Paths and Locators, §Using Positional Parameters: a
                    // later sibling with the same node id is named by its 1-based place.
                    let step = match node_id(item) {
                        Some(id) if seen.insert(id) => id.to_owned(),
                        _ => index.saturating_add(1).to_string(),
                    };
                    visit(
                        item,
                        (format!("{path}/{name}[{step}]"), format!("{at}/{index}")),
                        history,
                        found,
                    );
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

    use super::DEFAULTED;
    use crate::composition::CanonicalComposition;
    use crate::template::Generation;

    /// The time the bridge handled the record at.
    const HANDLED: &str = "2026-09-25T10:00:00Z";
    /// A time a sender stated.
    const STATED: &str = "2019-03-01T08:00:00Z";

    fn time(value: &str) -> Value {
        json!({"_type": "DV_DATE_TIME", "value": value})
    }

    /// A composition with two actions and an observation of two events, each
    /// time `value`, that names `filled` as filled at `handled`.
    fn composition(value: &str, filled: &[&str], handled: Option<&str>) -> CanonicalComposition {
        let items: Vec<Value> = filled
            .iter()
            .map(|id| json!({"_type": "DV_IDENTIFIER", "id": id, "type": DEFAULTED}))
            .collect();
        let action = json!({
            "_type": "ACTION", "archetype_node_id": "openEHR-EHR-ACTION.procedure.v1",
            "time": time(value)
        });
        let mut document = json!({
            "_type": "COMPOSITION",
            "context": {"_type": "EVENT_CONTEXT", "start_time": time(value)},
            "content": [action, action, {
                "_type": "OBSERVATION", "archetype_node_id": "openEHR-EHR-OBSERVATION.body_weight.v2",
                "data": {
                    "_type": "HISTORY", "archetype_node_id": "at0002", "origin": time(value),
                    "events": [
                        {"_type": "POINT_EVENT", "archetype_node_id": "at0003", "time": time(value)},
                        {"_type": "POINT_EVENT", "archetype_node_id": "at0003", "time": time(value)}
                    ]
                }
            }],
            "feeder_audit": {
                "_type": "FEEDER_AUDIT",
                "feeder_system_item_ids": items,
                "feeder_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "bridge"}
            }
        });
        if let (Some(handled), Some(audit)) = (
            handled,
            document
                .pointer_mut("/feeder_audit/feeder_system_audit")
                .and_then(Value::as_object_mut),
        ) {
            audit.insert(String::from("time"), time(handled));
        }
        CanonicalComposition::new(document, "synthetic", Generation::Adl14)
    }

    /// Every time of [`composition`], by its path.
    const EVERY: [&str; 6] = [
        "/content[openEHR-EHR-ACTION.procedure.v1]/time",
        "/content[2]/time",
        "/content[openEHR-EHR-OBSERVATION.body_weight.v2]/data[at0002]/origin",
        "/content[openEHR-EHR-OBSERVATION.body_weight.v2]/data[at0002]/events[at0003]/time",
        "/content[openEHR-EHR-OBSERVATION.body_weight.v2]/data[at0002]/events[2]/time",
        "/context/start_time",
    ];

    fn unstated(stated: &[&str]) -> BTreeSet<String> {
        let stated = stated.iter().copied().map(String::from).collect();
        composition(HANDLED, &[], None)
            .unstated_times(&stated)
            .into_iter()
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
        let held = composition(HANDLED, &EVERY, Some(HANDLED));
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
        let held = composition(HANDLED, &[EVERY[1]], Some(HANDLED));
        let stated = held.stated();
        assert!(stated.value().pointer("/content/0/time").is_some());
        assert!(stated.value().pointer("/content/1/time").is_none());
    }

    #[test]
    fn a_time_corrected_since_is_stated() {
        let held = composition(STATED, &EVERY, Some(HANDLED));
        assert_eq!(&held, held.stated().as_ref());
    }

    #[test]
    fn a_record_of_an_earlier_release_names_its_filled_start_alone() {
        let held = composition(HANDLED, &["/context/start_time"], None);
        let stated = held.stated();
        assert!(stated.value().pointer("/context/start_time").is_none());
        assert!(stated.value().pointer("/content/0/time").is_some());
    }

    #[test]
    fn a_composition_of_another_application_is_read_as_it_is() {
        let held = composition(HANDLED, &[], Some(HANDLED));
        assert_eq!(&held, held.stated().as_ref());
    }
}
