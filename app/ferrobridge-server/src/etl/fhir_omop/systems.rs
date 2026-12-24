// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which OHDSI vocabularies a FHIR code system is looked up in.
//!
//! No publication connects the two, so the bridge holds no list of its own.
//! The site states them in `[etl.code_systems]`. For a system it does not
//! state, the guide's own `ConceptMap`s are the evidence: each names the OMOP
//! concept of a code, and when the loaded `CONCEPT` table holds that concept
//! under the same code, its vocabulary is the vocabulary of the code's
//! system. This is worked out on each run from the vocabulary the site
//! loaded. A system neither settles is written as concept 0 and named in the
//! run report. No specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use crate::structuremap::engine::vocabulary::Systems;

/// The system the guide's maps write an OMOP concept id in.
const OMOP: &str = "https://fhir-terminology.ohdsi.org";

/// The codes a guide's `ConceptMap`s give an OMOP concept, by code system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence(BTreeMap<String, BTreeSet<(String, i32)>>);

impl Evidence {
    /// Adds each code that `map`, a `ConceptMap`, calls equivalent to one
    /// OMOP concept.
    pub(super) fn add(&mut self, map: &serde_json::Value) {
        let list = |value: &serde_json::Value, name: &str| {
            value
                .get(name)
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let text = |value: &serde_json::Value, name: &str| {
            value
                .get(name)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        for group in list(map, "group") {
            let Some(source) = text(&group, "source") else {
                continue;
            };
            if text(&group, "target").as_deref() != Some(OMOP) {
                continue;
            }
            let system = source
                .split_once('|')
                .map_or(source.as_str(), |(system, _version)| system);
            for element in list(&group, "element") {
                let Some(code) = text(&element, "code") else {
                    continue;
                };
                for target in list(&element, "target") {
                    // NOTE: FHIR R5 ConceptMap.group.element.target.relationship; only `equivalent`
                    // says the concept is the code's own.
                    if text(&target, "relationship").as_deref() != Some("equivalent") {
                        continue;
                    }
                    if let Some(concept) = text(&target, "code").and_then(|id| id.parse().ok()) {
                        self.0
                            .entry(system.to_owned())
                            .or_default()
                            .insert((code.clone(), concept));
                    }
                }
            }
        }
    }

    /// Returns every concept the maps name.
    #[must_use]
    pub fn concepts(&self) -> Vec<i32> {
        let named: BTreeSet<i32> = self.0.values().flatten().map(|(_, id)| *id).collect();
        named.into_iter().collect()
    }

    /// Returns the vocabulary of each system, where `held`, the vocabulary
    /// and the code the loaded `CONCEPT` table has for a concept, settles one.
    ///
    /// A concept held under another code is no evidence: the guide maps a
    /// code of a small value set to a concept of another vocabulary. A system
    /// whose codes lie in several vocabularies is settled by none.
    #[must_use]
    pub fn settled(&self, held: &BTreeMap<i32, (String, String)>) -> Systems {
        self.0
            .iter()
            .fold(Systems::default(), |systems, (system, codes)| {
                let vocabularies: BTreeSet<&str> = codes
                    .iter()
                    .filter_map(|(code, concept)| {
                        let (vocabulary, own) = held.get(concept)?;
                        (own == code).then_some(vocabulary.as_str())
                    })
                    .collect();
                let mut settled = vocabularies.into_iter();
                match (settled.next(), settled.next()) {
                    (Some(one), None) => systems.with(system, one),
                    _ => systems.without(system),
                }
            })
    }
}
