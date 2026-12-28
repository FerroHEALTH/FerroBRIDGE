// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The results that stand together ([`Blocks`]) as the Bundle of a message holds them.
//!
//! While a message is settled its report lists every result beside the others. For the
//! record each block becomes an `Observation` that lists its results (R4
//! `Observation.hasMember`), which the mapping stores as one event. A block of one
//! organism carries the test of that organism, and one whose organism nobody named says
//! that by its `dataAbsentReason`. No specification governs this form: our own design
//! (#3228).

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use uuid::Uuid;

use super::blocks::Blocks;
use super::correction::bundle::{of_kind, paired};
use super::remarks;

/// The elements of a report that say when its results were measured, and that nobody said.
const OF_THE_TIME: [&str; 3] = ["effectiveDateTime", "_effectiveDateTime", "effectivePeriod"];

/// The results of one block.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Panel {
    /// Whether they are of one organism, which is the first of them.
    is_sure: bool,
    /// The `fullUrl` of each.
    results: Vec<String>,
}

/// The blocks of a message and what a reader is told of its results, by their `fullUrl`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::hl7v2) struct Panels {
    /// The blocks.
    panels: Vec<Panel>,
    /// The words that stand beside a result.
    words: BTreeMap<String, String>,
}

impl Panels {
    /// Returns the blocks of `message` with their entries in `bundle`, which the maps made
    /// of it; `None` when it has some and which entry is which is not certain.
    pub(in crate::hl7v2) fn of(message: &Message, bundle: &Value) -> Option<Self> {
        let blocks = Blocks::of(message);
        if blocks.is_empty() {
            return Some(Self::default());
        }
        let results = of_kind(bundle, "Observation");
        let pairs = paired(message, &results)?;
        let url = |place: usize| {
            let entry = (*pairs.get(place.checked_sub(1)?)?)?;
            Some(entry.1.to_owned())
        };
        let mut panels: BTreeMap<(usize, &str, bool), Panel> = BTreeMap::new();
        for (place, placed) in &blocks.placed {
            let order = blocks.orders.get(place).copied().unwrap_or_default();
            if let Some(url) = url(*place) {
                let key = (order, placed.group.as_str(), placed.is_sure);
                let panel = panels.entry(key).or_insert_with(|| Panel {
                    is_sure: placed.is_sure,
                    results: Vec::new(),
                });
                panel.results.push(url);
            }
        }
        let words = blocks.words.iter();
        Some(Self {
            panels: panels.into_values().collect(),
            words: words
                .filter_map(|(place, words)| Some((url(*place)?, words.clone())))
                .collect(),
        })
    }

    /// Whether every result stands in the report itself, and nothing is said of one.
    pub(in crate::hl7v2) fn is_empty(&self) -> bool {
        self.panels.is_empty() && self.words.is_empty()
    }

    /// Gives `bundle` an `Observation` for each block of each of its reports, which that
    /// report lists in the place of the results.
    pub(in crate::hl7v2) fn state(&self, bundle: &mut Value) {
        let Value::Object(document) = bundle else {
            return;
        };
        let Some(Value::Array(entries)) = document.get_mut("entry") else {
            return;
        };
        let mut codes: BTreeMap<String, Value> = BTreeMap::new();
        for entry in entries.iter_mut() {
            let Some((url, resource)) = parts(entry) else {
                continue;
            };
            if let Some(words) = self.words.get(&url) {
                remarks::add(resource, words);
            }
            if let Some(code) = resource.get("code") {
                codes.insert(url, code.clone());
            }
        }
        let mut added = Vec::new();
        for entry in entries.iter_mut() {
            let Some((url, report)) = parts(entry) else {
                continue;
            };
            if report.get("resourceType").and_then(Value::as_str) != Some("DiagnosticReport") {
                continue;
            }
            for (index, panel) in self.panels.iter().enumerate() {
                let Some(listed) = taken(report, panel, &format!("{url}#panel-{index}")) else {
                    continue;
                };
                let (own, members) = listed;
                let named = if panel.is_sure {
                    panel
                        .results
                        .first()
                        .and_then(|head| codes.get(head))
                        .cloned()
                } else {
                    report.get("code").cloned()
                };
                added.push(entry_of(
                    own,
                    panel_of(report, (panel.is_sure, named), members),
                ));
            }
        }
        entries.extend(added);
    }
}

/// Returns the `fullUrl` and the resource of `entry`.
fn parts(entry: &mut Value) -> Option<(String, &mut BTreeMap<String, Value>)> {
    let Value::Object(entry) = entry else {
        return None;
    };
    let url = entry.get("fullUrl")?.as_str()?.to_owned();
    match entry.get_mut("resource") {
        Some(Value::Object(resource)) => Some((url, resource)),
        _ => None,
    }
}

/// Has `report` list the block `name` where the first result of `panel` stood, and returns
/// the `fullUrl` of that with the references it takes; `None` when it lists none of them.
fn taken(
    report: &mut BTreeMap<String, Value>,
    panel: &Panel,
    name: &str,
) -> Option<(String, Vec<Value>)> {
    let Some(Value::Array(results)) = report.get_mut("result") else {
        return None;
    };
    let own: BTreeSet<&str> = panel.results.iter().map(String::as_str).collect();
    let is_own = |result: &Value| {
        let url = result.get("reference").and_then(Value::as_str);
        url.is_some_and(|url| own.contains(url))
    };
    let first = results.iter().position(is_own)?;
    let members: Vec<Value> = results.extract_if(.., |one| is_own(one)).collect();
    let url = Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes());
    let url = format!("urn:uuid:{}", url.hyphenated());
    results.insert(first, object([("reference", Value::String(url.clone()))]));
    Some((url, members))
}

/// Returns the `Observation` that lists `members`, at the time of `report`.
fn panel_of(
    report: &BTreeMap<String, Value>,
    (is_sure, code): (bool, Option<Value>),
    members: Vec<Value>,
) -> Value {
    let text = |value: &str| Value::String(value.to_owned());
    let mut panel = BTreeMap::from([
        (String::from("resourceType"), text("Observation")),
        (String::from("status"), text("unknown")),
        (String::from("hasMember"), Value::Array(members)),
    ]);
    panel.extend(code.map(|code| (String::from("code"), code)));
    let time = OF_THE_TIME.iter();
    panel.extend(time.filter_map(|name| Some(((*name).to_owned(), report.get(*name)?.clone()))));
    if !is_sure {
        let system = "http://terminology.hl7.org/CodeSystem/data-absent-reason";
        let coding = object([("system", text(system)), ("code", text("unknown"))]);
        let reason = object([("coding", Value::Array(vec![coding]))]);
        panel.insert(String::from("dataAbsentReason"), reason);
    }
    Value::Object(panel)
}

/// Returns the entry of `resource` at `url`.
fn entry_of(url: String, resource: Value) -> Value {
    object([("fullUrl", Value::String(url)), ("resource", resource)])
}

/// Returns the JSON object of `members`.
fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let members = members.map(|(name, value)| (name.to_owned(), value));
    Value::Object(BTreeMap::from(members))
}

/// Returns where `message` first has a block whose entries in `bundle` are not certain, so
/// that the record could not show it.
pub(super) fn unplaced(message: &Message, bundle: &Value) -> Option<Location> {
    if Panels::of(message, bundle).is_some() {
        return None;
    }
    let blocks = Blocks::of(message);
    let first = blocks.words.keys().chain(blocks.placed.keys()).min()?;
    Some(Location::segment("OBX", *first).with_field(4))
}
