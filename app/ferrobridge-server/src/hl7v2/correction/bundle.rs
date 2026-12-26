// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the correction of a result reads in the Bundle the v2 maps made: the
//! entry of each OBX, the report that lists it, and what that report says of
//! all its results together.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;

use super::read::{codes, taken_back_in_silence};
use crate::identity::placed::Digest;
use crate::identity::result::Frame;
use crate::identity::store::Store;

/// The R4 type a specimen is mapped as.
const SPECIMEN: &str = "Specimen";

/// What the digest of a thing a report says of all its results is taken for.
const FRAME: &str = "placed.result.frame";

/// One entry of a Bundle: its place, its `fullUrl` and its resource.
pub(in crate::hl7v2) type Entry<'b> = (usize, &'b str, &'b Value);

/// The entries of `bundle` that hold a resource of the type `kind`.
pub(in crate::hl7v2) fn of_kind<'b>(bundle: &'b Value, kind: &str) -> Vec<Entry<'b>> {
    let entries = bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default();
    entries
        .iter()
        .enumerate()
        .filter_map(|(place, entry)| {
            let resource = entry.get("resource")?;
            let named = resource.get("resourceType").and_then(Value::as_str) == Some(kind);
            named.then_some((place, entry.get("fullUrl")?.as_str()?, resource))
        })
        .collect()
}

/// Whether `resource`, an `Observation`, is of the test `code`.
fn is_of(resource: &Value, code: &str) -> bool {
    let Some(concept) = resource.get("code") else {
        return code.is_empty();
    };
    let text = concept.get("text").and_then(Value::as_str);
    let codings = concept.get("coding").and_then(Value::as_array);
    code.is_empty()
        || text == Some(code)
        || codings.unwrap_or_default().iter().any(|coding| {
            ["code", "display"]
                .iter()
                .any(|name| coding.get(name).and_then(Value::as_str) == Some(code))
        })
}

/// The place of the entry of `reports` that lists each of `urls` as a result.
pub(super) fn report_of(reports: &[Entry<'_>], urls: &[String]) -> Option<usize> {
    let lists = |resource: &Value, url: &str| {
        resource
            .get("result")
            .and_then(Value::as_array)
            .unwrap_or_default()
            .iter()
            .any(|result| result.get("reference").and_then(Value::as_str) == Some(url))
    };
    reports
        .iter()
        .find(|(_, _, resource)| urls.iter().all(|url| lists(resource, url)))
        .map(|(place, _, _)| *place)
}

/// The entry of each OBX, whose tests are `codes`, among `results`; `None` for
/// one the maps left out.
///
/// The maps keep the order, and leave out a result with nothing to say, such as
/// one that is still pending. The entries are lined up from the first and from
/// the last, and only a pairing both agree on is certain.
fn aligned<'b>(codes: &[&str], results: &[Entry<'b>]) -> Option<Vec<Option<Entry<'b>>>> {
    let forward = matched(codes.iter(), results.iter())?;
    let mut backward = matched(codes.iter().rev(), results.iter().rev())?;
    backward.reverse();
    let places = |pairs: &[Option<Entry<'_>>]| -> Vec<Option<usize>> {
        pairs.iter().map(|pair| pair.map(|entry| entry.0)).collect()
    };
    (places(&forward) == places(&backward)).then_some(forward)
}

/// The entry of each OBX of `message` among `results`; `None` for one the maps
/// left out, and for all of them when the pairing is not certain.
///
/// The maps write nothing for a result that is taken back without its value, so
/// such a one is left out first when the pairing is not certain with it.
pub(in crate::hl7v2) fn paired<'b>(
    message: &Message,
    results: &[Entry<'b>],
) -> Option<Vec<Option<Entry<'b>>>> {
    let codes = codes(message);
    aligned(&codes, results).or_else(|| {
        let silent = taken_back_in_silence(message);
        let told = codes.iter().zip(&silent).filter(|(_, silent)| !**silent);
        let told: Vec<&str> = told.map(|(code, _)| *code).collect();
        let mut found = aligned(&told, results)?.into_iter();
        let pairs = silent
            .iter()
            .map(|silent| if *silent { None } else { found.next()? });
        Some(pairs.collect())
    })
}

/// Gives each of `codes` the next of `results` when it is of that test; `None`
/// when a result is left over.
fn matched<'c, 'b: 'c>(
    codes: impl Iterator<Item = &'c &'c str>,
    results: impl Iterator<Item = &'c Entry<'b>>,
) -> Option<Vec<Option<Entry<'b>>>> {
    let mut results = results.peekable();
    let pairs = codes
        .map(|code| results.next_if(|entry| is_of(entry.2, code)).copied())
        .collect();
    results.peek().is_none().then_some(pairs)
}

