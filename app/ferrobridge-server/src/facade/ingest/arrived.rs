// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What of a Bundle its compositions hold, for a lane that tells its sender
//! what they do not. No specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use fhir_types::codec::Value;

use super::nodes::holds_node;
use super::plan::Mapped;
use super::results::without_indexes;
use super::standing::Asked;
use super::{Ingest, Provenance, Refused, UnmappedEntries};
use crate::facade::status;

/// Who is responsible for a result, whom the node of it names (`observers`).
pub(crate) const OBSERVER: &str = "Observation.performer";

/// The elements of a Bundle that are in the record.
#[derive(Debug, Clone, Default)]
pub struct Arrived {
    /// The path of each element that reached a composition, with no index, by
    /// the `fullUrl` of its resource.
    elements: BTreeMap<String, BTreeSet<String>>,
    /// The `fullUrl` of each entry the record held before.
    settled: BTreeSet<String>,
    /// The url of each extension of a resource whose value, or the data of it, reached a
    /// composition, by the `fullUrl` of the resource.
    extensions: BTreeMap<String, BTreeSet<String>>,
    /// The `fullUrl` of the first mapped entry whose composition holds something of a
    /// resource, by that of the resource.
    holders: BTreeMap<String, String>,
}

impl Arrived {
    /// Returns what the compositions of `mapped` hold of `entries`, of which
    /// the record held those at the places `settled` before.
    pub(super) fn of(mapped: &[Mapped], entries: &[Value], settled: &BTreeSet<usize>) -> Self {
        let mut elements: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut holders: BTreeMap<String, String> = BTreeMap::new();
        let mut extensions: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for entry in mapped {
            for arrival in &entry.arrived {
                let url = arrival.reference().unwrap_or(&entry.full_url);
                (holders.entry(url.to_owned())).or_insert_with(|| entry.full_url.clone());
                let paths = elements.entry(url.to_owned()).or_default();
                paths.extend(arrival.location().fhir().map(without_indexes));
                let path = arrival.location().fhir();
                if let Some(extension) = path.and_then(|path| extension_at(entries, url, path)) {
                    extensions
                        .entry(url.to_owned())
                        .or_default()
                        .insert(extension.to_owned());
                }
            }
        }
        for entry in mapped {
            for reached in entry
                .reached
                .iter()
                .filter(|reached| holds_node(entry, reached))
            {
                let paths = elements.entry(reached.reference().to_owned()).or_default();
                paths.insert(String::from(OBSERVER));
            }
        }
        let settled = settled
            .iter()
            .filter_map(|place| entries.get(*place)?.get("fullUrl")?.as_str())
            .map(str::to_owned)
            .collect();
        Self {
            elements,
            settled,
            extensions,
            holders,
        }
    }

    /// Returns the `fullUrl` of the mapped entry whose composition holds something of the
    /// resource `full_url`, `None` for one that was passed over or reached none.
    #[must_use]
    pub fn holder(&self, full_url: &str) -> Option<&str> {
        self.holders.get(full_url).map(String::as_str)
    }

    /// Whether the record holds something of the resource `full_url`.
    #[must_use]
    pub fn holds(&self, full_url: &str) -> bool {
        self.settled.contains(full_url) || self.elements.contains_key(full_url)
    }

    /// Whether the record holds the element at `path` of the resource
    /// `full_url`, a part of it, or what it is a part of.
    #[must_use]
    pub fn holds_element(&self, full_url: &str, path: &str) -> bool {
        let within = |part: &str, whole: &str| {
            part.strip_prefix(whole)
                .is_some_and(|below| below.is_empty() || below.starts_with('.'))
        };
        self.settled.contains(full_url)
            || self.elements.get(full_url).is_some_and(|paths| {
                (paths.iter()).any(|held| within(held, path) || within(path, held))
            })
    }

    /// Whether the record holds the value of the extension `extension` of the resource
    /// `full_url`.
    #[must_use]
    pub fn holds_extension(&self, full_url: &str, extension: &str) -> bool {
        let held = self.extensions.get(full_url);
        self.settled.contains(full_url) || held.is_some_and(|held| held.contains(extension))
    }

    /// Returns this without the resources at `dropped`, by their `fullUrl`, of which
    /// the record holds nothing.
    #[must_use]
    pub fn without(mut self, dropped: &BTreeSet<String>) -> Self {
        self.elements.retain(|url, _| !dropped.contains(url));
        self.extensions.retain(|url, _| !dropped.contains(url));
        self.settled.retain(|url| !dropped.contains(url));
        self.holders.retain(|url, _| !dropped.contains(url));
        self
    }

    /// Whether the record holds nothing of the Bundle.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty() && self.settled.is_empty()
    }

    /// Whether the record held an entry of the Bundle before.
    #[must_use]
    pub fn has_settled(&self) -> bool {
        !self.settled.is_empty()
    }
}

/// Returns the url of the extension whose value, or the data of it, stands at `path` of
/// the resource `full_url` of `entries`.
fn extension_at<'e>(entries: &'e [Value], full_url: &str, path: &str) -> Option<&'e str> {
    let (resource, rest) = path.split_once(".extension[")?;
    let (index, below) = rest.split_once(']')?;
    if resource.contains('.') || ![".value", ".value.data"].contains(&below) {
        return None;
    }
    let index: usize = index.parse().ok()?;
    let is_it = |entry: &&Value| entry.get("fullUrl").and_then(Value::as_str) == Some(full_url);
    let extensions = entries
        .iter()
        .find(is_it)?
        .get("resource")?
        .get("extension")?;
    extensions.as_array()?.get(index)?.get("url")?.as_str()
}

impl Ingest<'_> {
    /// Returns what the compositions of `bundle` would hold, of each entry that
    /// maps by itself, whatever becomes of the others. It writes nothing.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a template the CDR does not hold yet, and of a
    /// server that did not answer, since nothing is known of the entry then.
    pub async fn taken(
        &self,
        bundle: &Value,
        unmapped: UnmappedEntries,
        provenance: &Provenance,
    ) -> Result<Arrived, Refused> {
        let entries = bundle
            .get("entry")
            .and_then(Value::as_array)
            .unwrap_or_default();
        let partition = self
            .map_entries(entries, unmapped, provenance, &Asked)
            .await;
        if let Some(refused) = partition.refused {
            return Err(refused);
        }
        let mut unanswered = partition.failures;
        unanswered.retain(|issue| issue.code() == status::UPSTREAM.issue());
        if unanswered.is_empty() {
            Ok(Arrived::of(&partition.mapped, entries, &BTreeSet::new()))
        } else {
            Err(Refused::of(status::UPSTREAM.status(), unanswered))
        }
    }

    /// Returns what the record holds of `bundle`, of which this ingest passes over
    /// the entries that stood before: each is mapped as at its first delivery, so what
    /// the mapping leaves out of it is not taken for stored. It writes nothing.
    ///
    /// Where the Bundle no longer maps whole, what stood before counts as held.
    pub async fn arrivals(
        mut self,
        bundle: &Value,
        unmapped: UnmappedEntries,
        provenance: &Provenance,
    ) -> Arrived {
        let entries = bundle
            .get("entry")
            .and_then(Value::as_array)
            .unwrap_or_default();
        let settled = std::mem::take(&mut self.matched);
        let partition = self
            .map_entries(entries, unmapped, provenance, &Asked)
            .await;
        if partition.failures.is_empty() && partition.refused.is_none() {
            Arrived::of(&partition.mapped, entries, &BTreeSet::new())
        } else {
            Arrived::of(&partition.mapped, entries, &settled)
        }
    }
}
