// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the terminology server holds the table maps the face asks it for.
//!
//! The bridge holds no code list of its own: every value of an HL7 table is
//! translated on the `[terminology]` server through HL7's map of that table.
//! The face takes a message once the server has said which of them it holds.
//! Until then, while the server does not answer or holds none, a message is
//! answered `AR`, and the next one asks again; the other lanes do not wait
//! for it. A server that lacks some maps is reported by name, and the codes
//! of those tables stay as the sender wrote them and are counted. No
//! specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ferrobridge_hl7v2::map::maps::{Kind, Map, MappedVia, Maps};
use ferrobridge_term::client::Client;
use ferrobridge_term::error::Error;
use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};
use tokio::sync::Mutex;

/// The code system whose content the terminology server's site licenses
/// itself, so a map of its codes comes with no package that may be shared.
const SNOMED_CT: &str = "http://snomed.info/sct";

/// Why the face cannot take a message yet.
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

/// The canonical URL of each map a server lacks, by id.
type Missing = BTreeMap<&'static str, String>;

/// The table maps the terminology server holds, as it last said.
#[derive(Debug, Clone)]
pub struct Tables {
    /// The client the server is asked through.
    client: Client,
    /// The maps the server lacks, `None` until it said which.
    missing: Arc<Mutex<Option<Missing>>>,
}

impl Tables {
    /// Returns the table maps of the server behind `client`, which is not
    /// asked yet.
    #[must_use]
    pub fn new(client: Client) -> Self {
        Self {
            client,
            missing: Arc::default(),
        }
    }

    /// Returns the ids of the maps the server lacks, asking it for each one a
    /// message is read through until it has answered once.
    ///
    /// A map of SNOMED CT codes is left to the site: its absence is logged
    /// and not reported as a fault.
    ///
    /// # Errors
    ///
    /// Returns [`TablesError::Unanswered`] when the server does not answer a
    /// search, and [`TablesError::NoneHeld`] when it holds none of the maps.
    pub async fn missing(&self) -> Result<Vec<&'static str>, TablesError> {
        let mut known = self.missing.lock().await;
        if let Some(missing) = known.as_ref() {
            return Ok(missing.keys().copied().collect());
        }
        let missing = first(&self.client).await?;
        let ids = missing.keys().copied().collect();
        *known = Some(missing);
        Ok(ids)
    }
}

/// Asks the server behind `client` for every table map of the running
/// mapping, and returns those it lacks and a package could have given it.
async fn first(client: &Client) -> Result<Missing, TablesError> {
    let asked = asked(Maps::corrected());
    let absent = absent(client, asked.iter().map(|(&id, map)| (id, map.url.clone()))).await?;
    if absent.len() == asked.len() {
        return Err(TablesError::NoneHeld { asked: asked.len() });
    }
    let (left, missing): (Missing, Missing) = absent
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
    Ok(missing)
}

/// Returns `maps` without those the server behind `client` holds.
async fn absent(
    client: &Client,
    maps: impl Iterator<Item = (&'static str, String)>,
) -> Result<Missing, TablesError> {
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
fn ids(maps: &Missing) -> String {
    maps.keys().copied().collect::<Vec<_>>().join(", ")
}

impl HealthIndicator for Tables {
    fn name(&self) -> &'static str {
        "hl7v2-table-maps"
    }

    /// Asks again for what the server lacked, so a map loaded later clears the
    /// report with no restart. A server that has not answered yet, or holds
    /// none of the maps, is degraded and never down: the other lanes serve.
    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            if let Err(error) = self.missing().await {
                return Outcome::degraded(format!(
                    "every HL7 v2 message is answered AR: {}",
                    crate::indicators::reason(&error)
                ));
            }
            let before = self.missing.lock().await.clone().unwrap_or_default();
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
            *self.missing.lock().await = Some(now);
            outcome
        })
    }
}
