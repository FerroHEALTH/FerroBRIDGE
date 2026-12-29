// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The pairing of a contribution's versions with the entries sent, and the
//! tie-break on content when two entries share one `FEEDER_AUDIT` key.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]

use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::audit::unhandled;
use openehr_mapping_core::composition::filled::unrecorded;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::cdr::ids::ContributionUid;

use super::Mapped;
use super::Refused;
use super::Scope;
use super::refusal::unbound;

/// What names the item one composition was mapped from: the
/// `originating_system_item_ids[0]` type and id and the
/// `originating_system_audit.version_id` the engine writes into its
/// `FEEDER_AUDIT`
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/common.html#_feeder_audit_class>).
#[derive(Debug, Clone, PartialEq, Eq)]
struct AuditKey {
    /// The item's type.
    item_type: Option<String>,
    /// The item's id.
    item_id: Option<String>,
    /// The item's version.
    version_id: Option<String>,
}

impl AuditKey {
    /// Returns the key the `FEEDER_AUDIT` of `composition` states.
    fn of(composition: &Composition) -> Self {
        let audit = composition.feeder_audit.as_ref();
        let item = audit
            .and_then(|audit| audit.originating_system_item_ids.as_deref())
            .and_then(<[_]>::first);
        Self {
            item_type: item.and_then(|item| item.r#type.clone()),
            item_id: item.map(|item| item.id.clone()),
            version_id: audit.and_then(|audit| audit.originating_system_audit.version_id.clone()),
        }
    }
}

/// Returns the JSON pointer of every `DV_DATE_TIME` in `composition` whose
/// value is `instant`, the clock reading the run defaulted from.
///
/// The engine hands its one instant to the Simplified Formats builder as the
/// `ctx/time` default, which fills `EVENT_CONTEXT.start_time`,
/// `HISTORY.origin`, `EVENT.time` and `ACTION.time` wherever no mapping wrote
/// them (master06 §time), and fills each time nobody stated with it, verbatim,
/// so a value equal to it is one the clock supplied.
fn clock_filled(composition: &serde_json::Value, instant: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![(String::new(), composition)];
    while let Some((pointer, node)) = pending.pop() {
        match node {
            serde_json::Value::Object(members) => {
                let is_instant = members.get("_type").and_then(serde_json::Value::as_str)
                    == Some("DV_DATE_TIME")
                    && members.get("value").and_then(serde_json::Value::as_str) == Some(instant);
                if is_instant {
                    found.push(pointer);
                    continue;
                }
                for (name, member) in members {
                    let step = name.replace('~', "~0").replace('/', "~1");
                    pending.push((format!("{pointer}/{step}"), member));
                }
            }
            serde_json::Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    pending.push((format!("{pointer}/{index}"), item));
                }
            }
            _ => {}
        }
    }
    found.sort();
    found
}

/// Whether the composition `sent`, mapped at `instant`, and a stored one
/// carry the same content.
///
/// The comparison masks what differs between two mappings of one resource and
/// is no content of the source: the `uid` the CDR assigns, the one an order got
/// when it was written ([`super::order::identified`]), the time the bridge
/// handled it at and the record of what its composer was filled with
/// ([`unhandled`]), and every time the run filled from its clock
/// ([`clock_filled`]), whatever the stored composition holds at that place.
/// What says that a time or the composer was filled is compared: one stated
/// before and left out now is a change, and so is a party filled before and
/// stated now, or a time an earlier release filled and did not name.
pub(super) fn same_content(sent: &Composition, instant: &str, stored: &Composition) -> bool {
    match (canonical(sent), canonical(stored)) {
        (Some(sent), Some(held)) => alike(sent, instant, held),
        _ => false,
    }
}

/// Whether the composition `sent`, mapped at `instant`, and a stored one are of
/// one entry of a message, whichever release stored it: [`same_content`],
/// leaving out what says that a time or the composer was filled, and what the bridge
/// names the item by. That is one for all entries of a message, and it says too what a
/// time of its visit was read from, which changes with the messages between.
fn same_entry(sent: &Composition, instant: &str, stored: &Composition) -> bool {
    match (canonical(sent), canonical(stored)) {
        (Some(sent), Some(held)) => alike(of_entry(sent), instant, of_entry(held)),
        _ => false,
    }
}

