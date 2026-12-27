// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a `FEEDER_AUDIT` says of a value nobody stated.
//!
//! `feeder_system_item_ids` names the value as a [`DEFAULTED`] item, and
//! `feeder_system_audit.other_details` holds what it was filled with: "Optional
//! attribute to carry any custom meta-data" (openEHR RM Release 1.1.0, Common
//! IM, `FEEDER_AUDIT_DETAILS`). That is an `ITEM_TREE` with one `ELEMENT` of the
//! node id [`FILLED_VALUE`] per value, named as the value is: `/time`, `/origin`,
//! `/context/start_time`, and for the composer `/composer/name`,
//! `/composer/identifiers` and `/composer/external_ref`. A time that was stated in
//! words, such as "as a child", has them in one more, `/time/stated_as`.
//! `feeder_system_audit.time` stays what the RM makes
//! it, the "Time of handling the item". A value counts as filled while the
//! record holds what it was filled with, so one somebody corrected since is a
//! stated one. No specification governs this form: our own design.

use serde_json::Map;
use serde_json::Value;
use serde_json::json;

/// The `feeder_system_item_ids` type every defaulted field is recorded under.
///
/// No specification governs the spelling: our own design.
pub const DEFAULTED: &str = "defaulted";

/// The path the composer of a composition is named by in its `FEEDER_AUDIT`.
pub const COMPOSER: &str = "/composer";

/// The node id of the `ELEMENT` that holds a filled value.
///
/// `other_details` is not archetyped, so its node ids are local to it.
pub const FILLED_VALUE: &str = "at0002";

/// The name of the tree the filled values stand in.
pub const FILLED: &str = "Values nobody stated, as they were filled in";

/// The node id of that tree.
const TREE: &str = "at0000";

/// What follows the name of a time in the name of the words it was stated in,
/// such as `/time/stated_as`.
const STATED_AS: &str = "/stated_as";

/// The name of the filled name of a composer.
const COMPOSER_NAME: &str = "/composer/name";

/// The name of each filled identifier of a composer.
const COMPOSER_IDENTIFIERS: &str = "/composer/identifiers";

/// The name of the filled external reference of a composer.
///
/// It is held as a `DV_IDENTIFIER`: the namespace is its issuer, and the scheme
/// of the id its type.
const COMPOSER_REFERENCE: &str = "/composer/external_ref";

/// The attribute that holds the audit of a `LOCATABLE`.
pub(super) const AUDIT: &str = "feeder_audit";

/// The attribute of an audit that lists the names of its filled values.
const ITEMS: &str = "feeder_system_item_ids";

/// The attribute of an audit that says what the feeder system did.
const FEEDER: &str = "feeder_system_audit";

/// The attribute of [`FEEDER`] that holds the filled values.
const DETAILS: &str = "other_details";

/// The system that handled the content of a composition, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handling<'a> {
    /// The system, `FEEDER_AUDIT_DETAILS.system_id`.
    pub system_id: &'a str,
    /// The time it handled the content at, `FEEDER_AUDIT_DETAILS.time`.
    pub at: &'a str,
}

/// Returns whether `audit`, a `FEEDER_AUDIT`, says that nobody stated the time
/// `value` it names `name`.
#[must_use]
pub fn names_filled(audit: &Value, name: &str, value: &str) -> bool {
    // NOTE: no specification governs this: our own design, a release up to 0.0.43 recorded no
    // value, and there the name alone says that the time was filled.
    is_named(audit, name)
        && filled(audit, name)
            .next()
            .and_then(|time| text(time, "value"))
            .is_none_or(|filled| filled == value)
}

/// Returns whether nobody stated the composer of the composition `root`.
pub(super) fn composer_is_filled(root: &Value) -> bool {
    let (Some(audit), Some(composer)) = (root.get(AUDIT), root.get("composer")) else {
        return false;
    };
    if !is_named(audit, COMPOSER) {
        return false;
    }
    // NOTE: no specification governs this: our own design; a release up to 0.0.43 listed the
    // composer no mapping wrote, stated or not, so none it lists is given as an author.
    let Some(name) = filled(audit, COMPOSER_NAME).next() else {
        return true;
    };
    text(name, "value") == text(composer, "name")
        && identifiers(composer).eq(filled(audit, COMPOSER_IDENTIFIERS).map(identity))
        && reference(composer) == filled(audit, COMPOSER_REFERENCE).next().map(identity)
}

/// What identifies a party: the issuer, the id and its type.
type Identity<'a> = [Option<&'a str>; 3];