/// Returns what `resource`, a report or a result of `bundle`, says of all its
/// results together but their time, digested by `store`.
///
/// A specimen is known by its identifiers, or by all it says when it has none,
/// and is told of element by element, so that one left empty says nothing.
pub(super) fn frame(store: &dyn Store, bundle: &Value, resource: &Value) -> Frame {
    let digest = |value: &Value| {
        let text = serde_json::to_string(value).ok()?;
        Some(Digest::of(&store.digest(FRAME, &text)))
    };
    let specimens = of_kind(bundle, SPECIMEN);
    let referred = match resource.get("specimen") {
        Some(Value::Array(references)) => references.iter().collect(),
        Some(reference) => vec![reference],
        None => Vec::new(),
    };
    let known_by = |reference: &Value| {
        let url = reference.get("reference").and_then(Value::as_str);
        let specimen = specimens
            .iter()
            .find(|(_, full_url, _)| Some(*full_url) == url)
            .map(|(_, _, specimen)| *specimen);
        let Some(specimen) = specimen else {
            return Some((digest(reference)?, BTreeMap::new()));
        };
        let told: BTreeMap<String, Digest> = elements(specimen)
            .filter_map(|(name, value)| Some((name, digest(value)?)))
            .collect();
        let named = ["identifier", "accessionIdentifier"]
            .iter()
            .find_map(|name| specimen.get(name));
        let id = if let Some(identifier) = named {
            digest(identifier)?
        } else {
            let all: Vec<String> = told.values().map(Digest::to_string).collect();
            Digest::of(&store.digest(FRAME, &all.join(":")))
        };
        Some((id, told))
    };
    let mut numbers: BTreeMap<Digest, BTreeSet<Digest>> = BTreeMap::new();
    for reference in &referred {
        let url = reference.get("reference").and_then(Value::as_str);
        let specimen = specimens
            .iter()
            .find(|(_, full_url, _)| Some(*full_url) == url);
        let given = specimen.and_then(|(_, _, specimen)| specimen.get("identifier"));
        for identifier in given.and_then(Value::as_array).unwrap_or_default() {
            let by: BTreeMap<&String, &Value> = members(identifier)
                .into_iter()
                .filter(|(name, _)| name.as_str() != "value")
                .collect();
            let by = serde_json::to_string(&by).ok();
            if let (Some(by), Some(number)) = (by, identifier.get("value").and_then(digest)) {
                let by = Digest::of(&store.digest(FRAME, &by));
                numbers.entry(by).or_default().insert(number);
            }
        }
    }
    Frame {
        time: None,
        specimens: referred.into_iter().filter_map(known_by).collect(),
        conclusion: resource.get("conclusion").and_then(digest),
        numbers,
        corrected: corrected(resource),
    }
}

/// Returns the status of `resource` when it says that it was corrected.
// NOTE: FHIR R4, ObservationStatus and DiagnosticReportStatus: `corrected` is a kind of `amended`.
fn corrected(resource: &Value) -> Option<String> {
    let status = resource.get("status")?.as_str()?;
    ["corrected", "amended"]
        .contains(&status)
        .then(|| status.to_owned())
}

/// Returns the status `resource`, a result a message corrects, stands with.
pub(super) fn status_of_correction(resource: &Value) -> String {
    corrected(resource).unwrap_or_else(|| String::from("corrected"))
}

/// Returns `bundle` with the status of the resource of each entry `statuses`
/// names replaced by the one it holds there.
pub(super) fn restated(bundle: &Value, statuses: &BTreeMap<usize, String>) -> Value {
    let mut bundle = bundle.clone();
    let Value::Object(document) = &mut bundle else {
        return bundle;
    };
    let Some(Value::Array(entries)) = document.get_mut("entry") else {
        return bundle;
    };
    for (place, status) in statuses {
        if let Some(Value::Object(entry)) = entries.get_mut(*place)
            && let Some(Value::Object(resource)) = entry.get_mut("resource")
        {
            resource.insert(String::from("status"), Value::String(status.clone()));
        }
    }
    bundle
}

/// The members of a specimen that say which it is and whose, and nothing of the
/// specimen itself.
const WHICH: [&str; 6] = [
    "resourceType",
    "id",
    "meta",
    "subject",
    "identifier",
    "accessionIdentifier",
];

/// Returns the members of the object `value`, none for any other value.
fn members(value: &Value) -> Vec<(&String, &Value)> {
    match value {
        Value::Object(members) => members.iter().collect(),
        _ => Vec::new(),
    }
}

/// Returns each thing `specimen` says of itself by its name, those of its
/// collection one by one.
fn elements(specimen: &Value) -> impl Iterator<Item = (String, &Value)> {
    let own = members(specimen)
        .into_iter()
        .filter(|(name, _)| name.as_str() != "collection" && !WHICH.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value));
    let collection = specimen.get("collection").map_or_default(members);
    own.chain(
        collection
            .into_iter()
            .map(|(name, value)| (format!("collection.{name}"), value)),
    )
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::{aligned, of_kind};

    /// Returns the place among `kept` of the entry each of `codes` is given,
    /// when `kept` are the tests the maps kept.
    fn pairs(codes: &[&str], kept: &[&str]) -> Option<Vec<Option<usize>>> {
        let entries: Vec<String> = kept
            .iter()
            .map(|code| {
                format!(
                    r#"{{"fullUrl":"urn:{code}","resource":{{"resourceType":"Observation","code":{{"coding":[{{"code":"{code}"}}]}}}}}}"#
                )
            })
            .collect();
        let bundle: Value =
            serde_json::from_str(&format!(r#"{{"entry":[{}]}}"#, entries.join(",")))
                .expect("the Bundle is JSON");
        let results = of_kind(&bundle, "Observation");
        let found = aligned(codes, &results)?;
        Some(found.iter().map(|pair| pair.map(|entry| entry.0)).collect())
    }

    #[test]
    fn a_result_the_maps_left_out_leaves_the_others_with_their_own() {
        assert_eq!(
            Some(vec![Some(0), None, Some(1)]),
            pairs(&["K", "Na", "Cl"], &["K", "Cl"])
        );
        assert_eq!(
            Some(vec![Some(0), Some(1)]),
            pairs(&["K", "K"], &["K", "K"]),
            "a test with two results"
        );
    }

    #[test]
    fn two_ways_to_line_them_up_are_none() {
        assert_eq!(None, pairs(&["K", "K"], &["K"]), "which one was left out?");
        assert_eq!(None, pairs(&["K"], &["Na"]), "a result of no segment");
    }
}
