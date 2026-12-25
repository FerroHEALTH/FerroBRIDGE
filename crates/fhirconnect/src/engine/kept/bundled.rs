// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the composition does not hold of a resource and of the entries of its
//! Bundle the run entered beside it.
//!
//! A document's `Composition` references its entries, and a prescription its
//! medicine. For this check each such entry is held as if the resource
//! contained it, so one rule ([`super::missing`], [`super::settled`]) answers
//! for a contained resource and for an entry alike. No specification governs
//! it: our own design.

use std::collections::BTreeMap;

use fhir_types::codec::Value;

use super::Missing;
use super::contained;
use super::missing;
use super::settled::may_come_back;
use super::settled::settled;
use crate::engine::arrival::Arrival;
use crate::resolve::program::Program;

/// One element the composition does not hold, and the resource it is of.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Lost {
    entry: Option<String>,
    missing: Missing,
}

impl Lost {
    /// Returns the literal reference to the entry the element is of, `None`
    /// for the resource the run mapped and what it contains.
    #[must_use]
    pub fn entry(&self) -> Option<&str> {
        self.entry.as_deref()
    }

    /// Returns the element, its path starting at the type of its resource.
    #[must_use]
    pub const fn missing(&self) -> &Missing {
        &self.missing
    }
}

/// The resource a run mapped, holding the entries it entered as contained
/// resources.
#[derive(Debug)]
struct Joined {
    /// The resource with those entries in it.
    document: Value,
    /// How many resources it contained itself.
    own: usize,
    /// The literal reference of each entry, in the order they were added.
    literals: Vec<String>,
}

impl Joined {
    /// Joins to `document` each entry `arrived` names that `resolve` answers.
    fn new(document: &Value, arrived: &[Arrival], resolve: &dyn Fn(&str) -> Option<Value>) -> Self {
        let mut literals: Vec<String> = Vec::new();
        let mut entries = Vec::new();
        for literal in arrived
            .iter()
            .filter_map(Arrival::reference)
            .filter(|literal| !literal.starts_with('#'))
        {
            if literals.iter().any(|known| known == literal) {
                continue;
            }
            if let Some(entry) = resolve(literal) {
                literals.push(literal.to_owned());
                entries.push(entry);
            }
        }
        let local: BTreeMap<&str, String> = literals
            .iter()
            .enumerate()
            .map(|(at, literal)| (literal.as_str(), name(at)))
            .collect();
        let mut held = contained(document).to_vec();
        let own = held.len();
        let mut joined = pointed(document, &local);
        if let Value::Object(members) = &mut joined
            && !entries.is_empty()
        {
            for (at, entry) in entries.iter().enumerate() {
                let mut entry = pointed(entry, &local);
                if let Value::Object(resource) = &mut entry {
                    let id = name(at).trim_start_matches('#').to_owned();
                    resource.insert(String::from("id"), Value::String(id));
                }
                held.push(entry);
            }
            members.insert(String::from("contained"), Value::Array(held));
        }
        Self {
            document: joined,
            own,
            literals,
        }
    }

    /// Returns `arrived` with each entry named as the contained resource it
    /// is here.
    fn arrived(&self, arrived: &[Arrival]) -> Vec<Arrival> {
        arrived
            .iter()
            .map(|arrival| {
                self.literals
                    .iter()
                    .position(|literal| Some(literal.as_str()) == arrival.reference())
                    .map_or_else(|| arrival.clone(), |at| arrival.through(name(at)))
            })
            .collect()
    }

    /// Returns `missing` as the element of the entry it is of.
    fn lost(&self, missing: Missing) -> Lost {
        let of = missing
            .path()
            .split_once(".contained[")
            .and_then(|(_, rest)| rest.split_once(']'))
            .and_then(|(index, rest)| Some((index.parse::<usize>().ok()?, rest)))
            .and_then(|(index, rest)| Some((index.checked_sub(self.own)?, index, rest)));
        let Some((at, index, rest)) = of else {
            return Lost {
                entry: None,
                missing,
            };
        };
        let kind = contained(&self.document)
            .get(index)
            .and_then(|resource| resource.get("resourceType")?.as_str())
            .unwrap_or_default();
        let path = format!("{kind}{rest}");
        Lost {
            entry: self.literals.get(at).cloned(),
            missing: missing.named(path),
        }
    }
}

/// Returns the reference the entry at `at` is contained under.
fn name(at: usize) -> String {
    format!("#ferrobridge-entry-{at}")
}

/// Returns `value` with each reference `local` names pointing at the
/// contained resource it is joined as.
fn pointed(value: &Value, local: &BTreeMap<&str, String>) -> Value {
    match value {
        Value::Object(members) => Value::Object(
            members
                .iter()
                .map(|(key, member)| {
                    let to = (key == "reference")
                        .then(|| member.as_str().and_then(|literal| local.get(literal)))
                        .flatten();
                    let member = to.map_or_else(
                        || pointed(member, local),
                        |named| Value::String(named.clone()),
                    );
                    (key.clone(), member)
                })
                .collect(),
        ),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| pointed(item, local)).collect())
        }
        other => other.clone(),
    }
}

/// What a run did not store of a resource and of the entries it entered, to be
/// held against what the composition reads back as.
#[derive(Debug)]
pub struct Check {
    /// The resource with its entries.
    joined: Joined,
    /// What reached no value of the composition.
    found: Vec<Missing>,
    /// Whether mapping the composition back out can tell more.
    asks_back: bool,
}

impl Check {
    /// Returns the check of `document`, whose run through `program` stored
    /// what `arrived` names; `resolve` answers the resource a literal reference
    /// names in the Bundle.
    #[must_use]
    pub fn new(
        program: &Program,
        document: &Value,
        arrived: &[Arrival],
        resolve: &dyn Fn(&str) -> Option<Value>,
    ) -> Self {
        let joined = Joined::new(document, arrived, resolve);
        let found = missing(program, &joined.document, &joined.arrived(arrived));
        let asks_back = may_come_back(program, &joined.document, &found);
        Self {
            joined,
            found,
            asks_back,
        }
    }

    /// Whether the composition has to be mapped back out to answer.
    ///
    /// Mapping it costs a run of its own, and one that writes nothing of what
    /// is missing tells nothing.
    #[must_use]
    pub const fn asks_back(&self) -> bool {
        self.asks_back
    }

    /// Returns each element that does not come back, `back` the resource the
    /// composition reads as and those created beside it, `None` when it was
    /// not asked or does not read back.
    #[must_use]
    pub fn lost(self, back: Option<(&Value, &[Value])>) -> Vec<Lost> {
        let found = match back {
            Some((resource, created)) => {
                settled(self.found, &self.joined.document, resource, created)
            }
            None => self.found,
        };
        let joined = self.joined;
        found
            .into_iter()
            .map(|missing| joined.lost(missing))
            .collect()
    }
}
