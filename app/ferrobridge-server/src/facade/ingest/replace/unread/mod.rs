// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an entry holds and no read shows, when an update replaces the entry.
//!
//! The run that reads an entry names each element it did not read
//! ([`Loss::Unread`]), such as the cause of a diagnosis that another application
//! stored. A client never saw it and cannot send it, so it stays where it stood:
//!
//! - An element that stands in the entry itself stays, and so does one in a node the
//!   entry holds once.
//! - One in a node the entry can hold several of, such as one reaction of an allergy,
//!   stays with that node. The node is found again by what it says, never by its place:
//!   by all a read shows of it, or by the first element its definition requires, the
//!   name of the thing ([`Merge::named`]). When neither tells, the update is refused.
//! - One whose node the update takes out goes with it, and so does one whose place
//!   another value takes. The answer names each ([`Loss::Unseen`]).
//! - What was said of one diagnosis is not said of another. When the entry names
//!   something else and an element would stay, the update is refused.
//!
//! A value that a note quotes is read, so [`super::quoted`] decides on it before. The
//! members the reference model gives every entry, such as its `links`, stay as well
//! ([`MEMBERS`]). No specification governs it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::identity::ROOT_PATH;
use fhirconnect::engine::kept::settled::agree;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::outcome::Warning;
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::matching::node_id_matches;
use openehr_rm::v1_2::paths::RmPath;
use serde_json::Value as Json;

use super::Sent;
use super::merge::ENTRIES;
use super::merge::Mapped;
use super::merge::node_id;
use super::merge::unnamed;
use super::outside::element_of;
use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::engine::entry::name_at;
use crate::facade::engine::entry::nodes_at;
use crate::facade::engine::entry::same;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;

mod nodes;

use nodes::alone;
use nodes::bare;
use nodes::class;
use nodes::grouped;
use nodes::rest_of;
use nodes::said_at;
use nodes::says_something;
use nodes::spelled;
use nodes::step_id;

/// The members of an entry that say something of it and are no part of its content (openEHR
/// RM EHR IM, `ENTRY` and `CARE_ENTRY`; Common IM, `LOCATABLE`).
const MEMBERS: [&str; 6] = [
    "uid",
    "links",
    "feeder_audit",
    "provider",
    "workflow_id",
    "guideline_id",
];

/// The member of an entry that lists who else took part.
const OTHERS: &str = "other_participations";

/// The classes of a text (openEHR RM Data Types IM).
const TEXTS: [&str; 2] = ["DV_TEXT", "DV_CODED_TEXT"];

/// The path of the time of an event, from the event on.
const TIME: &str = "/time";

/// The classes of an event (openEHR RM Data Structures IM, `HISTORY.events`).
const EVENTS: [&str; 3] = ["EVENT", "POINT_EVENT", "INTERVAL_EVENT"];

/// An element of an entry that no read shows.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Unread {
    /// The way to it from the entry: attributes, each with the place in its list.
    way: Vec<String>,
    /// Its path in the terms of the template.
    path: String,
    /// The name the template gives it.
    name: String,
}

/// Why an update cannot be told apart from another one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unclear {
    /// The name of the node there are several of.
    node: String,
    /// The names of what one of them holds and no read shows.
    unread: BTreeSet<String>,
}

/// Where a node of the standing entry is in the one that was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// At this place of the list.
    At(usize),
    /// The update took it out.
    Gone,
}

