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

use super::blocks::{Blocks, words_of, words_of_number};
use super::correction::bundle::{Entry, is_of, of_kind, paired};
use super::correction::read::codes;
use super::groups::ambiguous;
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
    blocks: Vec<Panel>,
    /// The words that stand beside a result.
    words: BTreeMap<String, String>,
    /// The sub-ID that stands beside an organism.
    numbers: BTreeMap<String, String>,
    /// The results whose organism nobody named, by the place of their OBR.
    unsaid: BTreeMap<usize, Vec<String>>,
}

impl Panels {
    /// Returns the blocks of `message` with their entries in `bundle`, which the maps made
    /// of it; `None` when one of its tests stands in two groups and which entry is which is
    /// not certain.
    ///
    /// Any other message whose entries are not certain has no block, and each result that can
    /// be of several organisms says so.
    pub(in crate::hl7v2) fn of(message: &Message, bundle: &Value) -> Option<Self> {
        let blocks = Blocks::of(message);
        if blocks.is_empty() {
            return Some(Self::default());
        }
        let results = of_kind(bundle, "Observation");
        let Some(pairs) = paired(message, &results) else {
            return ambiguous(message)
                .is_none()
                .then(|| Self::unpaired(message, &blocks, &results));
        };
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
        let mut unsaid: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for place in blocks.words.keys() {
            if let (Some(order), Some(url)) = (blocks.orders.get(place), url(*place)) {
                unsaid.entry(*order).or_default().push(url);
            }
        }
        let beside = |said: &BTreeMap<usize, String>| {
            let said = said.iter();
            said.filter_map(|(place, text)| Some((url(*place)?, text.clone())))
                .collect()
        };
        Some(Self {
            blocks: panels.into_values().collect(),
            words: beside(&blocks.words),
            numbers: beside(&blocks.numbers),
            unsaid,
        })
    }

