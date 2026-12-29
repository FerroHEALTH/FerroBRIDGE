// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an entry holds and no read shows, when an update replaces the entry.
//!
//! The run that reads an entry names each element it did not read
//! ([`Loss::Unread`]), such as the cause of a diagnosis that another application
//! stored. A client never saw it and cannot send it, so it stays where it stood:
//!
//! - An element that stands in the entry itself stays, and so does one in a node that is
//!   still there. Of several nodes of one kind, such as the reactions of an allergy, the
//!   update is about the one [`pairs`] finds; where two could be meant, it is refused.
//! - What was said of one thing is not said of another. When the entry, or such a node, is
//!   about something else after the update, all that no read shows of it goes, and so it does
//!   when the update takes the node out. Nothing of it stays behind as a node of its own.
//! - What a new value makes untrue goes with the old value: what says a dosage again in
//!   another form ([`Mapped::outdated`]), the day of the last update ([`LAST_UPDATED`]), and
//!   the rest of a concept that stands for several elements ([`Merge::said_as`]).
//! - What stands in a slot that the template keeps open has no node there, so no run names it.
//!   It is unread like the rest ([`beyond()`]).
//! - Words that a row writes by itself, such as that nobody stated a time, are the resource
//!   that was sent before: what is sent now decides whether they stand ([`Mapped::words`]).
//!
//! A value that a read says it has no form for is known to the client by its place alone, so only
//! another value takes that place. An element sent there without one, such as the reason a read
//! gave or any other, says nothing of the value: it gives way, and the value stays
//! ([`Lists::gives_way`]). A node that can stand several times is filled once as many values are
//! sent as stood there ([`Lists::is_filled`]): one no read shows goes then. Only the values of one
//! element of the resource count together, whatever the template names them
//! ([`Merge::is_of_one_element`]).
//!
//! The answer names each element that goes ([`Loss::Unseen`]), and in one line those that stay
//! beside something the update changes ([`Loss::StillHeld`]). An element that is shown and that no
//! row writes, such as the severity of a diagnosis, stays when the update sends it back
//! ([`Mapped::one_way`]).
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
use fhirconnect::engine::kept::settled::alike;
use fhirconnect::engine::kept::settled::member;
use fhirconnect::engine::outcome::Location;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::outcome::Warning;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::filled::Stated;
use openehr_mapping_core::composition::filled::unrecorded;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::matching::node_id_matches;
use openehr_rm::v1_2::paths::RmPath;
use serde_json::Value as Json;

use super::Sent;
use super::mapped::Mapped;
use super::mapped::own_element;
use super::mapped::unnamed;
use super::merge::ENTRIES;
use super::merge::node_id;
use super::merge::nodes_below;
use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::engine::entry::name_at;
use crate::facade::engine::entry::nodes_at;
use crate::facade::engine::entry::same;
use crate::facade::ingest::Refused;
use crate::facade::ingest::arrived::OBSERVER;
use crate::facade::ingest::known::keep_uids;
use crate::facade::ingest::observers;
use crate::facade::programs::Loaded;

mod beyond;
mod nodes;
mod pairs;
mod strengths;

use beyond::beyond;
use nodes::Lists;
use nodes::alone;
use nodes::bare;
use nodes::class;
use nodes::general;
use nodes::grouped;
pub(super) use nodes::rest_of;
use nodes::says_something;
use nodes::spelled;
use nodes::step_id;
use nodes::under_name_of;
use nodes::ways;
use pairs::Found;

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

/// Those of [`MEMBERS`] that say something of the thing the entry is about, so that they go when it
/// is about another one, each with what a client is told of it.
const OF_THE_SUBJECT: [(&str, &str); 4] = [
    ("links", "links to other entries"),
    ("feeder_audit", "source and number in another system"),
    ("workflow_id", "workflow"),
    ("guideline_id", "guideline"),
];

/// The member that says where an entry or a node came from.
const AUDIT: &str = "feeder_audit";