/// Returns the composition of `sent` with each element of the entry `target` of
/// `standing` that `read`, the run over that entry alone in `view`, left unread, and
/// what is said of each that could not stay.
///
/// `None` when the entry holds none, or the resource maps to no entry.
///
/// # Errors
///
/// Returns a `422` that names the elements when it cannot be told where they belong,
/// and a `500` when the entries of a composition cannot be named.
pub(super) fn kept(
    program: &Loaded,
    mapped: &Mapped,
    (standing, target): (&CanonicalComposition, &Entry),
    (view, read): (&CanonicalComposition, &Outcome<Value>),
    sent: Sent<'_>,
) -> Result<Option<(CanonicalComposition, Vec<Warning>)>, Refused> {
    let index = program.index();
    let entry = engine::entry::entry_of(program.program(), index, sent.built)?;
    let viewed = engine::entry::entry_of(program.program(), index, view)?;
    let (Some(entry), Some(viewed), Some(stood)) = (entry, viewed, target.item(standing)) else {
        return Ok(None);
    };
    let Some(mut item) = entry.item(sent.built).cloned() else {
        return Ok(None);
    };
    let is_whole = target.identity_path() == ROOT_PATH;
    let root = program
        .program()
        .root_at(target.root())
        .and_then(|root| root.node())
        .and_then(|node| index.node_by_flat_id(node).ok())
        .map(|node| unnamed(node.aql_path().as_str()));
    let at = if is_whole {
        String::new()
    } else {
        root.unwrap_or_default()
    };
    let mut unread = unread(index, view, read.warnings())?;
    let own = viewed.pointer().split('/').skip(1).count();
    let below = format!("{}/", viewed.pointer());
    unread.retain_mut(|one| {
        let is_own = one.pointer().starts_with(&below);
        one.way.drain(..own.min(one.way.len()));
        is_own && (!is_whole || is_mapped(mapped, stood, &one.way))
    });
    let kind = program.program().resource().as_str();
    let mut merge = Merge {
        index,
        mapped,
        read: read.value(),
        document: sent.document,
        kind,
        told: Vec::new(),
        stays: BTreeSet::new(),
    };
    let every: Vec<&Unread> = unread.iter().collect();
    merge
        .node((stood, &mut item), &at, (every.as_slice(), 0))
        .map_err(|unclear| {
            refused(&format!(
                "the record holds {} in one of several {}, which a read does not show, and this update does not tell which of them it is about, so nothing is changed. Send that part as the server gives it, or take it out in one update and send the new one in the next",
                listed(&unclear.unread),
                unclear.node
            ))
        })?;
    if !is_whole {
        if !merge.stays.is_empty() && merge.is_about_another((stood, &item), &at) {
            return Err(refused(&format!(
                "this {kind} names something else than the record does, and the record holds {} beside it, which a read does not show and which was said of what it names now. Nothing is changed: send this as a new resource, or have the application that wrote the record take that out first",
                listed(&merge.stays)
            )));
        }
        members(mapped, (stood, &mut item), &at);
    }
    let told = merge.told;
    Ok(entry.replaced(sent.built, item).map(|built| (built, told)))
}

/// Returns the refusal that says `why`.
fn refused(why: &str) -> Refused {
    Refused::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(IssueType::NotSupported).diagnosing(why),
    )
}

/// Returns what is said when no read could show the standing entry, so nobody can tell what
/// of it went.
pub(super) fn unreadable() -> Warning {
    let about = String::from("what this server cannot read of the entry");
    Warning::new(Loss::Unseen { about }, Location::default())
}

/// Returns `names` as one text.
fn listed(names: &BTreeSet<String>) -> String {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    names.join(", ")
}

impl Unread {
    /// Returns the JSON pointer of its way.
    fn pointer(&self) -> String {
        self.way.iter().fold(String::new(), |mut pointer, step| {
            pointer.push('/');
            pointer.push_str(step);
            pointer
        })
    }

    /// Returns what is said of it when it is no longer in the record.
    fn unseen(&self) -> Warning {
        let about = self.name.clone();
        let at = Location::default().with_openehr(self.path.clone());
        Warning::new(Loss::Unseen { about }, at)
    }
}

