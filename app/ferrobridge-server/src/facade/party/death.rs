// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an update of `Patient.deceased[x]` does to the death the record holds.
//!
//! The record holds the death as one node: whether the person died, when, and what no read
//! shows, such as who told of it. An update that says something else of the death says it of
//! that one node, so the flag and the date are the ones it sends. What no read shows stays
//! while the person is still dead, or still living: who told of a death says nothing of a
//! person who lives. The answer names what goes, an approximate date too, which a read does not
//! give. No specification governs it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the party is openEHR canonical JSON, the value seam of openehr-mapping-core"
)]

use fhir_types::codec::Value;
use fhirconnect::engine::kept::settled::agree;
use fhirconnect::engine::kept::settled::member;
use fhirconnect::engine::library::death;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::matching::node_id_matches;
use openehr_rm::v1_2::paths::RmPath;
use openehr_sdt::flat::navigate::Instance;
use serde_json::Value as Json;

use crate::facade::engine::entry::name_at;
use crate::facade::engine::entry::same;
use crate::facade::programs::Loaded;

/// The element that says whether, and when, a patient died.
const DECEASED: &str = "deceased";

/// The versions a merge of the party goes by, with the death settled, and what is said of
/// what went out of the record with it.
pub(super) struct Settled {
    /// The standing version, with the death the next one holds.
    pub(super) standing: Json,
    /// What a read shows of it, with the death that was sent.
    pub(super) base: Json,
    /// What is said of each element that went.
    pub(super) told: Vec<Warning>,
}

/// Returns the version `standing` and what a read shows of it, `base`, with the death that
/// `built`, the party that was sent, holds; `None` when the resource `sent` says of the death
/// what the read `shown` does, or the record holds none.
pub(super) fn settled(
    loaded: &Loaded,
    (standing, base, built): (&Json, &Json, &Json),
    (shown, sent): (&Value, &Value),
) -> Option<Settled> {
    if agree(shown, sent, DECEASED) {
        return None;
    }
    let path = path_of(loaded.program().mappings())?;
    let index = loaded.index();
    let place = |party: &Json| {
        let found = index.navigator().instances(party, path);
        found.first().map(Instance::pointer)
    };
    let at = place(standing)?;
    let stood = standing.pointer(&at)?;
    let (own, mut unread): (Vec<Json>, Vec<Json>) = items(stood).into_iter().partition(is_shown);
    // A date the record gives as approximate is not shown: the person reads as dead, with no date.
    let has_date = member(shown, DECEASED).is_some_and(|(_, value)| value.as_str().is_some());
    let near = own.iter().find(|item| !has_date && is_date(item));
    let near = near.map(|item| unseen(index, path, item));
    let mut settled = Settled {
        standing: standing.clone(),
        base: base.clone(),
        told: near.into_iter().collect(),
    };
    let mut gone: Vec<Warning> = unread.iter().map(|one| unseen(index, path, one)).collect();
    let Some(said) = place(built).and_then(|at| built.pointer(&at)) else {
        settled.told.append(&mut gone);
        return Some(settled);
    };
    let shown_at = place(base)?;
    let sent = items(said);
    let is_alike = match (flag_of(&own), flag_of(&sent)) {
        (Some(one), Some(other)) => same(one, other),
        _ => false,
    };
    let mut next = sent;
    if is_alike {
        next.append(&mut unread);
    } else {
        settled.told.append(&mut gone);
    }
    let mut death = stood.clone();
    death
        .as_object_mut()?
        .insert(String::from("items"), Json::Array(next));
    *settled.standing.pointer_mut(&at)? = death;
    *settled.base.pointer_mut(&shown_at)? = said.clone();
    Some(settled)
}

/// Returns the path of the node the rows of `mappings` keep the death in.
fn path_of(mappings: &[Mapping]) -> Option<&RmPath> {
    mappings.iter().find_map(|mapping| match mapping.method() {
        Method::Programmed { code, .. } if code == death::DECEASED_FLAG => {
            Some(mapping.openehr()?.node().rm_path())
        }
        _ => path_of(mapping.followed_by()),
    })
}

/// Returns the items of the cluster `death`.
fn items(death: &Json) -> Vec<Json> {
    let items = death.get("items").and_then(Json::as_array);
    items.cloned().unwrap_or_default()
}

/// Whether `item` stands at `port` of the functions that map the death.
fn is_at(item: &Json, port: &str) -> bool {
    let wanted = port.split_once('[').map(|(_, id)| id.trim_end_matches(']'));
    let id = item.get("archetype_node_id").and_then(Json::as_str);
    wanted
        .zip(id)
        .is_some_and(|(wanted, id)| node_id_matches(wanted, id))
}

/// Whether `item` is the flag or the date of a death.
fn is_shown(item: &Json) -> bool {
    death::PORTS.iter().any(|port| is_at(item, port))
}

/// Whether `item` is the date of a death, the second of [`death::PORTS`].
fn is_date(item: &Json) -> bool {
    death::PORTS.get(1).is_some_and(|port| is_at(item, port))
}

/// Returns the value of the flag among `items`, the first of [`death::PORTS`].
fn flag_of(items: &[Json]) -> Option<&Json> {
    let port = death::PORTS.first()?;
    items.iter().find(|item| is_at(item, port))?.get("value")
}

/// Returns what is said of `item`, an element of the death at `path` that no read shows and
/// that is no longer in the record.
fn unseen(index: &WebTemplateIndex, path: &RmPath, item: &Json) -> Warning {
    let id = item.get("archetype_node_id").and_then(Json::as_str);
    let at = format!("{path}/items[{}]", id.unwrap_or_default());
    let about = name_at(index, &at).unwrap_or_else(|| String::from("something else"));
    let at = Location::default()
        .with_fhir("Patient.deceased")
        .with_openehr(at);
    Warning::new(Loss::Unseen { about }, at)
}
