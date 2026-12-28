// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What names an analyte or a specimen of a laboratory report, or a medicine of
//! an order, in an id.
//!
//! Both are clusters with no name of their own in openEHR but their place in
//! the list, and a new version of the report may take one away or put one
//! before it. An id made of the place would then come to mean another one, and
//! an id made of all they hold ([`super::parts`]) would be lost with every
//! corrected value. So the id of one that stands alone, no other in the report
//! being identified alike, is made of what identifies it:
//!
//! - a specimen by the identifiers it carries, and by its type, the site it was
//!   taken from and the time it was collected where it has none
//! - an analyte by its code, or its name where it has no code, and the specimen
//!   it belongs to: the one it names itself, or else those of its event
//! - one that states none of these by all it holds, as any other part
//! - an event of a report, which a panel is made of, by its test name and its
//!   specimens, as an analyte is
//!
//! Of those identified alike, as three glucose values of one test, nothing in
//! the record says which one a later version holds: a laboratory may send them
//! in another order, correct one or leave one out. So each is made of all it
//! holds with the time of its event, as the medicines of an order are, and an
//! id is found while what it named stands unchanged, and never means another.
//! Only those that hold the same at the same time are numbered.
//!
//! The id of one that stands alone names the one of its code and specimen, in
//! each version that holds one. A version that holds another repeat there, in
//! place of the one before, gives it the same id, since the record does not
//! tell a corrected result from a replaced one.
//!
//! A medicine of an order that has several is an activity of
//! `INSTRUCTION.medication_order`, and is named in the same way: by the item
//! ordered, its code with its words, and the identifiers the order states, or
//! else the `uid` of the order. Its id stays when its dose is changed or it is stopped, and goes with it when it is
//! taken out. An order of one medicine is named by its entry, as any other part
//! that stands alone ([`super::parts`]), and gives no name here.
//!
//! The names hold for the part of the composition that is read: one entry of
//! it for what the mapping of a report creates, whose ids hold the path of the
//! report too, and all of it for a context that starts at the cluster.
//! FHIRconnect v1.0.0 asks that an exported id "must remain the same"
//! (`engine/id-management.adoc`) and is silent on the parts of an entry: our
//! own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition of any template is read as canonical JSON, which no one model types"
)]

use std::collections::BTreeMap;

use serde_json::Value;

use crate::engine::identity::base32;
use crate::engine::seam::identity::FramedDigest;

/// The archetype of an analyte, less its version.
pub(super) const ANALYTE: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte";

/// The archetype of a specimen, less its version.
const SPECIMEN: &str = "openEHR-EHR-CLUSTER.specimen";

/// The archetype of an order of medicines, less its version.
const ORDER: &str = "openEHR-EHR-INSTRUCTION.medication_order";

/// The archetype of a laboratory result, less its version.
pub(super) const RESULT: &str = "openEHR-EHR-OBSERVATION.laboratory_test_result";

/// The attributes of the openEHR RM that hold the structure of a composition,
/// down to its clusters.
const STRUCTURE: [&str; 11] = [
    "context",
    "other_context",
    "content",
    "activities",
    "description",
    "data",
    "events",
    "state",
    "protocol",
    "items",
    "item",
];

/// What stands in an id for one analyte, specimen or medicine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Name {
    /// The digest of what identifies it, or of all it holds where another one is
    /// identified alike.
    pub(super) digest: String,
    /// Its order among those of the same digest, from 1.
    pub(super) order: u32,
    /// How many have the same digest.
    pub(super) among: u32,
}

impl Name {
    /// Returns the name in the place of an entry path, for a context that
    /// starts at the analyte or the specimen itself.
    pub(super) fn as_path(&self) -> String {
        format!("identified/{}/{}/{}", self.digest, self.order, self.among)
    }
}

/// The names of the analytes, specimens, events of reports and medicines of a
/// composition, or of one entry of it, by the JSON pointer each is at.
#[derive(Debug, Clone, Default)]
pub(super) struct Names(BTreeMap<String, Name>);

impl Names {
    /// Names every analyte, specimen, event of a report and medicine `document`
    /// holds at the JSON pointer `scope` or below it.
    pub(super) fn below(document: &Value, scope: &str) -> Self {
        let mut held = Held::default();
        if let Some(value) = document.pointer(scope) {
            walk(value, (&[], None), scope, &mut held);
        }
        let mut names = Self::default();
        names.add(held.clusters);
        // A medicine is told from the others of its own order.
        for order in held.orders {
            names.add(order);
        }
        names
    }