/// Returns `composition` with nothing but what tells an entry from the others of its
/// message.
fn of_entry(composition: serde_json::Value) -> serde_json::Value {
    let mut composition = unrecorded(composition);
    let audit = composition.get_mut("feeder_audit");
    if let Some(audit) = audit.and_then(serde_json::Value::as_object_mut) {
        audit.remove("feeder_system_item_ids");
    }
    composition
}

/// Returns `composition` as canonical JSON without its `uid`, without that of an
/// order in it, without what its audit says of the handling alone and without the provider of its
/// results that follows from them.
fn canonical(composition: &Composition) -> Option<serde_json::Value> {
    let mut composition = composition.clone();
    composition.uid = None;
    // NOTE: no specification governs this: our own design; a composition that
    // does not read back as JSON cannot be compared, so it matches nothing.
    openehr_its::json::to_canonical_json(&composition)
        .parse()
        .ok()
        .map(unhandled)
        .map(|mut composition| {
            unnamed(&mut composition);
            super::providers::take_implied(&mut composition);
            composition
        })
}

/// Whether `sent`, mapped at `instant`, and `held` are the same but for the
/// times the clock filled.
fn alike(mut sent: serde_json::Value, instant: &str, mut held: serde_json::Value) -> bool {
    for pointer in clock_filled(&sent, instant) {
        for tree in [&mut sent, &mut held] {
            if let Some(slot) = tree.pointer_mut(&pointer) {
                *slot = serde_json::Value::Null;
            }
        }
    }
    sent == held
}

/// Takes the `uid` from every `INSTRUCTION` of `node`.
fn unnamed(node: &mut serde_json::Value) {
    match node {
        serde_json::Value::Object(members) => {
            if members.get("_type").and_then(serde_json::Value::as_str) == Some("INSTRUCTION") {
                members.remove("uid");
            }
            members.values_mut().for_each(unnamed);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(unnamed),
        _ => {}
    }
}

/// Returns the entry each committed version is the composition of, one
/// version per entry with its stored composition, in entry order.
///
/// `stored` is each version the contribution named with the composition the
/// CDR holds for it. A version matches an entry when its `FEEDER_AUDIT` names
/// the entry's item ([`AuditKey`]); where several entries name one item, as
/// the entries of one message do, it must also carry the entry's content
/// ([`same_entry`]: the CDR-assigned `uid` and every time the run filled
/// from its clock are masked, so a re-sent Bundle mapped at another instant
/// still matches). Entries that name one item and carry one content, as two
/// `POST` entries of one resource do, are interchangeable, so each version
/// such entries match takes the first of them still unplaced. A version that
/// matches no entry under [`Scope::Whole`], or an entry two versions match or
/// none, refuses the whole answer. No specification governs the matching:
/// our own design.
pub(super) fn pair(
    contribution: &ContributionUid,
    mapped: &[Mapped],
    stored: Vec<(ObjectVersionId, Composition)>,
    scope: Scope,
) -> Result<Vec<(ObjectVersionId, Composition)>, Refused> {
    let keys: Vec<AuditKey> = mapped
        .iter()
        .map(|entry| AuditKey::of(&entry.composition))
        .collect();
    let mut placed: Vec<Option<(ObjectVersionId, Composition)>> = vec![None; mapped.len()];
    for (version, composition) in stored {
        let key = AuditKey::of(&composition);
        let sharing = keys.iter().filter(|candidate| **candidate == key).count();
        let matching: Vec<usize> = mapped
            .iter()
            .zip(&keys)
            .enumerate()
            .filter(|(_, (entry, candidate))| {
                **candidate == key
                    && (sharing == 1
                        || same_entry(&entry.composition, &entry.instant, &composition))
            })
            .map(|(index, _)| index)
            .collect();
        if matching.is_empty() && scope == Scope::Part {
            continue;
        }
        let interchangeable = matching
            .iter()
            .find(|index| placed.get(**index).is_some_and(Option::is_none));
        let index = match (matching.as_slice(), interchangeable) {
            ([only], _) => only,
            ([_, _, ..], Some(first)) => first,
            _ => {
                return Err(unbound(
                    contribution,
                    &format!(
                        "its version {} matches {} of the entries sent, where it must match one",
                        version.value(),
                        matching.len()
                    ),
                ));
            }
        };
        let slot = placed.get_mut(*index).ok_or_else(|| {
            unbound(
                contribution,
                &format!("its version {} matches no entry", version.value()),
            )
        })?;
        if slot.is_some() {
            let full_url = mapped
                .get(*index)
                .map_or("an entry", |entry| entry.full_url.as_str());
            return Err(unbound(
                contribution,
                &format!("two of its versions match {full_url}"),
            ));
        }
        *slot = Some((version, composition));
    }
    placed
        .into_iter()
        .zip(mapped)
        .map(|(slot, entry)| {
            slot.ok_or_else(|| {
                unbound(
                    contribution,
                    &format!("none of its versions matches {}", entry.full_url),
                )
            })
        })
        .collect()
}

/// An entry whose version is looked for in an earlier commit of its message.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sought<'e> {
    /// The composition as the entry maps to it.
    pub(super) composition: &'e Composition,
    /// The instant it was mapped at.
    pub(super) instant: &'e str,
    /// The container of the composition the entry changes, when it changes one.
    pub(super) container: Option<&'e str>,
}