/// Returns each element of `view` that `warnings` say no mapping read, with its way from
/// the composition on.
///
/// # Errors
///
/// Returns a `422` when one is not where the run named it: what is not found is not kept.
fn unread(
    index: &WebTemplateIndex,
    view: &CanonicalComposition,
    warnings: &[Warning],
) -> Result<Vec<Unread>, Refused> {
    let mut found = BTreeSet::new();
    for warning in warnings {
        let Loss::Unread { ref node } = *warning.loss() else {
            continue;
        };
        let path = warning.location().openehr().unwrap_or_default();
        let ways = path
            .parse::<RmPath>()
            .map(|path| ways(index, view.value(), path))
            .unwrap_or_default();
        if ways.is_empty() {
            return Err(refused(&format!(
                "the record holds the element {node}, which a read does not show, and it is not found again, so nothing is changed"
            )));
        }
        for way in ways {
            let path = spelled(view.value(), &way);
            let name = name_at(index, &path).unwrap_or_else(|| node.clone());
            found.insert(Unread { way, path, name });
        }
    }
    Ok(found.into_iter().collect())
}

/// Returns the way to the element `path` names in `composition`: one, or that of each
/// element there without a value, whose null flavour the path of the value does not reach.
fn ways(index: &WebTemplateIndex, composition: &Json, mut path: RmPath) -> Vec<Vec<String>> {
    let split =
        |pointer: &str| -> Vec<String> { pointer.split('/').skip(1).map(str::to_owned).collect() };
    let is_value = |path: &RmPath| {
        path.segments
            .last()
            .is_some_and(|last| last.attribute == "value")
    };
    if let Some(one) = index.navigator().instances(composition, &path).first() {
        let mut way = split(&one.pointer());
        if is_value(&path) {
            way.pop();
        }
        return vec![way];
    }
    if !is_value(&path) {
        return Vec::new();
    }
    path.segments.pop();
    index
        .navigator()
        .instances(composition, &path)
        .iter()
        .filter(|element| element.value().get("value").is_none_or(Json::is_null))
        .map(|element| split(&element.pointer()))
        .collect()
}

/// Whether `way` leads into an entry of the composition `whole` that the program maps.
/// Every other entry stays by itself ([`super::merge::around`]).
fn is_mapped(mapped: &Mapped, whole: &Json, way: &[String]) -> bool {
    let mut held = Some(whole);
    for step in way {
        held = held.and_then(|held| match held.as_array() {
            Some(items) => items.get(step.parse::<usize>().ok()?),
            None => held.get(step),
        });
        let Some(node) = held else {
            return false;
        };
        if ENTRIES.contains(&class(node)) {
            return mapped.knows(node_id(node));
        }
    }
    false
}

/// What is unread below one node, and how many steps of each way lead to that node.
type Below<'a, 'u> = (&'a [&'u Unread], usize);

/// One update of an entry.
struct Merge<'a> {
    /// The template.
    index: &'a WebTemplateIndex,
    /// What the rows of the program map.
    mapped: &'a Mapped,
    /// What the standing entry reads as.
    read: &'a Value,
    /// The resource that was sent.
    document: &'a Value,
    /// The type of the resource.
    kind: &'a str,
    /// What is said of each element that could not stay.
    told: Vec<Warning>,
    /// The names of those that stay.
    stays: BTreeSet<String>,
}

