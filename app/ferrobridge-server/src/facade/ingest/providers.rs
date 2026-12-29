// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who provides the entry that holds the results of a report, where that is not the composer.
//!
//! openEHR RM EHR IM, `ENTRY.provider`: "Optional identification of provider of the information in
//! this ENTRY", "Generally only used when the recorder needs to make it explicit. Otherwise,
//! Composition composer and other participants are assumed." So an entry without one says that the
//! composer reported each result in it. Where a result names another observer (`observers`), or
//! nobody beside one that does, or where an update left a result without one, the entry says who
//! provides it:
//!
//! - the observer, when every result names the same one;
//! - else who answers for the report as a whole: the laboratory that performed it, or the system
//!   the results with an observer came from, or else the one that sent the version. Each observer is
//!   one of the `other_participations`, "only required in cases where participants other than the
//!   subject of the information and the provider of the information need to be recorded", and the
//!   audit of each result says which one is whose.
//!
//! The audit of anything else than a result, such as a diagnosis or a medicine, says who handled
//! it, which makes nobody its provider.
//!
//! Both follow from the results, the composer and the audit of a version alone, so they are taken
//! out of the version that stands before it is changed or compared (`implied`), and are put into
//! the next one last (`explicit`). A provider that a mapping or another application wrote stays.
//! Who fills the place where the observers are several is our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::borrow::Cow;

use openehr_mapping_core::composition::CanonicalComposition;
use serde_json::{Map, Value, json};

use super::files::results_in;
use super::observers::{SYSTEM, is_party, is_unobserved, observer_of, origin_of};

/// The attribute of an entry that says who provides what it states.
const PROVIDER: &str = "provider";

/// The attribute of an entry that lists who else took part.
const OTHERS: &str = "other_participations";

/// Who performed the report, in the audit of the composition.
const LABORATORY: &str = "/feeder_audit/originating_system_audit/provider";

/// The classes an entry with results can have (openEHR RM EHR IM, the descendants of `ENTRY`).
const ENTRIES: [&str; 5] = [
    "OBSERVATION",
    "EVALUATION",
    "INSTRUCTION",
    "ACTION",
    "ADMIN_ENTRY",
];

/// Who provides an entry, and who else took part in it.
struct Providers {
    /// The provider.
    provider: Value,
    /// Each observer, where they are several or a result names none.
    others: Vec<Value>,
}

/// Returns `next`, a version that is about to be committed, in which each entry of results says who
/// provides it when its composer does not.
pub(super) fn explicit(next: &CanonicalComposition) -> Cow<'_, CanonicalComposition> {
    if !is_told_in(next.value()) {
        return Cow::Borrowed(next);
    }
    let mut value = next.value().clone();
    each_entry(&mut value, |entry, found| {
        if entry.get(PROVIDER).is_some_and(|stated| !stated.is_null()) {
            return;
        }
        entry.insert(String::from(PROVIDER), found.provider);
        if !found.others.is_empty() {
            let list = entry.entry(OTHERS).or_insert_with(|| json!([]));
            if let Some(list) = list.as_array_mut() {
                list.extend(found.others);
            }
        }
    });
    Cow::Owned(CanonicalComposition::new(
        value,
        next.template_id(),
        next.generation(),
    ))
}

/// Returns `standing`, a version that was read, without what `explicit` put into it.
pub(super) fn implied(standing: &CanonicalComposition) -> Cow<'_, CanonicalComposition> {
    if !is_told_in(standing.value()) {
        return Cow::Borrowed(standing);
    }
    let mut value = standing.value().clone();
    take_implied(&mut value);
    Cow::Owned(CanonicalComposition::new(
        value,
        standing.template_id(),
        standing.generation(),
    ))
}

/// Whether a node below `value` names an observer or was left without one. Most compositions have
/// none, and nothing is copied for those.
fn is_told_in(value: &Value) -> bool {
    match value {
        Value::Object(members) => {
            observer_of(members).is_some()
                || is_unobserved(value)
                || members.values().any(is_told_in)
        }
        Value::Array(items) => items.iter().any(is_told_in),
        _ => false,
    }
}

/// Takes out of `composition` what `explicit` put into it.
pub(super) fn take_implied(composition: &mut Value) {
    if !is_told_in(composition) {
        return;
    }
    each_entry(composition, |entry, found| {
        if entry.get(PROVIDER) != Some(&found.provider) {
            return;
        }
        entry.remove(PROVIDER);
        if let Some(list) = entry.get_mut(OTHERS).and_then(Value::as_array_mut) {
            list.retain(|one| !found.others.contains(one));
            if list.is_empty() {
                entry.remove(OTHERS);
            }
        }
    });
}

/// Makes `change` to each entry of `composition` that has somebody else than the composer to name.
fn each_entry(composition: &mut Value, change: impl Fn(&mut Map<String, Value>, Providers)) {
    let whole = &*composition;
    let found: Vec<(String, Providers)> = entries(whole, "")
        .into_iter()
        .filter_map(|(at, entry)| Some((at, providers(whole, entry)?)))
        .collect();
    for (at, found) in found {
        if let Some(Value::Object(entry)) = composition.pointer_mut(&at) {
            change(entry, found);
        }
    }
}