/// The member of an entry that lists who else took part.
const OTHERS: &str = "other_participations";

/// The classes of a text (openEHR RM Data Types IM).
const TEXTS: [&str; 2] = ["DV_TEXT", "DV_CODED_TEXT"];

/// The path of the time of an event, from the event on.
const TIME: &str = "/time";

/// The classes of an event (openEHR RM Data Structures IM, `HISTORY.events`).
const EVENTS: [&str; 3] = ["EVENT", "POINT_EVENT", "INTERVAL_EVENT"];

/// The element "Last updated" in the protocol of each archetype that has it, by the concept of
/// the archetype: a change of the entry makes it untrue. Another day there, such as that of the
/// next review, stays true (CKM `precaution.v1` `at0009`, `advance_care_directive.v2` `at0056`).
const LAST_UPDATED: [(&str, &str); 4] = [
    ("problem_diagnosis", "at0070"),
    ("adverse_reaction_risk", "at0062"),
    ("device_summary", "at0017"),
    ("precaution", "at0004"),
];

/// What an element that no read shows says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Says {
    /// A value.
    Content,
    /// That a value is not known.
    Nothing,
    /// What the update says as well, in an element that a read shows and no row writes.
    AsSent,
}

/// An element of an entry that the run over the resource leaves out: no read shows it, or
/// none of its rows writes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Unread {
    /// The way to it from the entry: attributes, each with the place in its list.
    way: Vec<String>,
    /// Its path in the terms of the template.
    path: String,
    /// The name the template gives it, or for [`Says::AsSent`] the element of the resource.
    name: String,
    /// What it says.
    says: Says,
    /// Whether a read says that it holds a value the resource has no form for.
    is_told: bool,
}

/// An entry with what it holds and the resource does not say.
pub(super) struct Kept {
    /// The composition that holds it.
    pub(super) built: CanonicalComposition,
    /// What is said of each element that went, and of each that stays beside a change.
    pub(super) told: Vec<Warning>,
    /// The path of each element of the resource that stands though no row writes it.
    pub(super) stands: BTreeSet<String>,
    /// Whether the entry is about something else now, such as another medicine.
    pub(super) is_another: bool,
}

/// Returns the composition of `sent` with each element of the entry `target` of
/// `standing` that `read`, the run over that entry alone in `view`, left unread and that is
/// still true, and what is said of the others. `back` is the run over what `sent` maps to.
///
/// `None` when the resource maps to no entry.
///
/// # Errors
///
/// Returns a `422` that names the elements when it cannot be told where they belong,
/// and a `500` when the entries of a composition cannot be named.
pub(super) fn kept(
    program: &Loaded,
    mapped: &Mapped,
    (standing, target): (&CanonicalComposition, &Entry),
    (view, read, back): (
        &CanonicalComposition,
        &Outcome<Value>,
        Option<&Outcome<Value>>,
    ),
    sent: Sent<'_>,
) -> Result<Option<Kept>, Refused> {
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
    let mut merge = Merge {
        index,
        mapped,
        read: read.value(),
        created: read.created(),
        back,
        document: sent.document,
        kind: program.program().resource().as_str(),
        told: Vec::new(),
        stays: BTreeSet::new(),
    };
    let mut unread = merge.unread(view, read.warnings());
    let own = viewed.pointer().split('/').skip(1).count();
    let below = format!("{}/", viewed.pointer());
    unread.retain_mut(|one| {
        let is_own = one.pointer().starts_with(&below);
        one.way.drain(..own.min(one.way.len()));
        is_own && (!is_whole || is_mapped(mapped, &one.path))
    });
    let is_another = !is_whole && merge.is_about_another((stood, &item), &at);
    merge.leave_out(&mut unread, (&item, &at), is_another);
    let every: Vec<&Unread> = unread.iter().collect();
    merge.node((stood, &mut item), &at, (every.as_slice(), 0))?;
    if !is_another {
        let system = sent.built.value().pointer(observers::SYSTEM);
        observers::untouched(stood, &mut item, system);
        let told = observers::told(stood, &item).into_iter();
        merge.told.extend(told.map(|loss| {
            let at = Location::default().with_fhir(OBSERVER);
            Warning::new(loss, at)
        }));
        keep_uids(stood, &mut item);
    }
    if !is_whole {
        let gone = members(mapped, (stood, &mut item), (&at, is_another));
        merge.told.extend(gone.into_iter().map(|(name, about)| {
            let about = about.to_owned();
            let element = Location::default().with_fhir(merge.kind);
            let path = format!("{}/{name}", target.identity_path());
            Warning::new(Loss::Unseen { about }, element.with_openehr(path))
        }));
    }
    let stands = merge.settle();
    let told = merge.told;
    let built = entry.replaced(sent.built, item);
    Ok(built.map(|built| Kept {
        built,
        told,
        stands,
        is_another,
    }))
}