    /// Names each of `found`, which are told from each other.
    fn add(&mut self, found: Vec<Found<'_>>) {
        let mut alike: BTreeMap<String, u32> = BTreeMap::new();
        for one in &found {
            let count = alike.entry(one.identity.clone()).or_insert(0);
            *count = count.saturating_add(1);
        }
        let mut among: BTreeMap<String, u32> = BTreeMap::new();
        let mut named = Vec::with_capacity(found.len());
        for one in found {
            let alone = alike.get(&one.identity) == Some(&1);
            let digest = if alone { one.identity } else { one.content() };
            let pointer = one.pointer;
            let order = among.entry(digest.clone()).or_insert(0);
            *order = order.saturating_add(1);
            named.push((pointer, digest, *order));
        }
        self.0
            .extend(named.into_iter().map(|(pointer, digest, order)| {
                let among = among.get(&digest).copied().unwrap_or(order);
                let name = Name {
                    digest,
                    order,
                    among,
                };
                (pointer, name)
            }));
    }

    /// Returns the name of what is at the JSON pointer `pointer`, `None` where
    /// that is none of these, or the one medicine of its order.
    pub(super) fn at(&self, pointer: &str) -> Option<&Name> {
        self.0.get(pointer)
    }
}

/// Whether a cluster of the archetype `node_id` is named by what identifies it.
pub(super) fn is_identified(node_id: &str) -> bool {
    is_of(node_id, ANALYTE, "v1") || is_of(node_id, SPECIMEN, "v1")
}

/// Whether `node_id` is the version `major`, such as `v1`, of `archetype` or of a
/// specialisation of it, which keeps the codes of its parent.
fn is_of(node_id: &str, archetype: &str, major: &str) -> bool {
    let Some(rest) = node_id.strip_prefix(archetype) else {
        return false;
    };
    let version = match rest.strip_prefix('-') {
        Some(specialised) => specialised.split_once('.').map(|(_, version)| version),
        None => rest.strip_prefix('.'),
    };
    version
        .and_then(|version| version.strip_prefix(major))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// What a composition holds that is named.
#[derive(Default)]
struct Held<'v> {
    /// The analytes, the specimens and the events of reports.
    clusters: Vec<Found<'v>>,
    /// The medicines of each order that has several.
    orders: Vec<Vec<Found<'v>>>,
}

/// An analyte, a specimen, an event of a report or a medicine of a composition.
struct Found<'v> {
    /// The JSON pointer it is at.
    pointer: String,
    /// The digest of what identifies it.
    identity: String,
    /// The cluster, the event, or the activity of a medicine.
    cluster: &'v Value,
    /// The time of the event it is in, or of the event itself.
    time: Option<&'v str>,
}

impl Found<'_> {
    /// Returns the digest of what identifies it with all it holds and the time
    /// of its event.
    fn content(&self) -> String {
        let mut digest = FramedDigest::default();
        digest.frame(b"content");
        digest.frame(self.identity.as_bytes());
        digest.frame(self.time.unwrap_or_default().as_bytes());
        digest.frame(said(self.cluster).as_bytes());
        base32(&digest.finish())
    }
}

/// Adds to `found` every analyte, specimen and medicine at `value`, which is at
/// `pointer` beside `siblings` in an event of the time `time`, or below it.
fn walk<'v>(
    value: &'v Value,
    (siblings, time): (&[Value], Option<&'v str>),
    pointer: &str,
    found: &mut Held<'v>,
) {
    if holds(value, ORDER, "v3") {
        found.orders.extend(medicines(value, pointer));
    }
    let identity = if holds(value, ANALYTE, "v1") {
        Some(analyte(value, siblings))
    } else if holds(value, SPECIMEN, "v1") {
        Some(specimen(value))
    } else {
        None
    };
    if let Some(identity) = identity {
        found.clusters.push(Found {
            pointer: String::from(pointer),
            identity,
            cluster: value,
            time,
        });
    }
    if holds(value, RESULT, "v1") {
        let events = value.pointer("/data/events").and_then(Value::as_array);
        for (place, event) in events.into_iter().flatten().enumerate() {
            found.clusters.push(Found {
                pointer: format!("{pointer}/data/events/{place}"),
                identity: panel(event),
                cluster: event,
                time: event.pointer("/time/value").and_then(Value::as_str),
            });
        }
    }
    // The nearest one around it that states a time, which is its event (openEHR RM, EVENT.time).
    let time = value
        .pointer("/time/value")
        .and_then(Value::as_str)
        .or(time);
    for attribute in STRUCTURE {
        match value.get(attribute) {
            Some(Value::Array(items)) => {
                for (place, item) in items.iter().enumerate() {
                    walk(
                        item,
                        (items, time),
                        &format!("{pointer}/{attribute}/{place}"),
                        found,
                    );
                }
            }
            Some(held @ Value::Object(_)) => {
                walk(held, (&[], time), &format!("{pointer}/{attribute}"), found);
            }
            _ => {}
        }
    }
}