/// Returns what the `DV_IDENTIFIER` `value` says.
fn identity(value: &Value) -> Identity<'_> {
    ["issuer", "id", "type"].map(|part| text(value, part))
}

/// Returns what each identifier of `party` says.
fn identifiers(party: &Value) -> impl Iterator<Item = Identity<'_>> {
    let held = party.get("identifiers").and_then(Value::as_array);
    held.into_iter().flatten().map(identity)
}

/// Returns what the external reference of `party` names, when it has one.
fn reference(party: &Value) -> Option<Identity<'_>> {
    let held = party.get("external_ref").filter(|held| !held.is_null())?;
    let id = |part: &str| held.get("id").and_then(|id| text(id, part));
    Some([text(held, "namespace"), id("value"), id("scheme")])
}

/// Returns whether the composer of `said` is stated, and is the very party the
/// composer of `standing` is.
fn states_composer_of(said: &Value, standing: &Value) -> bool {
    let (Some(one), Some(other)) = (said.get("composer"), standing.get("composer")) else {
        return false;
    };
    !composer_is_filled(said)
        && text(one, "name") == text(other, "name")
        && identifiers(one).eq(identifiers(other))
        && reference(one) == reference(other)
}

/// Returns whether `audit` names `name` as a defaulted field.
pub(super) fn is_named(audit: &Value, name: &str) -> bool {
    audit
        .get(ITEMS)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|item| text(item, "type") == Some(DEFAULTED) && text(item, "id") == Some(name))
}

/// Returns what `audit` says the value `name` was filled with.
fn filled<'a>(audit: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    audit
        .get(FEEDER)
        .and_then(|feeder| feeder.get(DETAILS)?.get("items")?.as_array())
        .into_iter()
        .flatten()
        .filter(move |element| element_name(element) == Some(name))
        .filter_map(|element| element.get("value"))
}

/// Returns whether `audit` holds what the value `name` was filled with. A record
/// of FerroBRIDGE 0.0.43 or earlier names the value alone.
pub(super) fn holds_filled_value(audit: &Value, name: &str) -> bool {
    filled(audit, name).next().is_some()
}

/// Returns the name of the filled value `element` holds, `None` for an element
/// that holds none.
fn element_name(element: &Value) -> Option<&str> {
    text(element, "archetype_node_id").filter(|id| *id == FILLED_VALUE)?;
    text(element.get("name")?, "value")
}

/// Returns the text `value` holds under `member`.
fn text<'a>(value: &'a Value, member: &str) -> Option<&'a str> {
    value.get(member)?.as_str()
}

/// Returns `value` as a `DV_DATE_TIME`.
pub(super) fn date_time(value: &str) -> Value {
    json!({"_type": "DV_DATE_TIME", "value": value})
}

/// Names the time `name` in the `FEEDER_AUDIT` of `node` as filled with `value`
/// by `handling`, giving the node an audit when it has none. `originating` is
/// the system the content came from.
pub(super) fn record_time(
    node: &mut Map<String, Value>,
    (name, value): (&str, &str),
    handling: Handling<'_>,
    originating: &str,
) {
    let audit = node.entry(AUDIT).or_insert_with(|| {
        json!({
            "_type": "FEEDER_AUDIT",
            "originating_system_audit": {
                "_type": "FEEDER_AUDIT_DETAILS", "system_id": originating
            }
        })
    });
    handled(audit, handling);
    let element = element(name, date_time(value));
    record(audit, name, vec![element], handling.system_id);
}

/// Keeps `words`, in which somebody stated the time `name` of `node`, beside what
/// it is filled with ([`record_time`]).
pub(super) fn record_words(node: &mut Map<String, Value>, name: &str, words: &str) {
    let items = node
        .get_mut(AUDIT)
        .and_then(|audit| audit.get_mut(FEEDER)?.get_mut(DETAILS)?.get_mut("items"))
        .and_then(Value::as_array_mut);
    if let Some(items) = items {
        let words = json!({"_type": "DV_TEXT", "value": words});
        items.push(element(&format!("{name}{STATED_AS}"), words));
    }
}

/// Returns the words the mandatory time at the JSON pointer `time` of
/// `composition` was stated in, when no date could hold them.
///
/// A time somebody corrected since is stated as a date, so it has none.
#[must_use]
pub fn words_of<'a>(composition: &'a Value, time: &str) -> Option<&'a str> {
    let (holder, attribute) = time.rsplit_once('/')?;
    let audit = composition.pointer(holder)?.get(AUDIT)?;
    let held = text(composition.pointer(time)?, "value")?;
    let name = format!("/{attribute}");
    names_filled(audit, &name, held)
        .then(|| filled(audit, &format!("{name}{STATED_AS}")).next())
        .flatten()
        .and_then(|words| text(words, "value"))
}