    /// Returns what a reader is told of each of `results`, whose segments in `message` are not
    /// certain: the words of the one segment it can be of, and those of no sub-ID beside several.
    fn unpaired(message: &Message, blocks: &Blocks, results: &[Entry<'_>]) -> Self {
        let codes = codes(message);
        let told = |resource: &Value| {
            let of = (1_usize..)
                .zip(&codes)
                .filter(|(_, code)| is_of(resource, code));
            let said: BTreeSet<Option<&str>> = of
                .map(|(place, _)| blocks.words.get(&place).map(String::as_str))
                .collect();
            match said.iter().collect::<Vec<_>>().as_slice() {
                [] | [None] => None,
                [Some(words)] => Some((*words).to_owned()),
                _ => Some(words_of("")),
            }
        };
        let words = results.iter();
        let words =
            words.filter_map(|(_, url, resource)| Some(((*url).to_owned(), told(resource)?)));
        Self {
            words: words.collect(),
            ..Self::default()
        }
    }

    /// Leaves out what a reader is told of the results at `urls`, whose organism the record
    /// knows.
    pub(in crate::hl7v2) fn forget(&mut self, urls: &[String]) {
        self.words.retain(|url, _| !urls.contains(url));
    }

    /// Has the organism at `urls` say that it was sent with the sub-ID `id`.
    pub(in crate::hl7v2) fn number(&mut self, urls: &[String], id: &str) {
        let numbers = urls.iter().map(|url| (url.clone(), id.to_owned()));
        self.numbers.extend(numbers);
    }

    /// Has the results at `urls`, which are no organism, say no sub-ID.
    pub(in crate::hl7v2) fn unnumber(&mut self, urls: &[String]) {
        self.numbers.retain(|url, _| !urls.contains(url));
    }

    /// Returns the place of each OBR whose results did not name their organism and are stored
    /// with it all the same, since the record knows it.
    pub(in crate::hl7v2) fn tied(&self) -> BTreeSet<usize> {
        let orders = self.unsaid.iter();
        let tied = orders.filter(|(_, urls)| urls.iter().all(|url| !self.words.contains_key(url)));
        tied.map(|(order, _)| *order).collect()
    }

    /// Whether every result stands in the report itself, and nothing is said of one.
    pub(in crate::hl7v2) fn is_empty(&self) -> bool {
        self.blocks.is_empty() && self.words.is_empty() && self.numbers.is_empty()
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
            if let Some(id) = self.numbers.get(&url) {
                remarks::add(resource, &words_of_number(id));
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
            for (index, panel) in self.blocks.iter().enumerate() {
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

/// Returns where `message` first has a block of a test that stands in two groups, whose entries
/// in `bundle` are not certain, so that the record could not show it.
pub(super) fn unplaced(message: &Message, bundle: &Value) -> Option<Location> {
    if Panels::of(message, bundle).is_some() {
        return None;
    }
    let blocks = Blocks::of(message);
    let first = blocks.words.keys().chain(blocks.placed.keys()).min()?;
    Some(Location::segment("OBX", *first).with_field(4))
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;
    use fhir_types::codec::Value;

    use super::{Panels, unplaced};

    /// The blocks of a culture of `lines`, and whether it is refused, when the maps made an
    /// entry of each of `kept`.
    fn of(lines: &[&str], kept: &[&str]) -> (Option<Panels>, bool) {
        let head =
            "MSH|^~\\&|LAB|NORTHLAB|||20260925||ORU^R01|1|P|2.5.1\rOBR|1|P|F|600-7^Culture^LN";
        let lines = lines.join("\r");
        let lexed = lex(&format!("{head}\r{lines}\r"), Charset::Ascii).expect("it lexes");
        let entries: Vec<String> = (1..)
            .zip(kept)
            .map(|(place, code)| {
                format!(
                    r#"{{"fullUrl":"urn:{place}","resource":{{"resourceType":"Observation","code":{{"coding":[{{"code":"{code}"}}]}}}}}}"#
                )
            })
            .collect();
        let bundle: Value =
            serde_json::from_str(&format!(r#"{{"entry":[{}]}}"#, entries.join(",")))
                .expect("the Bundle is JSON");
        let is_refused = unplaced(&lexed.message, &bundle).is_some();
        (Panels::of(&lexed.message, &bundle), is_refused)
    }

    // A text of several lines (OBX-3 and OBX-4 the same) has one entry, which holds them all.
    #[test]
    fn a_text_of_several_lines_stands_once_beside_its_organism() {
        let lines = [
            "OBX|1|ST|600-7^Organism^LN|1|A||||||F",
            "OBX|2|FT|8251-1^Comment^LN|1|A first line of the synthetic comment||||||F",
            "OBX|3|FT|8251-1^Comment^LN|1|and a second line of that same comment||||||F",
            "OBX|4|ST|185-9^Ciprofloxacin^LN|1|S||||||F",
            "OBX|5|ST|600-7^Organism^LN|2|B||||||F",
            "OBX|6|ST|185-9^Ciprofloxacin^LN|2|R||||||F",
        ];
        let kept = ["600-7", "8251-1", "185-9", "600-7", "185-9"];
        let (panels, is_refused) = of(&lines, &kept);
        assert!(!is_refused);
        let blocks = panels.expect("the entries are certain").blocks;
        let blocks: Vec<Vec<String>> = blocks.into_iter().map(|one| one.results).collect();
        assert_eq!(
            vec![vec!["urn:1", "urn:2", "urn:3"], vec!["urn:4", "urn:5"]],
            blocks
        );
    }

    // A culture that v0.0.47 stores stays stored.
    #[test]
    fn a_flat_culture_with_uncertain_entries_is_kept_with_the_words_on_each_result() {
        let lines = [
            "OBX|1|ST|600-7^Organism^LN||A||||||F",
            "OBX|2|ST|185-9^Ciprofloxacin^LN||S||||||F",
            "OBX|3|ST|600-7^Organism^LN||B||||||F",
            "OBX|4|ST|185-9^Ciprofloxacin^LN||R||||||F",
        ];
        let (panels, is_refused) = of(&lines, &["600-7", "185-9"]);
        assert!(!is_refused, "it is stored");
        let panels = panels.expect("it is stored");
        assert!(panels.blocks.is_empty(), "no block: {panels:?}");
        assert_eq!(2, panels.words.len(), "{panels:?}");
        let mut words = panels.words.values();
        assert!(
            words.all(|one| one.contains("more than one organism")),
            "{panels:?}"
        );
    }

    #[test]
    fn a_culture_of_two_groups_with_uncertain_entries_is_refused() {
        let lines = [
            "OBX|1|ST|600-7^Organism^LN|1|A||||||F",
            "OBX|2|ST|185-9^Ciprofloxacin^LN|1|S||||||F",
            "OBX|3|ST|600-7^Organism^LN|2|B||||||F",
            "OBX|4|ST|185-9^Ciprofloxacin^LN|2|R||||||F",
        ];
        assert_eq!((None, true), of(&lines, &["600-7", "185-9"]));
    }

    #[test]
    fn one_organism_with_uncertain_entries_is_stored_as_one_list() {
        let lines = [
            "OBX|1|ST|600-7^Organism^LN|1|A||||||F",
            "OBX|2|ST|185-9^Ciprofloxacin^LN|1|S||||||F",
            "OBX|3|NM|6690-2^Leucocytes^LN|2|9||||||F",
            "OBX|4|NM|6690-2^Leucocytes^LN|3|8||||||F",
        ];
        let kept = ["600-7", "185-9", "6690-2"];
        assert_eq!((Some(Panels::default()), false), of(&lines, &kept));
    }
}
