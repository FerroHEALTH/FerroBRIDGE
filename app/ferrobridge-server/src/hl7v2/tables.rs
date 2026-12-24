// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the terminology server holds the table maps the face asks it for.
//!
//! The bridge holds no code list of its own: every value of an HL7 table is
//! translated on the `[terminology]` server through HL7's map of that table.
//! The face starts once the server says which of them it holds. A server
//! that does not answer yet, and one that holds none, is asked again
//! ([`crate::boot`]); one that lacks some is reported by name, and the codes
//! of those tables stay as the sender wrote them and are counted. No
//! specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use ferrobridge_hl7v2::map::maps::{Kind, Map, MappedVia, Maps};
use ferrobridge_term::client::Client;
use ferrobridge_term::error::Error;
use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};

/// The code system whose content the terminology server's site licenses
/// itself, so a map of its codes comes with no package that may be shared.
const SNOMED_CT: &str = "http://snomed.info/sct";

/// Why the face cannot start on the terminology server yet.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TablesError {
    /// The server did not say whether it holds a map.
    #[error("the terminology server did not say whether it holds {url}")]
    Unanswered {
        /// The canonical URL of the map.
        url: String,
        /// Why.
        #[source]
        source: Box<Error>,
    },
    /// The server holds no table map at all.
    #[error(
        "the terminology server holds none of the {asked} HL7 table maps a message is read with: load HL7's package hl7.fhir.uv.v2mappings into it"
    )]
    NoneHeld {
        /// How many maps were asked for.
        asked: usize,
    },
}

impl TablesError {
    /// Returns whether the same question can be answered later: the server is
    /// not up yet, or nobody loaded the maps yet.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Unanswered { source, .. } => source.is_retryable(),
            Self::NoneHeld { .. } => true,
        }
    }
}

/// Returns the table maps of `maps` a row translates a value through, by id.
#[must_use]
pub fn asked(maps: &Maps) -> BTreeMap<&'static str, &Map> {
    let named: BTreeSet<&str> = maps
        .maps()
        .flat_map(|map| &map.rows)
        .filter_map(|row| match &row.mapped_via {
            Some(MappedVia::Table(id)) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    named
        .into_iter()
        .filter_map(|id| maps.get(id))
        .filter(|map| map.kind == Kind::Table && !map.groups.is_empty())
        .map(|map| (map.id, map))
        .collect()
}

/// Returns whether `map` lists codes a site has to license itself.
fn licensed(map: &Map) -> bool {
    map.groups
        .iter()
        .any(|group| group.source == SNOMED_CT || group.target == SNOMED_CT)
}

/// The table maps the terminology server was found to lack.
#[derive(Debug, Clone)]
pub struct Tables {
    /// The client the server is asked through.
    client: Client,
    /// The canonical URL of each map it lacks, by id.
    missing: Arc<Mutex<BTreeMap<&'static str, String>>>,
}

impl Tables {
    /// Asks the server behind `client` for each table map of `maps`.
    ///
    /// A map of SNOMED CT codes is left to the site: its absence is logged
    /// and not reported as a fault.
    ///
    /// # Errors
    ///
    /// Returns [`TablesError::Unanswered`] when the server does not answer a
    /// search, and [`TablesError::NoneHeld`] when it holds none of the maps.
    pub async fn open(client: Client, maps: &Maps) -> Result<Self, TablesError> {
        let asked = asked(maps);
        let absent = absent(
            &client,
            asked.iter().map(|(&id, map)| (id, map.url.clone())),
        )
        .await?;
        if !asked.is_empty() && absent.len() == asked.len() {
            return Err(TablesError::NoneHeld { asked: asked.len() });
        }
        let (left, missing): (BTreeMap<_, _>, BTreeMap<_, _>) = absent
            .into_iter()
            .partition(|(id, _)| asked.get(id).is_some_and(|map| licensed(map)));
        if !left.is_empty() {
            tracing::info!(
                maps = ids(&left),
                "the terminology server holds no map of these tables, whose codes are SNOMED CT's to license; their codes stay as sent"
            );
        }
        if !missing.is_empty() {
            tracing::warn!(
                maps = ids(&missing),
                "the terminology server lacks these HL7 table maps; their codes stay as sent and are counted"
            );
        }
        Ok(Self {
            client,
            missing: Arc::new(Mutex::new(missing)),
        })
    }

    /// Returns the ids of the maps the server was last found to lack.
    #[must_use]
    pub fn missing(&self) -> Vec<&'static str> {
        self.lacking().into_keys().collect()
    }

    /// Returns a copy of what the server lacks.
    fn lacking(&self) -> BTreeMap<&'static str, String> {
        // NOTE: no specification governs this: our own design; the list is replaced whole, so a
        // poisoned lock still holds a usable one.
        self.missing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Returns `maps` without those the server behind `client` holds.
async fn absent(
    client: &Client,
    maps: impl Iterator<Item = (&'static str, String)>,
) -> Result<BTreeMap<&'static str, String>, TablesError> {
    let mut absent = BTreeMap::new();
    for (id, url) in maps {
        match client.concept_map_count(&url).await {
            Ok(0) => {
                absent.insert(id, url);
            }
            Ok(_) => {}
            Err(source) => {
                return Err(TablesError::Unanswered {
                    url,
                    source: Box::new(source),
                });
            }
        }
    }
    Ok(absent)
}

/// Returns the ids of `maps` as one line.
fn ids(maps: &BTreeMap<&'static str, String>) -> String {
    maps.keys().copied().collect::<Vec<_>>().join(", ")
}

impl HealthIndicator for Tables {
    fn name(&self) -> &'static str {
        "hl7v2-table-maps"
    }

    /// Asks again for the maps that were missing, so a map loaded later
    /// clears the report with no restart.
    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            let before = self.lacking();
            if before.is_empty() {
                return Outcome::up();
            }
            let now = match absent(&self.client, before.into_iter()).await {
                Ok(now) => now,
                Err(error) => return Outcome::degraded(crate::indicators::reason(&error)),
            };
            let outcome = if now.is_empty() {
                Outcome::up()
            } else {
                Outcome::degraded(format!("the terminology server lacks {}", ids(&now)))
            };
            *self.missing.lock().unwrap_or_else(PoisonError::into_inner) = now;
            outcome
        })
    }
}
