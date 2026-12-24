// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whether two entries of a record are one entry held twice.

use std::collections::BTreeMap;

use serde_json::Value;

/// The entries listed so far, by what identifies each.
#[derive(Default)]
pub(super) struct Listed<'a> {
    held: BTreeMap<Vec<&'a str>, Vec<&'a Value>>,
}

impl<'a> Listed<'a> {
    /// Adds `entry`; `false` when an entry with the same identity and the
    /// same content is listed already.
    pub(super) fn add(&mut self, entry: &'a Value) -> bool {
        let identities = identities(entry);
        let repeated = identities.iter().any(|identity| {
            self.held
                .get(identity)
                .is_some_and(|held| held.iter().any(|other| same_content(entry, other)))
        });
        if repeated {
            return false;
        }
        for identity in identities {
            self.held.entry(identity).or_default().push(entry);
        }
        true
    }
}

/// What identifies `entry` beyond the composition that holds it: its own uid,
/// and each identifier its originating system gave the item.
// NOTE: RM Release-1.1.0 LOCATABLE.uid is the "globally unique object identifier for root points of archetyped
// structures"; FEEDER_AUDIT.originating_system_item_ids are "used for the item in the originating system".
fn identities(entry: &Value) -> Vec<Vec<&str>> {
    fn text<'v>(node: &'v Value, pointer: &str) -> Option<&'v str> {
        node.pointer(pointer)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    }
    let mut found = Vec::new();
    if let Some(uid) = text(entry, "/uid/value") {
        found.push(vec!["uid", uid]);
    }
    let system = text(entry, "/feeder_audit/originating_system_audit/system_id");
    let items = entry
        .pointer("/feeder_audit/originating_system_item_ids")
        .and_then(Value::as_array);
    if let (Some(system), Some(items)) = (system, items) {
        found.extend(items.iter().filter_map(|item| {
            let id = text(item, "/id")?;
            let part = |pointer| text(item, pointer).unwrap_or_default();
            Some(vec![
                "item",
                system,
                part("/issuer"),
                part("/assigner"),
                part("/type"),
                id,
            ])
        }));
    }
    found
}

/// Whether `left` and `right` record the same, leaving out what says where an
/// entry came from.
fn same_content(left: &Value, right: &Value) -> bool {
    let (Some(left), Some(right)) = (left.as_object(), right.as_object()) else {
        return false;
    };
    let recorded = |key: &str| !matches!(key, "uid" | "feeder_audit" | "links");
    left.keys().filter(|key| recorded(key)).count()
        == right.keys().filter(|key| recorded(key)).count()
        && left
            .iter()
            .filter(|(key, _)| recorded(key))
            .all(|(key, value)| right.get(key) == Some(value))
}