/// Returns what is said when no read could show the standing entry, so nobody can tell what
/// of it went.
pub(super) fn unreadable() -> Warning {
    let about = String::from("what this server cannot read of the entry");
    Warning::new(Loss::Unseen { about }, Location::default())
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

    /// Returns `loss`, which is said of it, with its place and the `element` of the resource.
    fn told(&self, loss: Loss, element: String) -> Warning {
        let at = Location::default().with_fhir(element);
        Warning::new(loss, at.with_openehr(self.path.clone()))
    }
}

/// Whether the element at `path` is one of [`LAST_UPDATED`]. An archetype can be specialised, as
/// `device_summary-ferrobridge.v0` is.
pub(in crate::facade::ingest) fn is_last_updated(path: &str) -> bool {
    let entry = path.rsplit_once("[openEHR-EHR-EVALUATION.");
    entry
        .and_then(|(_, own)| own.split_once(']'))
        .is_some_and(|(id, below)| {
            let concept = id.split(['.', '-']).next().unwrap_or_default();
            LAST_UPDATED.iter().any(|&(of, element)| {
                of == concept
                    && below.starts_with("/protocol[")
                    && below.ends_with(&format!("/items[{element}]"))
            })
        })
}

/// Whether `path` leads into an entry of a composition that the program maps.
/// Every other entry stays by itself ([`super::merge::around`]).
fn is_mapped(mapped: &Mapped, path: &str) -> bool {
    let is_entry = |id: &&str| {
        let class = id.strip_prefix("openEHR-EHR-");
        let class = class.and_then(|id| id.split('.').next());
        class.is_some_and(|class| ENTRIES.contains(&class))
    };
    let mut ids = path.split(['[', ']']);
    ids.find(is_entry).is_some_and(|id| mapped.knows(id))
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
    /// The resources that run created beside it, such as the medicine of an order.
    created: &'a [Value],
    /// What the composition that was sent reads as, when it can be read.
    back: Option<&'a Outcome<Value>>,
    /// The resource that was sent.
    document: &'a Value,
    /// The type of the resource.
    kind: &'a str,
    /// What is said of each element that could not stay.
    told: Vec<Warning>,
    /// Those that stay.
    stays: BTreeSet<Unread>,
}