/// Returns the medicines of `order`, which is at `pointer`, `None` where it has
/// one alone.
fn medicines<'v>(order: &'v Value, pointer: &str) -> Option<Vec<Found<'v>>> {
    let activities = order.get("activities")?.as_array()?;
    (activities.len() > 1).then(|| {
        activities
            .iter()
            .enumerate()
            .map(|(place, activity)| Found {
                pointer: format!("{pointer}/activities/{place}"),
                identity: medicine(activity, order),
                cluster: activity,
                time: None,
            })
            .collect()
    })
}

/// Whether `value` is of the version `major` of `archetype`.
pub(super) fn holds(value: &Value, archetype: &str, major: &str) -> bool {
    value
        .get("archetype_node_id")
        .and_then(Value::as_str)
        .is_some_and(|node_id| is_of(node_id, archetype, major))
}

/// Returns the digest of what identifies the medicine `activity` orders, of
/// those `order` holds.
fn medicine(activity: &Value, order: &Value) -> String {
    let mut digest = FramedDigest::default();
    digest.frame(ORDER.as_bytes());
    // NOTE: INSTRUCTION.medication_order.v3: at0004 is "Order identifier", of the whole order, and
    // at0070 "Medication item", the "Name of the medication ... being ordered".
    let numbered = order
        .get("protocol")
        .is_some_and(|protocol| frame(&mut digest, protocol, "at0004"));
    if !numbered && let Some(uid) = order.pointer("/uid/value").and_then(Value::as_str) {
        digest.frame(b"uid");
        digest.frame(uid.as_bytes());
    }
    let Some(description) = activity.get("description") else {
        return whole(activity);
    };
    if !frame(&mut digest, description, "at0070") {
        return whole(activity);
    }
    // One code can stand for each medicine that is in no list, and the words beside it then say
    // which one is meant.
    for value in values(description, "at0070") {
        let words = value.get("value").and_then(Value::as_str);
        digest.frame(words.unwrap_or_default().as_bytes());
    }
    base32(&digest.finish())
}

/// Returns the digest of what identifies the analyte `cluster`, which stands
/// beside `siblings` in its event.
fn analyte(cluster: &Value, siblings: &[Value]) -> String {
    let mut digest = FramedDigest::default();
    digest.frame(ANALYTE.as_bytes());
    // NOTE: CLUSTER.laboratory_test_analyte.v1: at0024 is "Analyte name" and at0026 "Specimen",
    // the identifier of the specimen the analyte was measured in.
    if !frame(&mut digest, cluster, "at0024") {
        return whole(cluster);
    }
    if !frame(&mut digest, cluster, "at0026") {
        for beside in siblings
            .iter()
            .filter(|beside| holds(beside, SPECIMEN, "v1"))
        {
            digest.frame(specimen(beside).as_bytes());
        }
    }
    base32(&digest.finish())
}

/// Returns the digest of what identifies `event` of a laboratory result.
fn panel(event: &Value) -> String {
    let mut digest = FramedDigest::default();
    digest.frame(RESULT.as_bytes());
    // NOTE: OBSERVATION.laboratory_test_result.v1: at0005 is "Test name".
    let held = event.get("data").unwrap_or(event);
    if !frame(&mut digest, held, "at0005") {
        return whole(event);
    }
    let items = held.get("items").and_then(Value::as_array);
    for beside in items
        .into_iter()
        .flatten()
        .filter(|one| holds(one, SPECIMEN, "v1"))
    {
        digest.frame(specimen(beside).as_bytes());
    }
    base32(&digest.finish())
}