impl Sought<'_> {
    /// Whether `version` of `stored` is what an earlier delivery of the entry stored.
    ///
    /// What changes a composition was stored as a part of that one, so its container
    /// tells it. What makes one is told by all it says, never by its message alone.
    fn is(&self, version: &ObjectVersionId, stored: &Composition) -> bool {
        self.container.map_or_else(
            || {
                AuditKey::of(self.composition) == AuditKey::of(stored)
                    && same_entry(self.composition, self.instant, stored)
            },
            |container| version.object_id_str() == container,
        )
    }
}

/// What of an earlier commit each entry of its message is.
#[derive(Debug)]
pub(super) struct Paired {
    /// The version of each entry, `None` for one the commit does not hold.
    pub(super) placed: Vec<Option<(ObjectVersionId, Composition)>>,
    /// The versions that are none of the entries.
    pub(super) left: Vec<(ObjectVersionId, Composition)>,
}

/// Pairs each of `entries` with its own version among `stored`, those of an earlier
/// commit of the message, which can hold more of it and less than is left now.
pub(super) fn pair_each(
    entries: &[Sought<'_>],
    stored: Vec<(ObjectVersionId, Composition)>,
) -> Paired {
    let mut placed: Vec<Option<(ObjectVersionId, Composition)>> = vec![None; entries.len()];
    let mut left = Vec::new();
    for (version, composition) in stored {
        let mut open = placed.iter_mut().zip(entries);
        let own = open.find(|(slot, entry)| slot.is_none() && entry.is(&version, &composition));
        match own {
            Some((slot, _)) => *slot = Some((version, composition)),
            None => left.push((version, composition)),
        }
    }
    Paired { placed, left }
}

#[cfg(test)]
mod tests {
    use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

    use super::{Paired, Sought, pair_each};

    /// Returns the first version of the container that ends in `last`.
    fn version(last: char) -> ObjectVersionId {
        let uid = format!("3c9d6a70-0000-4000-8000-00000000000{last}::ferrobridge.test::1");
        ObjectVersionId::new(uid).expect("a version")
    }

    /// Both are of one message, so nothing but what they say tells them apart.
    #[test]
    fn an_entry_never_takes_the_version_of_another_one_of_its_message() {
        let (penicillin, mut peanut) = (by_one_party(false), by_one_party(false));
        peanut.archetype_node_id = String::from("openEHR-EHR-COMPOSITION.other.v1");
        let entry = |composition| Sought {
            composition,
            instant: "2026-12-04T10:00:00Z",
            container: None,
        };
        let stored = vec![
            (version('a'), penicillin.clone()),
            (version('b'), peanut.clone()),
        ];
        let Paired { placed, left } = pair_each(&[entry(&peanut)], stored.clone());
        let of = |found: &[(ObjectVersionId, _)]| -> Vec<ObjectVersionId> {
            found.iter().map(|(version, _)| version.clone()).collect()
        };
        let placed: Vec<_> = placed.into_iter().flatten().collect();
        assert_eq!(vec![version('b')], of(&placed), "its own");
        assert_eq!(vec![version('a')], of(&left), "the other one is named");

        let Paired { placed, left } = pair_each(&[entry(&peanut)], stored[..1].to_vec());
        assert!(placed[0].is_none(), "alone it is still not its own");
        assert_eq!(vec![version('a')], of(&left));
    }

    /// What it changes holds more than the entry says.
    #[test]
    fn an_entry_that_changes_a_composition_takes_the_version_of_that_one() {
        let (sent, stored) = (by_one_party(false), by_one_party(true));
        let own = version('b');
        let entry = Sought {
            composition: &sent,
            instant: "2026-12-04T10:00:00Z",
            container: Some(own.object_id_str()),
        };
        let found = pair_each(
            &[entry],
            vec![(version('a'), sent.clone()), (own.clone(), stored)],
        );
        let placed = found.placed[0].as_ref().map(|(version, _)| version);
        assert_eq!(Some(&own), placed);
        assert_eq!(1, found.left.len());
    }

    /// A composition by one party, as canonical JSON, whose audit names the
    /// composer as filled when `filled`.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn by_one_party(filled: bool) -> openehr_rm::v1_2::composition::composition::Composition {
        let code = |terminology: &str, code: &str| {
            serde_json::json!({
                "_type": "CODE_PHRASE", "code_string": code,
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": terminology}
            })
        };
        let mut value = serde_json::json!({
            "_type": "COMPOSITION",
            "archetype_node_id": "openEHR-EHR-COMPOSITION.report.v1",
            "name": {"_type": "DV_TEXT", "value": "Report"},
            "language": code("ISO_639-1", "en"),
            "territory": code("ISO_3166-1", "NL"),
            "category": {
                "_type": "DV_CODED_TEXT", "value": "event", "defining_code": code("openehr", "433")
            },
            "composer": {"_type": "PARTY_IDENTIFIED", "name": "Dana Doctor"},
            "feeder_audit": {
                "_type": "FEEDER_AUDIT",
                "originating_system_audit": {"_type": "FEEDER_AUDIT_DETAILS", "system_id": "bridge"}
            }
        });
        if filled {
            value["feeder_audit"]["feeder_system_item_ids"] = serde_json::json!([{
                "_type": "DV_IDENTIFIER", "issuer": "bridge", "id": "/composer", "type": "defaulted"
            }]);
        }
        openehr_its::json::from_canonical_json(&value.to_string()).expect("the composition reads")
    }

    #[test]
    fn a_resource_that_now_states_the_filled_party_has_other_content() {
        let (filled, stated) = (by_one_party(true), by_one_party(false));
        let instant = "2026-09-25T10:00:00Z";
        assert!(super::same_content(&filled, instant, &filled));
        assert!(super::same_content(&stated, instant, &stated));
        assert!(!super::same_content(&stated, instant, &filled));
        assert!(
            super::same_entry(&stated, instant, &filled),
            "a release up to 0.0.43 listed a stated composer too"
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn the_uid_an_order_got_when_it_was_written_is_not_compared() {
        let mut stored = serde_json::json!({
            "_type": "COMPOSITION",
            "content": [
                { "_type": "INSTRUCTION", "uid": { "value": "a" }, "narrative": "walk" },
                { "_type": "EVALUATION", "uid": { "value": "b" } }
            ]
        });
        super::unnamed(&mut stored);
        assert_eq!(
            serde_json::json!({
                "_type": "COMPOSITION",
                "content": [
                    { "_type": "INSTRUCTION", "narrative": "walk" },
                    { "_type": "EVALUATION", "uid": { "value": "b" } }
                ]
            }),
            stored
        );
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn the_clock_mask_names_every_date_time_at_the_instant_and_nothing_else() {
        let instant = "2026-09-25T10:00:00.123456789Z";
        let composition = serde_json::json!({
            "_type": "COMPOSITION",
            "context": {
                "_type": "EVENT_CONTEXT",
                "start_time": { "_type": "DV_DATE_TIME", "value": instant }
            },
            "content": [{
                "_type": "OBSERVATION",
                "data": {
                    "_type": "HISTORY",
                    "origin": { "_type": "DV_DATE_TIME", "value": instant },
                    "events": [{
                        "_type": "POINT_EVENT",
                        "time": { "_type": "DV_DATE_TIME", "value": "2026-09-13T10:00:00+02:00" }
                    }]
                },
                "name": { "_type": "DV_TEXT", "value": instant }
            }]
        });
        assert_eq!(
            vec![
                String::from("/content/0/data/origin"),
                String::from("/context/start_time"),
            ],
            super::clock_filled(&composition, instant),
            "a mapped time and a text that reads like the instant stay compared"
        );
    }
}