impl Merge<'_> {
    /// Puts what is unread below `stood`, the node at `at`, into `item`, the same node as
    /// it was sent.
    fn node(
        &mut self,
        (stood, item): (&Json, &mut Json),
        at: &str,
        (unread, depth): Below<'_, '_>,
    ) -> Result<(), Unclear> {
        for (attribute, below) in grouped(unread, depth) {
            let Some(held) = stood.get(attribute) else {
                continue;
            };
            let next = depth.saturating_add(1);
            if let Some(stands) = held.as_array() {
                let taken = item.as_object_mut().and_then(|item| item.remove(attribute));
                let mut sent = match taken {
                    Some(Json::Array(sent)) => sent,
                    _ => Vec::new(),
                };
                self.list(
                    (stands, &mut sent),
                    &format!("{at}/{attribute}"),
                    (below.as_slice(), next),
                )?;
                if let Some(item) = item.as_object_mut().filter(|_| !sent.is_empty()) {
                    item.insert(attribute.to_owned(), Json::Array(sent));
                }
                continue;
            }
            let is_leaf = below.iter().any(|one| one.way.len() == next);
            match item.get_mut(attribute).filter(|sent| !sent.is_null()) {
                Some(sent) if is_leaf => {
                    if !same(sent, held) {
                        self.told.extend(below.iter().map(|one| one.unseen()));
                    }
                }
                Some(sent) => {
                    let at = format!("{at}/{attribute}[{}]", step_id(held));
                    self.node((held, sent), &at, (below.as_slice(), next))?;
                }
                None => {
                    if let Some(item) = item.as_object_mut() {
                        item.insert(attribute.to_owned(), alone(held, (below.as_slice(), next)));
                        self.stay(&below);
                    }
                }
            }
        }
        Ok(())
    }

    /// Puts what is unread in the nodes `stands`, the list at `list`, into `sent`.
    fn list(
        &mut self,
        (stands, sent): (&[Json], &mut Vec<Json>),
        list: &str,
        (unread, depth): Below<'_, '_>,
    ) -> Result<(), Unclear> {
        let next = depth.saturating_add(1);
        let held: BTreeMap<usize, Vec<&Unread>> = grouped(unread, depth)
            .into_iter()
            .filter_map(|(place, below)| Some((place.parse().ok()?, below)))
            .collect();
        let all = Siblings {
            stands,
            held: &held,
            depth: next,
            sent: sent.clone(),
        };
        let mut added = Vec::new();
        for (&place, below) in &held {
            let Some(stood) = stands.get(place) else {
                continue;
            };
            let at = format!("{list}[{}]", step_id(stood));
            if below.iter().any(|one| one.way.len() == next) {
                if self.takes(&all.sent, stood, &at) {
                    added.push((place, stood.clone()));
                    self.stay(below);
                } else if stood.get("value").is_some_and(|value| !value.is_null())
                    && !all.sent.iter().any(|one| same(one, stood))
                {
                    self.told.extend(below.iter().map(|one| one.unseen()));
                }
                continue;
            }
            match self.found(&all, place, &at)? {
                Some(Found::At(there)) => {
                    if let Some(item) = sent.get_mut(there) {
                        self.node((stood, item), &at, (below.as_slice(), next))?;
                    }
                }
                // A cluster that only groups, such as the qualifiers of a diagnosis, holds what
                // is unread with nothing beside it as well.
                Some(Found::Gone) if class(stood) == "CLUSTER" && self.naming(&at).is_none() => {
                    added.push((place, alone(stood, (below.as_slice(), next))));
                    self.stay(below);
                }
                Some(Found::Gone) => self.told.extend(below.iter().map(|one| one.unseen())),
                None => {
                    added.push((place, stood.clone()));
                    self.stay(below);
                }
            }
        }
        for (place, node) in added {
            sent.insert(place.min(sent.len()), node);
        }
        Ok(())
    }

    /// Adds `below` to what stays.
    fn stay(&mut self, below: &[&Unread]) {
        self.stays.extend(below.iter().map(|one| one.name.clone()));
    }

    /// Whether there is room for the element `stood`, the node at `at`, beside `sent`: none of
    /// `sent` says the same, and none has the only place the template gives it.
    fn takes(&self, sent: &[Json], stood: &Json, at: &str) -> bool {
        let is_told_by_name = nodes_at(self.index, at).len() > 1;
        !sent.iter().any(|one| {
            same(one, stood)
                || (self.stands_once(at)
                    && node_id_matches(node_id(stood), node_id(one))
                    && (!is_told_by_name || one.get("name") == stood.get("name")))
        })
    }

    /// Whether the template lets one node stand at `at`, and no more.
    fn stands_once(&self, at: &str) -> bool {
        at.parse::<RmPath>()
            .is_ok_and(|path| self.index.allows_one(&path))
    }

    /// Returns where the node at `place` of `all`, which stands at `at` and holds something
    /// unread, is in what was sent; `None` for one no read shows anything of, which nothing
    /// that was sent can be.
    ///
    /// # Errors
    ///
    /// Returns [`Unclear`] when what was sent may be that node, changed, or another one.
    fn found(
        &self,
        all: &Siblings<'_, '_>,
        place: usize,
        at: &str,
    ) -> Result<Option<Found>, Unclear> {
        let Some(own) = all.stands.get(place) else {
            return Ok(None);
        };
        let of_kind = |node: &Json| node_id_matches(node_id(own), node_id(node));
        let shown: Vec<(usize, Json)> = all
            .stands
            .iter()
            .enumerate()
            .filter(|(_, node)| of_kind(node))
            .filter_map(|(place, _)| Some((place, all.shown(place)?)))
            .collect();
        let sent: Vec<(usize, Json)> = all
            .sent
            .iter()
            .enumerate()
            .filter(|(_, node)| of_kind(node))
            .map(|(place, node)| (place, bare(node)))
            .collect();
        let once = self.stands_once(at);
        let Some((_, mine)) = shown.iter().find(|(at, _)| *at == place) else {
            return Ok(match sent.as_slice() {
                [(there, _)] if once => Some(Found::At(*there)),
                _ => None,
            });
        };
        if sent.is_empty() {
            return Ok(Some(Found::Gone));
        }
        let rank = shown.iter().position(|(at, _)| *at == place);
        if shown.len() == sent.len() && self.is_untouched(at) {
            let there = rank.and_then(|rank| sent.get(rank));
            return Ok(there.map(|(there, _)| Found::At(*there)));
        }
        let unclear = || Unclear {
            node: name_at(self.index, at).unwrap_or_else(|| node_id(own).to_owned()),
            unread: all
                .held
                .get(&place)
                .into_iter()
                .flatten()
                .map(|one| one.name.clone())
                .collect(),
        };
        let alike = |of: &[(usize, Json)]| -> Vec<usize> {
            of.iter()
                .filter(|(_, node)| same(node, mine))
                .map(|(place, _)| *place)
                .collect()
        };
        let (twins, equal) = (alike(&shown), alike(&sent));
        if !equal.is_empty() {
            let is_one = twins
                .iter()
                .all(|twin| all.stands.get(*twin).is_some_and(|twin| same(twin, own)));
            if equal.len() < twins.len() && !is_one {
                return Err(unclear());
            }
            let rank = twins.iter().position(|twin| *twin == place);
            let there = rank.and_then(|rank| equal.get(rank));
            return Ok(Some(there.map_or(Found::Gone, |there| Found::At(*there))));
        }
        let left: Vec<&(usize, Json)> = sent
            .iter()
            .filter(|(_, node)| !shown.iter().any(|(_, stands)| same(stands, node)))
            .collect();
        if left.is_empty() {
            return Ok(Some(Found::Gone));
        }
        let name = self.naming(at).filter(|name| !once || name != TIME);
        match (name, left.as_slice()) {
            (Some(name), _) => {
                let said = said_at(mine, &name);
                let is_named = |node: &Json| !said.is_empty() && said_at(node, &name) == said;
                let mut others = shown.iter().filter(|(_, node)| is_named(node));
                let is_only = others.next().is_some() && others.next().is_none();
                let mut named = left.iter().filter(|(_, node)| is_named(node));
                match (named.next(), named.next()) {
                    (Some((there, _)), None) if is_only => Ok(Some(Found::At(*there))),
                    _ => Err(unclear()),
                }
            }
            (None, [(there, _)]) if once => Ok(Some(Found::At(*there))),
            _ => Err(unclear()),
        }
    }

    /// Whether the resource says each element that is written at `at` as the standing entry
    /// reads, so nothing there was changed and the nodes stand in the order they were read.
    fn is_untouched(&self, at: &str) -> bool {
        let mut rows = self.mapped.rows(at).peekable();
        rows.peek().is_some()
            && rows.all(|element| {
                let element = element.filter(|path| {
                    path.strip_prefix(self.kind)
                        .is_some_and(|rest| rest.starts_with('.'))
                });
                element
                    .and_then(|path| element_of(path))
                    .is_some_and(|name| agree(self.read, self.document, name))
            })
    }

    /// Returns the path, from the node at `at` on, of the first text its definition requires:
    /// the name of the thing, such as the diagnosis, the substance or the device. `None` for a
    /// node that requires none, and for an event, which its time tells apart.
    fn naming(&self, at: &str) -> Option<String> {
        let own = nodes_at(self.index, at);
        if own.iter().any(|node| EVENTS.contains(&node.rm_type())) {
            return Some(String::from(TIME));
        }
        let required = |path: &str| {
            let nodes = nodes_at(self.index, path);
            nodes
                .iter()
                .all(|node| self.index.requires(node) && !node.repeats())
        };
        self.index.nodes().find_map(|node| {
            let is_text = TEXTS.contains(&node.rm_type()) || node.rm_type() == "ELEMENT";
            let path = unnamed(node.aql_path().as_str());
            let path = path.strip_suffix("/value").unwrap_or(&path);
            let below = rest_of(path, at).filter(|below| is_text && below.ends_with(']'))?;
            let mut above = at.to_owned();
            let is_required = below.split('/').skip(1).all(|step| {
                above.push('/');
                above.push_str(step);
                required(&above)
            });
            is_required.then(|| below.to_owned())
        })
    }

    /// Whether the entry `item` at `at` names something else than `stood`.
    fn is_about_another(&self, (stood, item): (&Json, &Json), at: &str) -> bool {
        let Some(name) = self.naming(at) else {
            return false;
        };
        if said_at(stood, &name) == said_at(item, &name) {
            return false;
        }
        !self.is_untouched(&format!("{at}{name}"))
    }
}