/// Returns the digest of what identifies the specimen `cluster`.
fn specimen(cluster: &Value) -> String {
    let mut digest = FramedDigest::default();
    digest.frame(SPECIMEN.as_bytes());
    // NOTE: CLUSTER.specimen.v1: at0001 is "Laboratory specimen identifier", at0088 "External
    // identifier", at0029 "Specimen type", at0087 "Source site" and at0015 "Collection date/time".
    let numbered = frame(&mut digest, cluster, "at0001");
    let external = frame(&mut digest, cluster, "at0088");
    if !numbered && !external {
        let typed = frame(&mut digest, cluster, "at0029");
        let sited = frame(&mut digest, cluster, "at0087");
        let collected = frame(&mut digest, cluster, "at0015");
        if !typed && !sited && !collected {
            return whole(cluster);
        }
    }
    base32(&digest.finish())
}

/// Returns the digest of all `cluster` holds, which nothing identifies.
fn whole(cluster: &Value) -> String {
    let mut digest = FramedDigest::default();
    digest.frame(b"whole");
    digest.frame(said(cluster).as_bytes());
    base32(&digest.finish())
}

/// Returns all `cluster` says, which its own `uid` is no part of.
// NOTE: openEHR RM common, LOCATABLE.uid: an "Optional globally unique object identifier for root
// points of archetyped structures", which a new version may give the same result anew.
fn said(cluster: &Value) -> String {
    let mut said = cluster.clone();
    if let Some(members) = said.as_object_mut() {
        members.remove("uid");
    }
    said.to_string()
}

/// Returns the value of each element `code` of `cluster`.
fn values<'v>(cluster: &'v Value, code: &str) -> impl Iterator<Item = &'v Value> {
    let items = cluster.get("items").and_then(Value::as_array);
    items
        .into_iter()
        .flatten()
        .filter(move |item| {
            item.get("archetype_node_id")
                .and_then(Value::as_str)
                .and_then(|node_id| node_id.strip_prefix(code))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        })
        .filter_map(|item| item.get("value"))
}

/// Adds to `digest` what each element `code` of `cluster` says, and returns
/// whether one says anything.
///
/// Of a coded text that is the code, since its words may be corrected and it
/// still means the same.
fn frame(digest: &mut FramedDigest, cluster: &Value, code: &str) -> bool {
    let mut said = false;
    for value in values(cluster, code) {
        let text = |pointer: &str| value.pointer(pointer).and_then(Value::as_str);
        let coded = text("/defining_code/code_string");
        let fields = if coded.is_some() {
            // The version of a code system may follow its name in parentheses
            // (openEHR BASE, TERMINOLOGY_ID).
            let system = text("/defining_code/terminology_id/value")
                .and_then(|system| system.split('(').next());
            [Some("code"), system, coded, None]
        } else if text("/id").is_some() {
            [Some("id"), text("/id"), text("/issuer"), text("/type")]
        } else if text("/lower/value").or(text("/upper/value")).is_some() {
            let (from, to) = (text("/lower/value"), text("/upper/value"));
            [Some("interval"), from, to, None]
        } else {
            [Some("text"), text("/value"), None, None]
        };
        if fields.iter().skip(1).all(Option::is_none) {
            continue;
        }
        said = true;
        digest.frame(code.as_bytes());
        for field in fields {
            digest.frame(field.unwrap_or_default().as_bytes());
        }
    }
    said
}

#[cfg(test)]
mod tests {
    use super::Name;
    use super::Names;
    use super::is_identified;
    use serde_json::Value;
    use serde_json::json;

    /// An element `code` that holds `value`.
    fn element(code: &str, value: &Value) -> Value {
        json!({ "_type": "ELEMENT", "archetype_node_id": code, "value": value })
    }

    /// A coded text of the local code `code`.
    fn coded(code: &str, words: &str) -> Value {
        json!({
            "_type": "DV_CODED_TEXT",
            "value": words,
            "defining_code": { "terminology_id": { "value": "LOINC" }, "code_string": code }
        })
    }

    /// The analyte `code` with the result `value`.
    fn analyte(code: &str, value: f64) -> Value {
        json!({
            "archetype_node_id": "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
            "items": [
                element("at0024", &coded(code, "Synthetic analyte")),
                element("at0001", &json!({ "_type": "DV_QUANTITY", "magnitude": value })),
            ]
        })
    }

