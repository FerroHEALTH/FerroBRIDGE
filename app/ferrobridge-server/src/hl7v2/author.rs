// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who each composition of a message has as its composer.
//!
//! A message can hold several orders or reports, each in a group of its own
//! with its ORC, its OBR and its OBX segments (HL7 v2.5.1 §4.4 and §7.3), and
//! each can name another doctor. A composition takes its composer from the
//! group its resource was written from and never from another one. That an
//! order is found by the group of its ORC or OBR is our own design.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Item, Location, Message, Parsed, Segment};
use fhir_types::codec::Value;

use crate::facade::engine::Composer;
use crate::hl7v2::origin::{clinician_of, person};

/// The segments of one order that name somebody, each by its place in the
/// message.
#[derive(Debug, Default)]
struct Order {
    /// Its ORC and OBR.
    requests: Vec<usize>,
    /// Its OBX segments.
    results: Vec<usize>,
    /// Whether it has its OBR.
    requested: bool,
}

impl Order {
    /// Notes the segment `id` at `place` when it names somebody.
    fn hold(&mut self, id: &str, place: usize) {
        match id {
            "ORC" | "OBR" => self.requests.push(place),
            "OBX" => self.results.push(place),
            _ => {}
        }
    }
}

/// The orders of a message.
#[derive(Debug, Default)]
struct Orders {
    /// Each order, in message order.
    each: Vec<Order>,
    /// What stands in no order, such as the text of a letter.
    outside: Order,
    /// The order each segment stands in, by its place in the message; one that
    /// stands in none is left out.
    of: BTreeMap<usize, usize>,
}

impl Orders {
    /// Returns the orders of `parsed`. With none, whatever names somebody is of
    /// the message itself, one its structure has no place for too.
    fn of(parsed: &Parsed) -> Self {
        let mut orders = Self::default();
        orders.enter(parsed.items(), None);
        if orders.each.is_empty() {
            orders.outside = Order::default();
            for (place, segment) in parsed.message().segments().iter().enumerate() {
                orders.outside.hold(segment.id(), place);
            }
        }
        orders
    }

    /// Reads the segments and groups `items`, which stand in the order `outer`.
    ///
    /// A group with an ORC or an OBR of its own is an order, but for the group
    /// that holds the OBR of the ORC around it (`OML_O21`, `OBSERVATION_REQUEST`).
    fn enter(&mut self, items: &[Item], outer: Option<usize>) {
        let holds = |id: &str| {
            items
                .iter()
                .any(|item| matches!(item, Item::Segment(placed) if placed.node.segment.id == id))
        };
        let (controlled, requested) = (holds("ORC"), holds("OBR"));
        let mut order = outer;
        if controlled || requested {
            let awaiting = outer
                .filter(|_| !controlled)
                .and_then(|outer| self.each.get_mut(outer))
                .filter(|outer| !outer.requested);
            if let Some(awaiting) = awaiting {
                awaiting.requested = true;
            } else {
                order = Some(self.each.len());
                self.each.push(Order {
                    requested,
                    ..Order::default()
                });
            }
        }
        for item in items {
            match item {
                Item::Segment(placed) => {
                    if let Some(order) = order {
                        self.of.insert(placed.index, order);
                    }
                    let held = match order {
                        Some(order) => self.each.get_mut(order),
                        None => Some(&mut self.outside),
                    };
                    if let Some(held) = held {
                        held.hold(placed.node.segment.id, placed.index);
                    }
                }
                Item::Group(group) => self.enter(&group.items, order),
            }
        }
    }

    /// Returns the ORC, OBR and OBX segments that say who is responsible for
    /// what was written from the segment at `place`.
    ///
    /// What stands in no order, such as a letter or a visit, is of the one order
    /// of the message as well, and of none when there are several.
    fn around(&self, place: Option<usize>) -> Vec<usize> {
        let order = place.and_then(|place| self.of.get(&place));
        let held: Vec<&Order> = match (order, self.each.as_slice()) {
            (Some(order), _) => self.each.get(*order).into_iter().collect(),
            (None, [one]) => vec![&self.outside, one],
            (None, _) => vec![&self.outside],
        };
        held.into_iter()
            .flat_map(|order| order.requests.iter().chain(&order.results))
            .copied()
            .collect()
    }
}

/// Who the compositions of a message name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Authors {
    /// The composer of what the     /// The composer of what the entry with each `fullUrl` becomes. An entry
    /// whose group names nobody is left out.
    pub by_entry: BTreeMap<String, Composer>,
    /// The first OBX, from one, whose responsible observer (OBX-16) is another
    /// person than the author of its report.
    pub another: Option<usize>,
}