impl Merge<'_> {
    /// Returns each element of `view` that `warnings` say no mapping read, and each that is
    /// shown, that no row writes and that the update sends back, with its way from the
    /// composition on. One that is not where the run named it cannot be kept, and is told.
    fn unread(&mut self, view: &CanonicalComposition, warnings: &[Warning]) -> Vec<Unread> {
        let (mut found, mut told) = (BTreeSet::new(), Vec::new());
        let of = |way: Vec<String>, node: &str, (says, is_told): (Option<Says>, bool)| {
            let path = spelled(view.value(), &way);
            let pointer: String = way.iter().flat_map(|step| ["/", step]).collect();
            let value = view
                .value()
                .pointer(&pointer)
                .and_then(|one| one.get("value"));
            let own = match value {
                None | Some(Json::Null) => Says::Nothing,
                Some(_) => Says::Content,
            };
            let name = name_at(self.index, &path).filter(|_| says.is_none());
            Unread {
                name: name.unwrap_or_else(|| node.to_owned()),
                says: says.unwrap_or(own),
                way,
                path,
                is_told,
            }
        };
        for (path, element) in self.mapped.one_way(self.kind) {
            let is_back = member(self.document, element).is_some()
                && agree(self.read, self.document, element);
            if is_back {
                let ways = ways(self.index, view.value(), path.clone());
                let as_sent = (Some(Says::AsSent), false);
                found.extend((ways.into_iter()).map(|way| of(way, element, as_sent)));
            }
        }
        for warning in warnings {
            let Loss::Unread { ref node } = *warning.loss() else {
                continue;
            };
            let path = warning.location().openehr().unwrap_or_default();
            let mut ways = path
                .parse::<RmPath>()
                .map_or_default(|path| ways(self.index, view.value(), path));
            if ways.is_empty() {
                let about = name_at(self.index, path).unwrap_or_else(|| node.clone());
                let at = Location::default().with_fhir(self.kind);
                let at = at.with_openehr(path);
                told.push(Warning::new(Loss::Unseen { about }, at));
            }
            ways.retain(|way| !self.is_own_words(view.value(), way));
            let is_told = warning.location().fhir().is_some();
            found.extend(ways.into_iter().map(|way| of(way, node, (None, is_told))));
        }
        for (way, name) in beyond(self.index, view.value()) {
            found.insert(of(way, &name, (Some(Says::Content), false)));
        }
        self.told.extend(told);
        found.into_iter().collect()
    }

    /// Whether the element of `view` at `way` holds words that a row writes by itself.
    fn is_own_words(&self, view: &Json, way: &[String]) -> bool {
        let pointer: String = way.iter().flat_map(|step| ["/", step]).collect();
        let value = view.pointer(&pointer).and_then(|one| one.get("value"));
        let Some(value) = value.filter(|value| class(value) == "DV_TEXT") else {
            return false;
        };
        let held = value.get("value").and_then(Json::as_str);
        let path = spelled(view, way);
        let mut words = self.mapped.words.iter();
        words.any(|(at, words)| held == Some(words.as_str()) && rest_of(&path, at) == Some(""))
    }

    /// Returns the element of the resource that the update changes and that stands for the element
    /// at `path` with others, or that a row writes it from, when it is one concept, such as a
    /// status: its parts were said together. A read gives no status of a refuted illness, so one
    /// that is stated now is a change by itself: what it maps to reads without one as well while
    /// the illness stays refuted, and its old parts would win once it is confirmed.
    fn said_as(&self, path: &str) -> Option<&str> {
        let rows = self.mapped.paths.iter();
        let rows = rows.filter(|(row, _)| rest_of(row, path).is_some());
        let written = rows.filter_map(|(_, from)| own_element(self.kind, from.as_ref()?));
        let parts = self.mapped.concepts.iter();
        let parts = parts.filter(|(part, _)| rest_of(part, path).is_some());
        let mut elements = written.chain(parts.map(|&(_, element)| element));
        elements.find(|element| {
            let is_coded = |resource| {
                member(resource, element).is_some_and(|(_, value)| value.get("coding").is_some())
            };
            if is_coded(self.read) {
                self.changes(element)
            } else {
                is_coded(self.document)
            }
        })
    }

    /// Takes out of `unread`, and tells, what is not true any more of the entry at `at`, sent as
    /// `item`: all of it when that `is_another` thing now, and else what the changed elements
    /// make untrue.
    fn leave_out(&mut self, unread: &mut Vec<Unread>, (item, at): (&Json, &str), is_another: bool) {
        let outdated = (self.mapped).outdated(self.kind, |element| self.changes(element));
        let is_changed = self.is_changed();
        let name = is_another.then(|| format!("{at}{}", self.naming(at).unwrap_or_default()));
        let named = name.map(|name| self.place_of(&name));
        let mut told = Vec::new();
        unread.retain(|one| {
            let again = outdated
                .iter()
                .find(|(path, _)| rest_of(&general(&one.path), &general(path)).is_some())
                .map(|&(_, element)| element);
            let is_sent =
                rest_of(&one.path, at).is_some_and(|rest| !nodes_below(item, rest).is_empty());
            // The reason in the place of a value is a code, and no part of what the value says.
            let concept = || self.said_as(&one.path).filter(|_| !is_sent && !one.is_told);
            let again = again.or_else(concept);
            let element = match (one.says, &named, again) {
                (Says::AsSent, _, _) => return true,
                (_, Some(named), _) => named.clone(),
                (_, None, Some(element)) => format!("{}.{element}", self.kind),
                _ if is_changed && is_last_updated(&one.path) => self.kind.to_owned(),
                _ => return true,
            };
            let about = one.name.clone();
            told.push(one.told(Loss::Unseen { about }, element));
            false
        });
        self.told.append(&mut told);
    }

    /// Whether the update says something else in `element` than a read of the standing entry:
    /// neither the resource nor what it maps to says the same. The second knows a quote of the
    /// record, which is out of the notes by now, and a resource the client names by its id.
    fn changes(&self, element: &str) -> bool {
        !agree(self.read, self.document, element)
            && !(self.back).is_some_and(|back| agree(self.read, back.value(), element))
    }

    /// Whether the update says something else than a read of the standing entry.
    fn is_changed(&self) -> bool {
        let is_created_anew = self.back.is_some_and(|back| {
            let (stood, sent) = (self.created, back.created());
            stood.len() != sent.len()
                || !stood.iter().zip(sent).all(|(one, other)| alike(one, other))
        });
        let mut elements = self.mapped.elements(self.kind).into_iter();
        is_created_anew || elements.any(|element| self.changes(element))
    }

    /// Tells in one line which elements stay beside something the update changes, and returns
    /// the path of each element of the resource that stands though no row writes it.
    fn settle(&mut self) -> BTreeSet<String> {
        if self.is_changed() {
            let stays = self.stays.iter().filter(|one| one.says == Says::Content);
            let names: BTreeSet<&str> = stays.map(|one| one.name.as_str()).collect();
            if !names.is_empty() {
                let about = Vec::from_iter(names).join(", ");
                let at = Location::default().with_fhir(self.kind);
                self.told.push(Warning::new(Loss::StillHeld { about }, at));
            }
        }
        let back = self.stays.iter().filter(|one| one.says == Says::AsSent);
        back.map(|one| format!("{}.{}", self.kind, one.name))
            .collect()
    }

    /// Returns the path of the element of the resource that stands for the node at `at`, or for
    /// the first below it, and that of the resource when none does.
    fn place_of(&self, at: &str) -> String {
        let mut rows = self.mapped.rows(at).flatten();
        rows.find_map(|path| own_element(self.kind, path))
            .map_or_else(
                || self.kind.to_owned(),
                |element| format!("{}.{element}", self.kind),
            )
    }

    /// Tells that `gone`, below the node at `at`, is no longer in the record.
    fn tell(&mut self, gone: &[&Unread], at: &str) {
        let element = self.place_of(at);
        self.told.extend(gone.iter().map(|one| {
            let about = one.name.clone();
            one.told(Loss::Unseen { about }, element.clone())
        }));
    }

    /// Puts what is unread below `stood`, the node at `at`, into `item`, the same node as
    /// it was sent.
    fn node(
        &mut self,
        (stood, item): (&Json, &mut Json),
        at: &str,
        (unread, depth): Below<'_, '_>,
    ) -> Result<(), Refused> {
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
                        self.tell(&below, &format!("{at}/{attribute}"));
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
    ) -> Result<(), Refused> {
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
        // One whose own place was sent without a value takes it before another one can.
        let mut in_turn: Vec<(usize, &Vec<&Unread>)> =
            held.iter().map(|(&place, below)| (place, below)).collect();
        in_turn.sort_by_cached_key(|&(place, _)| {
            stands.get(place).is_none_or(|stood| {
                let at = format!("{list}[{}]", step_id(stood));
                let is_one = |one: &Json| self.is_place_of(&all.sent, (one, stood), &at);
                Lists { stands, sent }.own_place(place, is_one).is_none()
            })
        });
        for (place, below) in in_turn {
            let Some(stood) = stands.get(place) else {
                continue;
            };
            let at = format!("{list}[{}]", step_id(stood));
            if below.iter().any(|one| one.way.len() == next) {
                let giving = Lists { stands, sent }
                    .gives_way(place, |one| self.is_place_of(&all.sent, (one, stood), &at));
                let is_told = below.iter().any(|one| one.is_told);
                let is_counted = |one: &Json| self.is_of_one_element(one, stood, &at);
                if let Some(there) = giving.and_then(|there| sent.get_mut(there)) {
                    *there = if self.is_alike(there, stood, &at) {
                        stood.clone()
                    } else {
                        under_name_of(there, stood)
                    };
                    self.stay(below);
                } else if !(is_told && Lists { stands, sent }.is_filled(is_counted))
                    && self.takes(&all.sent, stood, &at)
                {
                    added.push((place, stood.clone()));
                    self.stay(below);
                } else if stood.get("value").is_some_and(|value| !value.is_null())
                    && !all.sent.iter().any(|one| same(one, stood))
                {
                    self.tell(below, &at);
                }
                continue;
            }
            match self.found(&all, place, &at)? {
                Some(Found::At(there)) => {
                    if let Some(item) = sent.get_mut(there) {
                        self.node((stood, item), &at, (below.as_slice(), next))?;
                    }
                }
                // A cluster that only groups what several elements say, such as the qualifiers
                // of a diagnosis, is nothing an update takes out.
                Some(Found::Gone) if class(stood) == "CLUSTER" && self.only_groups(&at) => {
                    added.push((place, alone(stood, (below.as_slice(), next))));
                    self.stay(below);
                }
                Some(Found::Gone) => self.tell(below, &at),
                None => {
                    added.push((place, stood.clone()));
                    self.stay(below);
                }
            }
        }
        added.sort_by_key(|&(place, _)| place);
        for (place, node) in added {
            self.beside_several(sent, &node, list);
            sent.insert(place.min(sent.len()), node);
        }
        Ok(())
    }

    /// Gives each of `sent` that says the same element of the resource as `stays`, a node of the
    /// list at `list`, the name of that one, when the template lets its own stand once and that of
    /// `stays` repeat: it is one of several values now.
    // NOTE: R4 `Observation` obs-7: a value may not stand beside a component with the code of the
    // result, so a read gives both as components. The names are of the template.
    fn beside_several(&self, sent: &mut [Json], stays: &Json, list: &str) {
        let at = format!("{list}[{}]", step_id(stays));
        let stands_once = |node: &Json| {
            let name = node.pointer("/name/value").and_then(Json::as_str);
            self.stands_once(&at, name)
        };
        if stays.get("value").is_none() || stands_once(stays) {
            return;
        }
        for one in sent {
            let is_beside = !self.is_alike(one, stays, &at)
                && self.is_of_one_element(one, stays, &at)
                && stands_once(one);
            if is_beside {
                *one = under_name_of(stays, one);
            }
        }
    }

    /// Adds `below` to what stays.
    fn stay(&mut self, below: &[&Unread]) {
        self.stays.extend(below.iter().map(|one| (*one).clone()));
    }

    /// Whether the node at `at` is no thing of its own: nothing names it, and no one element
    /// of the resource stands for it.
    fn only_groups(&self, at: &str) -> bool {
        self.naming(at).is_none() && self.element_at(at).is_none()
    }

    /// Whether there is room for the element `stood`, the node at `at`, beside `sent`: none of
    /// `sent` says the same, and none has the only place the template gives it.
    fn takes(&self, sent: &[Json], stood: &Json, at: &str) -> bool {
        let name = stood.pointer("/name/value").and_then(Json::as_str);
        !sent.iter().any(|one| {
            same(one, stood) || (self.stands_once(at, name) && self.is_alike(one, stood, at))
        })
    }

    /// Whether `one` is of the same node of the template as `stood`, the node at `at`.
    fn is_alike(&self, one: &Json, stood: &Json, at: &str) -> bool {
        let is_told_by_name = nodes_at(self.index, at).len() > 1;
        node_id_matches(node_id(stood), node_id(one))
            && (!is_told_by_name || one.get("name") == stood.get("name"))
    }

    /// Whether the template lets one node stand at `at`, and no more. Of two nodes it tells apart by
    /// their name, `name` says which one is meant: the other can repeat beside it.
    fn stands_once(&self, at: &str, name: Option<&str>) -> bool {
        let is_told_by_name = nodes_at(self.index, at).len() > 1;
        at.parse::<RmPath>().is_ok_and(|mut path| {
            if let Some(last) = path.segments.last_mut().filter(|_| is_told_by_name) {
                last.predicate.name_value = name.map(str::to_owned);
            }
            self.index.allows_one(&path)
        })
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

/// Takes out of the audit of `item`, the node at `at`, who is responsible for it, when a read shows
/// them and the update did not send them back, and returns what is told of it.
///
/// They reported what stood there, and nobody stands for a value they did not report.
fn without_the_handler(
    mapped: &Mapped,
    item: &mut serde_json::Map<String, Json>,
    at: &str,
    is_sent: bool,
) -> Option<(&'static str, &'static str)> {
    if is_sent || !mapped.shows_the_handler(at) {
        return None;
    }
    let audit = item.get_mut(AUDIT)?.get_mut("originating_system_audit")?;
    let provider = audit.as_object_mut()?.remove("provider");
    provider.map(|_| (AUDIT, "who reported this result"))
}

/// Gives the entry `item` at `at` each of [`MEMBERS`] that `stood` has, that was not sent and
/// that no row writes, and who else took part in a function no row writes.
///
/// When the entry `is_another` thing now, nothing [`OF_THE_SUBJECT`] stays: a link to the reason
/// of the one, or its number elsewhere, is not that of the other. Returns those that went.
fn members(
    mapped: &Mapped,
    (stood, item): (&Json, &mut Json),
    (at, is_another): (&str, bool),
) -> Vec<(&'static str, &'static str)> {
    let mut gone = Vec::new();
    let Some(item) = item.as_object_mut() else {
        return gone;
    };
    // An entry sent without an audit states each of its times, so none is filled any more.
    let is_filled = Stated::of(stood).value() != stood;
    let held = is_filled.then(|| unrecorded(stood.clone()));
    let held = held.as_ref().unwrap_or(stood);
    // What the update sent back as it was read stands there already.
    let is_sent = item.contains_key(AUDIT);
    for name in MEMBERS {
        let member = held.get(name).filter(|member| !member.is_null());
        if let Some(member) = member
            && !item.contains_key(name)
            && !mapped.writes(&format!("{at}/{name}"))
        {
            let mut of_subject = OF_THE_SUBJECT.iter();
            if let Some(&one) = of_subject.find(|(own, _)| is_another && *own == name) {
                gone.push(one);
            } else {
                item.insert(name.to_owned(), member.clone());
            }
        }
    }
    gone.extend(without_the_handler(mapped, item, at, is_sent));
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
    gone
}
