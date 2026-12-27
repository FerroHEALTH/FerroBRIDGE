// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What names an analyte or a specimen of a laboratory report in an id.
//!
//! Both are clusters with no name of their own in openEHR but their place in
//! the list, and a new version of the report may take one away or put one
//! before it. An id made of the place would then come to mean another one, and
//! an id made of all they hold ([`super::parts`]) would be lost with every
//! corrected value. So the id is made of what identifies them:
//!
//! - a specimen by the identifiers it carries, and by its type where it has none
//! - an analyte by its code, or its name where it has no code, and the specimen
//!   it belongs to: the one it names itself, or else those of its event
//! - one that states none of these by all it holds, as any other part
//!
//! Those that are identified alike are told apart by their order and by how
//! many there are. The order of the rest moves when one of them is removed,
//! and their number moves with it, so none takes the id of another.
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
const ANALYTE: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte";

/// The archetype of a specimen, less its version.
const SPECIMEN: &str = "openEHR-EHR-CLUSTER.specimen";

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

/// What stands in an id for one analyte or specimen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Name {
    /// The digest of what identifies it.
    pub(super) digest: String,
    /// Its order among those identified alike, from 1.
    pub(super) order: u32,
    /// How many are identified alike.
    pub(super) among: u32,
}

impl Name {
    /// Returns the name in the place of an entry path, for a context that
    /// starts at the analyte or the specimen itself.
    pub(super) fn as_path(&self) -> String {
        format!("identified/{}/{}/{}", self.digest, self.order, self.among)
    }
}

/// The names of the analytes and specimens of a composition, or of one entry
/// of it, by the JSON pointer each is at.
#[derive(Debug, Clone, Default)]
pub(super) struct Names(BTreeMap<String, Name>);

impl Names {
    /// Names every analyte and specimen `document` holds at the JSON pointer
    /// `scope` or below it.
    pub(super) fn below(document: &Value, scope: &str) -> Self {
        let mut found = Vec::new();
        if let Some(value) = document.pointer(scope) {
            walk(value, &[], scope, &mut found);
        }
        let mut among: BTreeMap<String, u32> = BTreeMap::new();
        let mut named = Vec::with_capacity(found.len());
        for (pointer, digest) in found {
            let order = among.entry(digest.clone()).or_insert(0);
            *order = order.saturating_add(1);
            named.push((pointer, digest, *order));
        }
        Self(
            named
                .into_iter()
                .map(|(pointer, digest, order)| {
                    let among = among.get(&digest).copied().unwrap_or(order);
                    let name = Name {
                        digest,
                        order,
                        among,
                    };
                    (pointer, name)
                })
                .collect(),
        )
    }

    /// Returns the name of what is at the JSON pointer `pointer`, `None` where
    /// that is no analyte and no specimen.
    pub(super) fn at(&self, pointer: &str) -> Option<&Name> {
        self.0.get(pointer)
    }
}

/// Whether a cluster of the archetype `node_id` is named by what identifies it.
pub(super) fn is_identified(node_id: &str) -> bool {
    is_of(node_id, ANALYTE) || is_of(node_id, SPECIMEN)
}

/// Whether `node_id` is version 1 of `archetype` or of a specialisation of it,
/// which keeps the codes of its parent.
fn is_of(node_id: &str, archetype: &str) -> bool {
    let Some(rest) = node_id.strip_prefix(archetype) else {
        return false;
    };
    let version = match rest.strip_prefix('-') {
        Some(specialised) => specialised.split_once('.').map(|(_, version)| version),
        None => rest.strip_prefix('.'),
    };
    version.is_some_and(|version| version == "v1" || version.starts_with("v1."))
}

/// Adds to `found` the pointer and the digest of every analyte and specimen at
/// `value`, which is at `pointer` beside `siblings`, or below it.
fn walk(value: &Value, siblings: &[Value], pointer: &str, found: &mut Vec<(String, String)>) {
    if holds(value, ANALYTE) {
        found.push((String::from(pointer), analyte(value, siblings)));
    } else if holds(value, SPECIMEN) {
        found.push((String::from(pointer), specimen(value)));
    }
    for attribute in STRUCTURE {
        match value.get(attribute) {
            Some(Value::Array(items)) => {
                for (place, item) in items.iter().enumerate() {
                    walk(
                        item,
                        items,
                        &format!("{pointer}/{attribute}/{place}"),
                        found,
                    );
                }
            }
            Some(held @ Value::Object(_)) => {
                walk(held, &[], &format!("{pointer}/{attribute}"), found);
            }
            _ => {}
        }
    }
}

/// Whether `value` is a cluster of `archetype`.
fn holds(value: &Value, archetype: &str) -> bool {
    value
        .get("archetype_node_id")
        .and_then(Value::as_str)
        .is_some_and(|node_id| is_of(node_id, archetype))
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
        for beside in siblings.iter().filter(|beside| holds(beside, SPECIMEN)) {
            digest.frame(specimen(beside).as_bytes());
        }
    }
    base32(&digest.finish())
}

/// Returns the digest of what identifies the specimen `cluster`.
fn specimen(cluster: &Value) -> String {
    let mut digest = FramedDigest::default();
    digest.frame(SPECIMEN.as_bytes());
    // NOTE: CLUSTER.specimen.v1: at0001 is "Laboratory specimen identifier", at0088 "External
    // identifier" and at0029 "Specimen type".
    let numbered = frame(&mut digest, cluster, "at0001");
    let external = frame(&mut digest, cluster, "at0088");
    if !numbered && !external && !frame(&mut digest, cluster, "at0029") {
        return whole(cluster);
    }
    base32(&digest.finish())
}

/// Returns the digest of all `cluster` holds.
fn whole(cluster: &Value) -> String {
    let mut digest = FramedDigest::default();
    digest.frame(b"whole");
    digest.frame(cluster.to_string().as_bytes());
    base32(&digest.finish())
}

/// Adds to `digest` what each element `code` of `cluster` says, and returns
/// whether one says anything.
///
/// Of a coded text that is the code, since its words may be corrected and it
/// still means the same.
fn frame(digest: &mut FramedDigest, cluster: &Value, code: &str) -> bool {
    let mut said = false;
    let items = cluster.get("items").and_then(Value::as_array);
    for value in items
        .into_iter()
        .flatten()
        .filter(|item| {
            item.get("archetype_node_id")
                .and_then(Value::as_str)
                .and_then(|node_id| node_id.strip_prefix(code))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        })
        .filter_map(|item| item.get("value"))
    {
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
        assert_eq!((both[0].order, both[1].order), (1, 2));
        let left = names(&[second]);
        assert!(!both.contains(&left[0]), "{left:?} was in {both:?}");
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