    /// A specimen of the type `kind` with the number `number`, when it has one.
    fn specimen(kind: &str, number: Option<&str>) -> Value {
        let mut items = vec![element("at0029", &coded(kind, "Synthetic specimen"))];
        items.extend(
            number.map(|number| {
                element("at0001", &json!({ "_type": "DV_IDENTIFIER", "id": number }))
            }),
        );
        json!({ "archetype_node_id": "openEHR-EHR-CLUSTER.specimen.v1", "items": items })
    }

    /// Returns the names of `clusters` in one event, in order.
    fn names(clusters: &[Value]) -> Vec<Name> {
        let entry = json!({ "data": { "events": [{ "data": { "items": clusters } }] } });
        let names = Names::below(&entry, "");
        (0..clusters.len())
            .map(|place| {
                names
                    .at(&format!("/data/events/0/data/items/{place}"))
                    .cloned()
                    .expect("each cluster is named")
            })
            .collect()
    }

    #[test]
    fn the_name_stays_when_another_is_removed_or_added_before_it() {
        let sodium = analyte("2951-2", 140.0);
        let glucose = analyte("2345-7", 5.1);
        let both = names(&[sodium, glucose.clone()]);
        assert_eq!(both[1..], names(&[glucose]));
        assert_ne!(both[0], both[1]);
    }

    #[test]
    fn a_corrected_value_or_word_keeps_the_name() {
        let mut corrected = analyte("2345-7", 6.4);
        corrected["items"][0]["value"]["value"] = json!("Glucose");
        assert_eq!(names(&[analyte("2345-7", 5.1)]), names(&[corrected]));
    }

    #[test]
    fn of_those_identified_alike_none_takes_the_name_of_a_removed_one() {
        let (first, second) = (analyte("2345-7", 5.1), analyte("2345-7", 9.9));
        let both = names(&[first, second.clone()]);
        let left = names(&[second]);
        assert!(!both.contains(&left[0]), "{left:?} was in {both:?}");
    }

    #[test]
    fn those_identified_alike_keep_their_names_in_another_order() {
        let of = |value| analyte("2345-7", value);
        let both = names(&[of(5.1), of(9.9)]);
        let turned = names(&[of(9.9), of(5.1)]);
        assert_eq!([&both[0], &both[1]], [&turned[1], &turned[0]]);
    }

    #[test]
    fn a_correction_of_one_of_those_identified_alike_renames_it_alone() {
        let of = |value| analyte("2345-7", value);
        let both = names(&[of(5.1), of(9.9)]);
        let corrected = names(&[of(9.9), of(5.3)]);
        assert_eq!(both[1], corrected[0]);
        assert!(!both.contains(&corrected[1]), "{corrected:?}");
    }

    #[test]
    fn those_that_hold_the_same_at_one_time_share_no_name() {
        let same = names(&[analyte("2345-7", 5.1), analyte("2345-7", 5.1)]);
        assert_eq!(same[0].digest, same[1].digest);
        assert_eq!((same[0].order, same[1].order), (1, 2));
        assert_eq!((same[0].among, same[1].among), (2, 2));
    }

    #[test]
    fn those_that_hold_the_same_are_told_apart_by_the_time_of_their_event() {
        let at = |time: &str| {
            let items = [analyte("2345-7", 5.1)];
            json!({ "time": { "value": time }, "data": { "items": items } })
        };
        let of = |events: [Value; 2]| {
            let entry = json!({ "data": { "events": events } });
            let names = Names::below(&entry, "");
            [0, 1].map(|event| {
                let pointer = format!("/data/events/{event}/data/items/0");
                names.at(&pointer).cloned().expect("each is named")
            })
        };
        let (early, late) = ("2026-12-01T08:00:00Z", "2026-12-01T10:00:00Z");
        let [first, second] = of([at(early), at(late)]);
        assert_ne!(first, second);
        assert_eq!([second, first], of([at(late), at(early)]));
    }

    #[test]
    fn an_analyte_of_another_specimen_has_another_name() {
        let glucose = analyte("2345-7", 5.1);
        let serum = names(&[specimen("serum", None), glucose.clone()]);
        let urine = names(&[specimen("urine", None), glucose]);
        assert_ne!(serum[1], urine[1]);
    }