/// Records in the audit of the composition `root` what its composer was filled
/// with, when that audit names it as filled.
pub(super) fn record_composer(root: &mut Value, handling: Handling<'_>) {
    if !root
        .get(AUDIT)
        .is_some_and(|audit| is_named(audit, COMPOSER))
    {
        return;
    }
    let Some(composer) = root.get("composer") else {
        return;
    };
    let name = text(composer, "name")
        .map(|name| element(COMPOSER_NAME, json!({"_type": "DV_TEXT", "value": name})));
    let identifiers = composer.get("identifiers").and_then(Value::as_array);
    let identifiers = identifiers.into_iter().flatten().cloned();
    let reference = reference(composer).map(|parts| {
        let mut identifier = Map::new();
        identifier.insert(String::from("_type"), json!("DV_IDENTIFIER"));
        for (member, part) in ["issuer", "id", "type"].into_iter().zip(parts) {
            if let Some(part) = part {
                identifier.insert(String::from(member), json!(part));
            }
        }
        element(COMPOSER_REFERENCE, Value::Object(identifier))
    });
    let elements = name
        .into_iter()
        .chain(identifiers.map(|identifier| element(COMPOSER_IDENTIFIERS, identifier)))
        .chain(reference)
        .collect();
    if let Some(audit) = root.get_mut(AUDIT) {
        handled(audit, handling);
        record(audit, COMPOSER, elements, handling.system_id);
    }
}