/// The nodes of one list, as they stand and as they were sent.
struct Siblings<'a, 'u> {
    /// Those that stand.
    stands: &'a [Json],
    /// What is unread in each of them, by its place.
    held: &'a BTreeMap<usize, Vec<&'u Unread>>,
    /// How many steps of each way lead to them.
    depth: usize,
    /// Those that were sent.
    sent: Vec<Json>,
}

impl Siblings<'_, '_> {
    /// Returns what a read shows of the one at `place`, `None` when that is nothing.
    fn shown(&self, place: usize) -> Option<Json> {
        let node = self.stands.get(place)?;
        let below: &[&Unread] = self.held.get(&place).map_or(&[], Vec::as_slice);
        let mut shown = node.clone();
        for one in below {
            let way = one.way.get(self.depth..).unwrap_or_default();
            let pointer: String = way.iter().flat_map(|step| ["/", step]).collect();
            // `bare` leaves out what is null, so the place of each of the others stays true.
            if let Some(unread) = shown.pointer_mut(&pointer) {
                *unread = Json::Null;
            }
        }
        let shown = bare(&shown);
        (below.is_empty() || says_something(&shown)).then_some(shown)
    }
}

/// Gives the entry `item` at `at` each of [`MEMBERS`] that `stood` has, that was not sent and
/// that no row writes, and who else took part in a function no row writes.
fn members(mapped: &Mapped, (stood, item): (&Json, &mut Json), at: &str) {
    let Some(item) = item.as_object_mut() else {
        return;
    };
    for name in MEMBERS {
        let member = stood.get(name).filter(|member| !member.is_null());
        if let Some(member) = member
            && !item.contains_key(name)
            && !mapped.writes(&format!("{at}/{name}"))
        {
            item.insert(name.to_owned(), member.clone());
        }
    }
    let others = |member: Option<&Json>| -> Vec<Json> {
        member.and_then(Json::as_array).cloned().unwrap_or_default()
    };
    let path = format!("{at}/{OTHERS}");
    let mut stay = others(stood.get(OTHERS));
    let sent = others(item.get(OTHERS));
    stay.retain(|one| !mapped.writes_participation(&path, one) && !sent.contains(one));
    stay.extend(sent);
    if !stay.is_empty() {
        item.insert(String::from(OTHERS), Json::Array(stay));
    }
}