    #[test]
    fn an_analyte_that_names_its_specimen_is_not_named_by_the_others() {
        let mut glucose = analyte("2345-7", 5.1);
        let own = element("at0026", &json!({ "_type": "DV_IDENTIFIER", "id": "S-1" }));
        glucose["items"]
            .as_array_mut()
            .expect("the items")
            .push(own);
        let one = names(&[specimen("serum", None), glucose.clone()]);
        let two = names(&[glucose, specimen("urine", None)]);
        assert_eq!(one[1], two[0]);
    }

    #[test]
    fn a_numbered_specimen_keeps_its_name_when_its_type_is_corrected() {
        let serum = names(&[specimen("serum", Some("S-1"))]);
        assert_eq!(serum, names(&[specimen("plasma", Some("S-1"))]));
        assert_ne!(serum, names(&[specimen("serum", Some("S-2"))]));
        assert_ne!(
            names(&[specimen("serum", None)]),
            names(&[specimen("plasma", None)])
        );
    }

    #[test]
    fn a_specimen_without_a_number_is_named_by_when_it_was_collected() {
        let of = |number: Option<&str>, collected: &Value| {
            let mut blood = specimen("blood", number);
            blood["items"]
                .as_array_mut()
                .expect("the items")
                .push(element("at0015", collected));
            names(&[blood, analyte("2345-7", 5.1)])
        };
        let on = |day: &str| json!({ "_type": "DV_DATE_TIME", "value": day });
        let (first, second) = (on("2026-12-01T08:00:00Z"), on("2026-12-02T08:00:00Z"));
        let over = json!({ "_type": "DV_INTERVAL", "lower": first, "upper": second });
        let unnumbered = [&first, &second, &over].map(|time| of(None, time));
        for (one, other) in [(0, 1), (0, 2), (1, 2)] {
            assert_ne!(unnumbered[one][0], unnumbered[other][0], "the specimen");
            assert_ne!(unnumbered[one][1], unnumbered[other][1], "its result");
        }
        assert_eq!(unnumbered[0], of(None, &first));
        assert_eq!(of(Some("S-1"), &first), of(Some("S-1"), &second));
    }

    #[test]
    fn a_specimen_without_a_number_is_named_by_the_site_it_was_taken_from() {
        let of = |number: Option<&str>, site: &str| {
            let mut swab = specimen("wound swab", number);
            swab["items"].as_array_mut().expect("the items").extend([
                element("at0087", &json!({ "_type": "DV_TEXT", "value": site })),
                element(
                    "at0015",
                    &json!({ "_type": "DV_DATE_TIME", "value": "2026-12-01T08:00:00Z" }),
                ),
            ]);
            names(&[swab, analyte("2345-7", 5.1)])
        };
        let (left, right) = (of(None, "left leg"), of(None, "right leg"));
        assert_ne!(left[0], right[0], "the specimen");
        assert_ne!(left[1], right[1], "its result");
        assert_eq!(left, of(None, "left leg"));
        assert_eq!(of(Some("S-1"), "left leg"), of(Some("S-1"), "right leg"));
    }

    #[test]
    fn the_uid_a_message_gave_a_result_is_no_part_of_its_name() {
        let marked = |mut cluster: Value, uid: &str| {
            cluster["uid"] = json!({ "_type": "HIER_OBJECT_ID", "value": uid });
            cluster
        };
        let of = |value| analyte("2345-7", value);
        let before = names(&[marked(of(5.1), "a"), marked(of(9.9), "b")]);
        let after = names(&[marked(of(9.9), "c"), marked(of(5.1), "d")]);
        assert_eq!([&before[0], &before[1]], [&after[1], &after[0]]);
        let mut unnamed = of(5.1);
        unnamed["items"]
            .as_array_mut()
            .expect("the items")
            .remove(0);
        assert_eq!(
            names(&[marked(unnamed.clone(), "a")]),
            names(&[marked(unnamed, "b")])
        );
    }

    #[test]
    fn an_analyte_without_a_name_is_named_by_all_it_holds() {
        let mut unnamed = analyte("2345-7", 5.1);
        unnamed["items"]
            .as_array_mut()
            .expect("the items")
            .remove(0);
        let mut other = unnamed.clone();
        other["items"][0]["value"]["magnitude"] = json!(9.9);
        assert_eq!(names(&[unnamed.clone()]), names(&[unnamed.clone()]));
        assert_ne!(names(&[unnamed]), names(&[other]));
    }