/// Makes the audit of `merged`, whose composer is that of `standing`, say of it
/// what the audit of `standing` says, unless `said`, the content that changed
/// it, states that very party.
///
/// A later version that keeps the composer and takes the audit of what changed
/// it would otherwise call a filled one stated. A composer `said` states is
/// stated from then on, so nothing marks it.
pub fn keep_composer(standing: &Value, said: &Value, merged: &mut Value) {
    let Some(audit) = merged.get_mut(AUDIT) else {
        return;
    };
    let filled = composer_is_filled(standing) && !states_composer_of(said, standing);
    let Some(stood) = standing.get(AUDIT).filter(|_| filled) else {
        forget(audit, COMPOSER);
        return;
    };
    let originating = stood.pointer("/originating_system_audit/system_id");
    let system = stood.pointer("/feeder_system_audit/system_id");
    let Some(system_id) = system.or(originating).and_then(Value::as_str) else {
        forget(audit, COMPOSER);
        return;
    };
    let elements = stood
        .pointer("/feeder_system_audit/other_details/items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|held| element_name(held).is_some_and(|name| is_of(name, COMPOSER)))
        .cloned()
        .collect();
    if let (Some(audit), Some(feeder)) = (audit.as_object_mut(), stood.get(FEEDER)) {
        audit.entry(FEEDER).or_insert_with(|| feeder.clone());
    }
    record(audit, COMPOSER, elements, system_id);
}

/// Returns whether the filled value `held` is `name` or a part of it.
fn is_of(held: &str, name: &str) -> bool {
    held.strip_prefix(name)
        .is_some_and(|part| part.is_empty() || part.starts_with('/'))
}

/// Returns the `ELEMENT` that says the value `name` was filled with `value`.
fn element(name: &str, value: Value) -> Value {
    let mut element = json!({
        "_type": "ELEMENT",
        "archetype_node_id": FILLED_VALUE,
        "name": {"_type": "DV_TEXT", "value": name}
    });
    if let Some(members) = element.as_object_mut() {
        members.insert(String::from("value"), value);
    }
    element
}

/// Gives `audit` what says that `handling` handled the content, when it has
/// none.
fn handled(audit: &mut Value, handling: Handling<'_>) {
    if let Some(audit) = audit.as_object_mut() {
        audit.entry(FEEDER).or_insert_with(|| {
            json!({
                "_type": "FEEDER_AUDIT_DETAILS",
                "system_id": handling.system_id,
                "time": date_time(handling.at)
            })
        });
    }
}

/// Names `name` in `audit` as filled by `system_id`, with `elements` as what it
/// was filled with.
fn record(audit: &mut Value, name: &str, elements: Vec<Value>, system_id: &str) {
    let named = is_named(audit, name);
    drop_elements(audit, name);
    let Some(audit) = audit.as_object_mut() else {
        return;
    };
    if !named
        && let Some(items) = audit
            .entry(ITEMS)
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
    {
        items.push(json!({
            "_type": "DV_IDENTIFIER", "issuer": system_id, "id": name, "type": DEFAULTED
        }));
    }
    if elements.is_empty() {
        return;
    }
    let Some(feeder) = audit.get_mut(FEEDER).and_then(Value::as_object_mut) else {
        return;
    };
    let tree = feeder.entry(DETAILS).or_insert_with(|| {
        json!({
            "_type": "ITEM_TREE",
            "archetype_node_id": TREE,
            "name": {"_type": "DV_TEXT", "value": FILLED},
            "items": []
        })
    });
    if let Some(items) = tree.get_mut("items").and_then(Value::as_array_mut) {
        items.extend(elements);
    }
}

/// Takes out of `audit` what says that `name` was filled.
pub(super) fn forget(audit: &mut Value, name: &str) {
    drop_elements(audit, name);
    let Some(audit) = audit.as_object_mut() else {
        return;
    };
    if let Some(items) = audit.get_mut(ITEMS).and_then(Value::as_array_mut) {
        items.retain(|item| text(item, "id") != Some(name));
        if items.is_empty() {
            audit.remove(ITEMS);
        }
    }
}

/// Takes the elements that hold the filled value `name` out of `audit`, and the
/// tree they stand in when nothing else does.
fn drop_elements(audit: &mut Value, name: &str) {
    let Some(feeder) = audit.get_mut(FEEDER).and_then(Value::as_object_mut) else {
        return;
    };
    let Some(items) = feeder
        .get_mut(DETAILS)
        .and_then(|details| details.get_mut("items")?.as_array_mut())
    else {
        return;
    };
    items.retain(|held| !element_name(held).is_some_and(|held| is_of(held, name)));
    if items.is_empty() {
        feeder.remove(DETAILS);
    }
}

/// Takes the time of handling out of `audit`.
pub(super) fn forget_handling(audit: &mut Value) {
    if let Some(feeder) = audit.get_mut(FEEDER).and_then(Value::as_object_mut) {
        feeder.remove("time");
    }
}

/// Returns `composition` without the time it was handled at and without what its
/// composer was filled with.
///
/// Neither is content: a resource sent again is handled at another time, and a
/// release up to 0.0.43 recorded neither. That nobody stated the composer is
/// content and stays, so a resource that now states the filled party differs.
#[must_use]
pub fn unhandled(mut composition: Value) -> Value {
    if let Some(audit) = composition.get_mut(AUDIT) {
        drop_elements(audit, COMPOSER);
        forget_handling(audit);
    }
    composition
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use serde_json::json;

    use super::COMPOSER;
    use super::Handling;
    use super::composer_is_filled;
    use super::is_named;
    use super::keep_composer;
    use super::names_filled;
    use super::record_composer;
    use super::record_time;
    use super::record_words;
    use super::unhandled;
    use super::words_of;

    #[test]
    fn the_words_of_a_time_stand_beside_it_until_somebody_states_a_date() {
        let mut node = serde_json::Map::new();
        node.insert(String::from("time"), super::date_time(FILLED_WITH));
        record_time(&mut node, ("/time", FILLED_WITH), BRIDGE, "sender");
        record_words(&mut node, "/time", "as a child");
        let mut composition = json!({"content": [node]});
        assert_eq!(
            words_of(&composition, "/content/0/time"),
            Some("as a child")
        );
        composition["content"][0]["time"]["value"] = json!("1990-05-01");
        assert_eq!(words_of(&composition, "/content/0/time"), None);
        super::forget(&mut composition["content"][0]["feeder_audit"], "/time");
        assert!(!composition.to_string().contains("as a child"));
    }

    /// The time the bridge handled the content at.
    const HANDLED: &str = "2026-09-25T11:00:00Z";
    /// The time a value was filled with.
    const FILLED_WITH: &str = "2026-09-25T10:30:00Z";
    /// The bridge at that time.
    const BRIDGE: Handling<'static> = Handling {
        system_id: "bridge",
        at: HANDLED,
    };

    /// The party of a caller's token.
    fn caller(id: &str) -> Value {
        json!({
            "_type": "PARTY_IDENTIFIED",
            "name": "A. Caller",
            "identifiers": [{"_type": "DV_IDENTIFIER", "issuer": "clinic", "id": id, "type": "device"}]
        })
    }

    /// A composition by `composer` whose audit names it as filled, the way a
    /// release up to 0.0.43 stored it.
    fn earlier(composer: &Value) -> Value {
        json!({
            "_type": "COMPOSITION",
            "composer": composer,
            "feeder_audit": {
                "_type": "FEEDER_AUDIT",
                "originating_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "sender"},
                "feeder_system_item_ids": [
                    {"_type": "DV_IDENTIFIER", "issuer": "bridge", "id": COMPOSER, "type": "defaulted"}
                ],
                "feeder_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "bridge"}
            }
        })
    }

    /// The same composition with what its composer was filled with.
    fn recorded(composer: &Value) -> Value {
        let mut value = earlier(composer);
        value["feeder_audit"]["feeder_system_audit"]["time"] = super::date_time(HANDLED);
        record_composer(&mut value, BRIDGE);
        value
    }

    #[test]
    fn a_filled_time_stands_beside_the_time_of_handling() {
        let mut node = serde_json::Map::new();
        record_time(&mut node, ("/time", FILLED_WITH), BRIDGE, "sender");
        assert_eq!(
            json!({
                "_type": "FEEDER_AUDIT",
                "originating_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "sender"},
                "feeder_system_item_ids": [
                    {"_type": "DV_IDENTIFIER", "issuer": "bridge", "id": "/time", "type": "defaulted"}
                ],
                "feeder_system_audit": {
                    "_type": "FEEDER_AUDIT_DETAILS",
                    "system_id": "bridge",
                    "time": {"_type": "DV_DATE_TIME", "value": HANDLED},
                    "other_details": {
                        "_type": "ITEM_TREE",
                        "archetype_node_id": "at0000",
                        "name": {
                            "_type": "DV_TEXT",
                            "value": "Values nobody stated, as they were filled in"
                        },
                        "items": [{
                            "_type": "ELEMENT",
                            "archetype_node_id": "at0002",
                            "name": {"_type": "DV_TEXT", "value": "/time"},
                            "value": {"_type": "DV_DATE_TIME", "value": FILLED_WITH}
                        }]
                    }
                }
            }),
            node["feeder_audit"]
        );
        let audit = &node["feeder_audit"];
        assert!(names_filled(audit, "/time", FILLED_WITH));
        assert!(
            !names_filled(audit, "/time", HANDLED),
            "the time of handling says nothing about the value"
        );
        assert!(!names_filled(audit, "/origin", FILLED_WITH));
    }

    #[test]
    fn a_time_recorded_twice_holds_the_last_value() {
        let mut node = serde_json::Map::new();
        for value in [HANDLED, FILLED_WITH] {
            record_time(&mut node, ("/time", value), BRIDGE, "sender");
        }
        let audit = &node["feeder_audit"];
        assert!(names_filled(audit, "/time", FILLED_WITH));
        assert!(!names_filled(audit, "/time", HANDLED));
        assert_eq!(
            1,
            audit["feeder_system_item_ids"]
                .as_array()
                .map_or(0, Vec::len)
        );
    }

    #[test]
    fn a_composer_is_filled_while_it_is_the_one_that_was_filled_in() {
        for composer in [
            caller("machine-1"),
            json!({"_type": "PARTY_IDENTIFIED", "name": "FerroBRIDGE"}),
        ] {
            assert!(composer_is_filled(&recorded(&composer)), "{composer}");
        }
    }

    #[test]
    fn a_composer_corrected_since_is_stated() {
        let mut renamed = recorded(&caller("machine-1"));
        renamed["composer"]["name"] = json!("Dr. Invented");
        let mut other = recorded(&caller("machine-1"));
        other["composer"]["identifiers"][0]["id"] = json!("dr-1");
        let mut identified = recorded(&json!({"_type": "PARTY_IDENTIFIED", "name": "A. Caller"}));
        identified["composer"] = caller("dr-1");
        for corrected in [renamed, other, identified] {
            assert!(!composer_is_filled(&corrected), "{corrected}");
        }
    }

    #[test]
    fn a_composer_the_audit_does_not_list_is_stated() {
        let mut value = recorded(&caller("dr-1"));
        value["feeder_audit"]["feeder_system_item_ids"] = json!([]);
        assert!(!composer_is_filled(&value));
        value["feeder_audit"] = Value::Null;
        assert!(!composer_is_filled(&value));
    }

    #[test]
    fn a_composer_an_earlier_release_lists_is_no_author() {
        assert!(composer_is_filled(&earlier(&caller("dr-1"))));
    }

    #[test]
    fn a_kept_composer_stays_filled_under_the_audit_of_a_later_message() {
        for standing in [
            recorded(&caller("machine-1")),
            earlier(&caller("machine-1")),
        ] {
            let mut merged = recorded(&caller("machine-2"));
            merged["composer"] = standing["composer"].clone();
            assert!(!composer_is_filled(&merged));
            let said = recorded(&caller("machine-2"));
            keep_composer(&standing, &said, &mut merged);
            assert!(composer_is_filled(&merged), "{merged}");
        }
    }

    /// The composition of `composer` as a message that states them maps to.
    fn stated(composer: &Value) -> Value {
        let mut value = recorded(composer);
        super::forget(&mut value["feeder_audit"], COMPOSER);
        value
    }

    /// A composer with an external reference beside the name.
    fn referred(id: &str) -> Value {
        json!({
            "_type": "PARTY_IDENTIFIED",
            "name": "Dana Doctor",
            "external_ref": {
                "_type": "PARTY_REF", "type": "PERSON", "namespace": "NORTHLAB",
                "id": {"_type": "GENERIC_ID", "value": id, "scheme": "XCN"}
            }
        })
    }

    #[test]
    fn a_kept_composer_the_later_message_states_is_no_longer_marked() {
        for composer in [caller("dr-1"), referred("DR-1")] {
            for standing in [recorded(&composer), earlier(&composer)] {
                let said = stated(&composer);
                let mut merged = said.clone();
                keep_composer(&standing, &said, &mut merged);
                assert!(!composer_is_filled(&merged), "{merged}");
                assert!(!is_named(&merged["feeder_audit"], COMPOSER));
            }
        }
    }

    #[test]
    fn a_kept_composer_stays_filled_when_the_later_message_states_another() {
        for (stood, other) in [
            (caller("dr-1"), caller("dr-2")),
            (referred("DR-1"), referred("DR-2")),
        ] {
            let standing = recorded(&stood);
            let said = stated(&other);
            let mut merged = said.clone();
            merged["composer"] = stood;
            keep_composer(&standing, &said, &mut merged);
            assert!(composer_is_filled(&merged), "{merged}");
        }
    }

    #[test]
    fn an_external_reference_is_recorded_and_one_added_since_is_a_correction() {
        let filled = recorded(&referred("DR-1"));
        assert!(composer_is_filled(&filled), "{filled}");
        let held = &filled["feeder_audit"]["feeder_system_audit"]["other_details"]["items"][1];
        assert_eq!("/composer/external_ref", held["name"]["value"]);
        assert_eq!(
            json!({"_type": "DV_IDENTIFIER", "issuer": "NORTHLAB", "id": "DR-1", "type": "XCN"}),
            held["value"]
        );
        let mut added = recorded(&caller("dr-1"));
        added["composer"]["external_ref"] = referred("DR-1")["external_ref"].clone();
        let mut changed = recorded(&referred("DR-1"));
        changed["composer"]["external_ref"]["id"]["value"] = json!("DR-2");
        let mut removed = recorded(&referred("DR-1"));
        removed["composer"]["external_ref"] = Value::Null;
        for corrected in [added, changed, removed] {
            assert!(!composer_is_filled(&corrected), "{corrected}");
        }
    }

    #[test]
    fn a_composition_that_now_states_the_filled_composer_is_another_one() {
        let composer = caller("dr-1");
        for standing in [recorded(&composer), earlier(&composer)] {
            assert_ne!(unhandled(standing), unhandled(stated(&composer)));
        }
    }

    #[test]
    fn a_kept_composer_stays_stated_under_the_audit_of_a_later_message() {
        let mut standing = earlier(&caller("dr-1"));
        standing["feeder_audit"]["feeder_system_item_ids"] = json!([]);
        let mut merged = recorded(&caller("dr-1"));
        assert!(composer_is_filled(&merged));
        let said = merged.clone();
        keep_composer(&standing, &said, &mut merged);
        assert!(!composer_is_filled(&merged));
        assert!(!is_named(&merged["feeder_audit"], COMPOSER));
    }

    #[test]
    fn a_composition_sent_again_is_the_one_an_earlier_release_stored() {
        let composer = caller("machine-1");
        assert_ne!(earlier(&composer), recorded(&composer));
        assert_eq!(
            unhandled(earlier(&composer)),
            unhandled(recorded(&composer))
        );
    }
}