/// Returns who the entries of `bundle` have as their composer.
///
/// The maps made `bundle` of `parsed` and wrote each entry from the segment that
/// `origins` has at its place. An entry added since is a report of results that
/// have such a segment.
///
/// The author of a report is the first responsible observer among its own
/// results, and that of one result its own.
#[must_use]
pub fn authors(parsed: &Parsed, bundle: &Value, origins: &[Option<Location>]) -> Authors {
    let message = parsed.message();
    let segments = message.segments();
    let orders = Orders::of(parsed);
    let operators: Vec<&Segment> = segments
        .iter()
        .filter(|segment| segment.id() == "EVN")
        .collect();
    let entries = bundle.get("entry").and_then(Value::as_array);
    let entries = entries.unwrap_or_default();
    let written = written(message, entries, origins);
    let mut found = Authors::default();
    for entry in entries {
        let (Some(url), Some(resource)) = (url_of(entry), entry.get("resource")) else {
            continue;
        };
        let own = written.get(url).copied();
        let results = match own {
            Some(own) if is_result(segments, own) => BTreeSet::from([own]),
            _ => results_of(resource, &written),
        };
        let around = orders.around(own.or_else(|| results.first().copied()));
        let named: Vec<&Segment> = around
            .iter()
            .filter(|place| results.is_empty() || !is_result(segments, **place))
            .chain(&results)
            .filter_map(|place| segments.get(*place))
            .chain(operators.iter().copied())
            .collect();
        if let Some(composer) = clinician_of(message, &named) {
            found.by_entry.insert(url.to_owned(), composer);
        }
        if found.another.is_none() && is_mapped(resource) {
            found.another = another(segments, &results);
        }
    }
    found
}

/// Returns the place in `message` of the segment that each of `entries` was
/// written from, by its `fullUrl`.
fn written<'b>(
    message: &Message,
    entries: &'b [Value],
    origins: &[Option<Location>],
) -> BTreeMap<&'b str, usize> {
    let mut counted: BTreeMap<&str, usize> = BTreeMap::new();
    let mut places: BTreeMap<(&str, usize), usize> = BTreeMap::new();
    for (place, segment) in message.segments().iter().enumerate() {
        let sequence = counted.entry(segment.id()).or_default();
        *sequence = sequence.saturating_add(1);
        places.insert((segment.id(), *sequence), place);
    }
    entries
        .iter()
        .zip(origins)
        .filter_map(|(entry, origin)| {
            let origin = origin.as_ref()?;
            let place = places.get(&(origin.segment.as_ref(), origin.sequence))?;
            Some((url_of(entry)?, *place))
        })
        .collect()
}

/// Returns the `fullUrl` of `entry`.
fn url_of(entry: &Value) -> Option<&str> {
    entry.get("fullUrl")?.as_str()
}

/// Returns the place in the message of each result the report `resource` lists,
/// by the segment that wrote it.
fn results_of(resource: &Value, written: &BTreeMap<&str, usize>) -> BTreeSet<usize> {
    let listed = resource.get("result").and_then(Value::as_array);
    listed
        .unwrap_or_default()
        .iter()
        .filter_map(|result| written.get(result.get("reference")?.as_str()?).copied())
        .collect()
}

/// Whether the one of `segments` at `place` is a result.
fn is_result(segments: &[Segment], place: usize) -> bool {
    segments
        .get(place)
        .is_some_and(|segment| segment.id() == "OBX")
}

/// Whether `resource` claims a profile, so a mapping takes it.
fn is_mapped(resource: &Value) -> bool {
    let profiles = resource.get("meta").and_then(|meta| meta.get("profile"));
    profiles
        .and_then(Value::as_array)
        .is_some_and(|profiles| !profiles.is_empty())
}

/// Returns the first of `results`, by its number among the OBX of `segments`,
/// whose responsible observer is another person than the first one they name.
fn another(segments: &[Segment], results: &BTreeSet<usize>) -> Option<usize> {
    let mut observers = results.iter().filter_map(|place| {
        let observer = segments.get(*place)?.field(16)?;
        Some((*place, observer.repetitions().first().and_then(person)?))
    });
    let (_, author) = observers.next()?;
    let (place, _) = observers.find(|(_, observer)| !is_same(&author, observer))?;
    let before = segments.iter().take(place.saturating_add(1));
    Some(before.filter(|segment| segment.id() == "OBX").count())
}

/// Whether two names are of one person: by their numbers when both have one.
fn is_same(one: &Composer, other: &Composer) -> bool {
    match (&one.id, &other.id) {
        (Some(one), Some(other)) => one == other,
        _ => one.name == other.name,
    }
}