    /// The activity that orders the medicine `code` in the dose `dose`.
    fn activity(code: &str, dose: &str) -> Value {
        json!({
            "archetype_node_id": "at0001",
            "description": { "items": [
                element("at0070", &coded(code, "Synthetic medicine")),
                element("at0009", &json!({ "_type": "DV_TEXT", "value": dose })),
            ] }
        })
    }

    /// Returns the name of each of `activities` in one order with the number
    /// `number`, in order.
    fn medicines(number: &str, activities: &[Value]) -> Vec<Option<Name>> {
        let identifier = json!({ "_type": "DV_IDENTIFIER", "id": number });
        let composition = json!({ "content": [{
            "archetype_node_id": "openEHR-EHR-INSTRUCTION.medication_order.v3",
            "activities": activities,
            "protocol": { "items": [element("at0004", &identifier)] }
        }] });
        let names = Names::below(&composition, "");
        (0..activities.len())
            .map(|place| names.at(&format!("/content/0/activities/{place}")).cloned())
            .collect()
    }

    #[test]
    fn a_medicine_keeps_its_name_when_its_dose_changes_or_another_is_removed() {
        let of = |doses: &[(&str, &str)]| {
            let activities: Vec<Value> = doses
                .iter()
                .map(|(code, dose)| activity(code, dose))
                .collect();
            medicines("O-1", &activities)
        };
        let before = of(&[("a", "1"), ("b", "1"), ("c", "1")]);
        assert!(before.iter().all(Option::is_some), "{before:?}");
        assert_eq!(before, of(&[("a", "1"), ("b", "2"), ("c", "1")]));
        assert_eq!(before[1..], of(&[("b", "2"), ("c", "1")]));
        assert_ne!(before[0], before[1]);
    }

    #[test]
    fn a_medicine_ordered_twice_is_named_by_all_it_holds() {
        let (first, second) = (activity("a", "1"), activity("a", "2"));
        let other = activity("b", "1");
        let both = medicines("O-1", &[first, second.clone(), other.clone()]);
        assert_ne!(both[0], both[1]);
        let left = medicines("O-1", &[second, other]);
        assert!(!both[..2].contains(&left[0]), "{left:?} was in {both:?}");
        assert_eq!(both[2], left[1]);
    }

    #[test]
    fn one_code_with_other_words_is_another_medicine() {
        let named = |words: &str| {
            json!({
                "archetype_node_id": "at0001",
                "description": { "items": [element("at0070", &coded("not-in-list", words))] }
            })
        };
        let other = activity("b", "1");
        let before = medicines("O-1", &[named("Preparation A"), other.clone()]);
        let after = medicines("O-1", &[named("Preparation B"), other]);
        assert_ne!(before[0], after[0]);
        assert_eq!(before[1], after[1]);
    }

    #[test]
    fn an_order_without_a_number_is_told_from_another_by_its_uid() {
        let named = |uid: &str| {
            let composition = json!({ "content": [{
                "archetype_node_id": "openEHR-EHR-INSTRUCTION.medication_order.v3",
                "uid": { "_type": "HIER_OBJECT_ID", "value": uid },
                "activities": [activity("a", "1"), activity("b", "1")]
            }] });
            Names::below(&composition, "")
                .at("/content/0/activities/0")
                .cloned()
        };
        assert!(named("synthetic-1").is_some());
        assert_eq!(named("synthetic-1"), named("synthetic-1"));
        assert_ne!(named("synthetic-1"), named("synthetic-2"));
    }

    #[test]
    fn a_medicine_of_another_order_has_another_name_and_one_alone_has_none() {
        let two = [activity("a", "1"), activity("b", "1")];
        assert_ne!(medicines("O-1", &two), medicines("O-2", &two));
        assert_eq!(vec![None], medicines("O-1", &two[..1]));
    }

    #[test]
    fn a_specialised_archetype_is_named_and_another_version_or_archetype_is_not() {
        for named in [
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1.2.3",
            "openEHR-EHR-CLUSTER.specimen-synthetic.v1",
        ] {
            assert!(is_identified(named), "{named}");
        }
        for other in [
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v0",
            "openEHR-EHR-CLUSTER.specimen.v10",
            "openEHR-EHR-CLUSTER.specimen_container.v1",
            "at0024",
        ] {
            assert!(!is_identified(other), "{other}");
        }
    }
}