/// Returns each entry below `value`, which stands at `at`, with its JSON pointer.
fn entries<'v>(value: &'v Value, at: &str) -> Vec<(String, &'v Value)> {
    let class = value.get("_type").and_then(Value::as_str);
    if class.is_some_and(|class| ENTRIES.contains(&class)) {
        return vec![(at.to_owned(), value)];
    }
    match value {
        Value::Object(members) => (members.iter())
            .flat_map(|(name, member)| entries(member, &format!("{at}/{name}")))
            .collect(),
        Value::Array(items) => (items.iter().enumerate())
            .flat_map(|(place, item)| entries(item, &format!("{at}/{place}")))
            .collect(),
        _ => Vec::new(),
    }
}

/// Returns who provides `entry` of the composition `whole`, `None` when that is its composer, and
/// when none of its results names an observer or was left without one.
fn providers(whole: &Value, entry: &Value) -> Option<Providers> {
    let results = results_in(entry);
    let observed: Vec<(&Value, Option<&Value>)> = results
        .iter()
        .filter_map(|result| Some((observer_of(result.as_object()?)?, origin_of(result))))
        .collect();
    if observed.is_empty() && !results.iter().any(|result| is_unobserved(result)) {
        return None;
    }
    let mut observers: Vec<&Value> = Vec::new();
    for (one, _) in &observed {
        if !observers.iter().any(|known| is_party(known, one)) {
            observers.push(one);
        }
    }
    if let [first] = observers.as_slice()
        && observed.len() == results.len()
    {
        let is_composer = (whole.get("composer")).is_some_and(|composer| is_party(composer, first));
        return (!is_composer).then(|| Providers {
            provider: (*first).clone(),
            others: Vec::new(),
        });
    }
    let laboratory = whole.pointer(LABORATORY).filter(|party| !party.is_null());
    // The audit of the composition is that of its last update, wherever the results came from.
    let origin = || {
        let first = observed.first()?.1?;
        (observed.iter().all(|(_, system)| *system == Some(first))).then_some(first)
    };
    let system = || {
        let name = origin().or_else(|| whole.pointer(SYSTEM))?.as_str()?;
        Some(json!({"_type": "PARTY_IDENTIFIED", "name": name}))
    };
    let provider = laboratory.cloned().or_else(system)?;
    let taking_part = |observer: &&Value| {
        json!({
            "_type": "PARTICIPATION",
            "function": {"_type": "DV_TEXT", "value": "observer"},
            "performer": observer,
        })
    };
    Some(Providers {
        provider,
        others: observers.iter().map(taking_part).collect(),
    })
}

#[cfg(test)]
mod tests {
    use openehr_mapping_core::composition::CanonicalComposition;
    use openehr_mapping_core::template::Generation;
    use serde_json::{Value, json};

    use super::{explicit, implied};

    /// The invented person `name`.
    fn person(name: &str) -> Value {
        json!({"_type": "PARTY_IDENTIFIED", "name": name})
    }

    /// A report by Olga with one result for each of `observers`, sent by LAB.
    fn report(observers: &[Option<&str>]) -> CanonicalComposition {
        let result = |observer: Option<&str>| {
            let mut node = json!({"_type": "CLUSTER",
                "archetype_node_id": "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1"});
            if let Some(name) = observer {
                node["feeder_audit"] = json!({"_type": "FEEDER_AUDIT", "originating_system_audit":
                    {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "LAB", "provider": person(name)}});
            }
            node
        };
        let items: Vec<Value> = observers.iter().copied().map(result).collect();
        let value = json!({"_type": "COMPOSITION", "composer": person("Olga"),
            "feeder_audit": {"originating_system_audit": {"system_id": "LAB"}},
            "content": [{"_type": "OBSERVATION", "data": {"items": items}}]});
        CanonicalComposition::new(value, "invented", Generation::Adl14)
    }

    /// The name of the provider of the entry of `report`, and of each who took part.
    fn named(report: &CanonicalComposition) -> (Option<String>, Vec<String>) {
        let entry = &report.value()["content"][0];
        let name = |party: &Value| party["name"].as_str().map(str::to_owned);
        let others = entry["other_participations"].as_array();
        let others = others.into_iter().flatten();
        (
            name(&entry["provider"]),
            others.filter_map(|one| name(&one["performer"])).collect(),
        )
    }

    #[test]
    fn an_entry_says_who_provides_it_where_the_composer_does_not() {
        let of = |name: &str| Some(name.to_owned());
        let both = || vec![String::from("Olga"), String::from("Omar")];
        for (observers, provider, others) in [
            (vec![None, None], None, vec![]),
            (vec![Some("Olga"), Some("Olga")], None, vec![]),
            (vec![Some("Omar"), Some("Omar")], of("Omar"), vec![]),
            (vec![Some("Olga"), Some("Omar")], of("LAB"), both()),
            (
                vec![Some("Olga"), None],
                of("LAB"),
                vec![String::from("Olga")],
            ),
        ] {
            let sent = report(&observers);
            let next = explicit(&sent);
            assert_eq!((provider, others), named(&next), "{observers:?}");
            assert_eq!(sent.value(), implied(&next).value(), "{observers:?}");
        }
    }

    #[test]
    fn a_provider_that_is_stated_stays() {
        let mut value = report(&[Some("Olga"), Some("Omar")]).value().clone();
        value["content"][0]["provider"] = person("Ines");
        let stated = CanonicalComposition::new(value, "invented", Generation::Adl14);
        assert_eq!(stated.value(), explicit(&stated).value());
        assert_eq!(stated.value(), implied(&stated).value());
    }
}
