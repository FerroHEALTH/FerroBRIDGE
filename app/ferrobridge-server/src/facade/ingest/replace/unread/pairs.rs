// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which node of a list of the standing entry an update is about, and whether it still is the
//! same thing.
//!
//! What a client saw decides: the item of the resource a read gives for a node is held
//! against the items that were sent. A node with no such item is held by what it says
//! itself. No specification governs it: our own design.

use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::kept::settled::alike;
use fhirconnect::engine::kept::settled::member;
use openehr_mapping_core::index::matching::node_id_matches;
use serde_json::Value as Json;

use super::super::mapped::own_element;
use super::super::mapped::unnamed;
use super::super::merge::node_id;
use super::EVENTS;
use super::Merge;
use super::Siblings;
use super::TEXTS;
use super::TIME;
use super::Unclear;
use super::nodes::bare;
use super::nodes::nodes_below;
use super::nodes::rest_of;
use crate::facade::engine::entry::name_at;
use crate::facade::engine::entry::nodes_at;
use crate::facade::engine::entry::same;

/// The class of an order, which an `INSTRUCTION` is about (openEHR RM EHR IM).
const ACTIVITY: &str = "ACTIVITY";

/// The terminology of the codes an archetype defines itself.
const LOCAL: &str = "local";

/// Where a node of the standing entry is in the one that was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    /// At this place of the list.
    At(usize),
    /// The update took it out, or put something else in its place.
    Gone,
}

/// One node of a list.
struct Part<'v> {
    /// Its place in the list.
    place: usize,
    /// What a read shows of it.
    node: Json,
    /// The item of the resource that stands for it, when one alone does.
    item: Option<&'v Value>,
    /// Whether a read shows a value of it.
    is_shown: bool,
}

impl Part<'_> {
    /// Whether `self` and `other` say the same.
    fn is_as(&self, other: &Self) -> bool {
        match (self.item, other.item) {
            (Some(one), Some(other)) => alike(one, other),
            _ => same(&self.node, &other.node),
        }
    }
}

/// What tells a thing from another one: its codes, or its words where it has none.
#[derive(Debug, Default)]
struct Named {
    /// The codes.
    codes: BTreeSet<String>,
    /// The words.
    words: BTreeSet<String>,
}

impl Named {
    /// Whether `other` still names the same thing: a code of `self` is among its codes, or
    /// for one with no code, its words are. `None` when `self` names nothing.
    fn stands_in(&self, other: &Self) -> Option<bool> {
        if !self.codes.is_empty() {
            return Some(!self.codes.is_disjoint(&other.codes));
        }
        (!self.words.is_empty()).then(|| !self.words.is_disjoint(&other.words))
    }

    /// Returns what the element `value` of a resource names.
    fn of_element(value: &Value) -> Self {
        let mut named = Self::default();
        named.take_element(value);
        named
    }

    /// Adds what `value` names.
    fn take_element(&mut self, value: &Value) {
        match *value {
            Value::Object(ref members) => {
                let text = |name: &str| members.get(name).and_then(Value::as_str);
                // The code of a quantity is that of its unit.
                if let (Some(code), None) = (text("code"), members.get("value")) {
                    let system = text("system").unwrap_or_default();
                    self.codes.insert(format!("{system}|{code}"));
                }
                let words = ["text", "display", "description"];
                self.words
                    .extend(words.into_iter().filter_map(text).map(plain));
                for (_, member) in members.iter() {
                    self.take_element(member);
                }
            }
            Value::Array(ref items) => items.iter().for_each(|item| self.take_element(item)),
            _ => {}
        }
    }

    /// Returns what `node` names at `path`, or anywhere when there is none: an answer from the
    /// list of the archetype, such as a severity, then names nothing.
    ///
    /// A code counts without its terminology, which records spell in more than one way.
    fn of_node(node: &Json, path: Option<&str>) -> Self {
        let mut named = Self::default();
        let Some(path) = path else {
            named.take_texts(&bare(node));
            return named;
        };
        for node in nodes_below(node, path) {
            let value = node.get("value").filter(|value| value.is_object());
            named.take_text(value.unwrap_or(node));
        }
        named
    }

    /// Adds each text in `node` that is no answer from a list of the archetype.
    fn take_texts(&mut self, node: &Json) {
        match node {
            Json::Object(members) => {
                let class = node.get("_type").and_then(Json::as_str);
                let terminology = node.pointer("/defining_code/terminology_id/value");
                if class.is_some_and(|class| TEXTS.contains(&class)) {
                    if terminology.and_then(Json::as_str) != Some(LOCAL) {
                        self.take_text(node);
                    }
                    return;
                }
                members.values().for_each(|member| self.take_texts(member));
            }
            Json::Array(items) => items.iter().for_each(|item| self.take_texts(item)),
            _ => {}
        }
    }

    /// Adds the code of `text`, those of its term mappings, and its words.
    fn take_text(&mut self, text: &Json) {
        let mappings = text.get("mappings").and_then(Json::as_array);
        let targets = mappings.into_iter().flatten();
        let codes = std::iter::once(text.get("defining_code"))
            .chain(targets.map(|mapping| mapping.get("target")))
            .filter_map(|code| code?.get("code_string")?.as_str());
        self.codes.extend(codes.map(str::to_owned));
        self.words
            .extend(text.get("value").and_then(Json::as_str).map(plain));
    }
}

/// Returns `words` without the space around them.
fn plain(words: &str) -> String {
    words.trim().to_owned()
}

impl<'a> Merge<'a> {
    /// Returns where the node at `place` of `all`, which stands at `at` and holds something
    /// unread, is in what was sent; `None` for one that stays by itself, since no read shows
    /// it or the update sends it back as nothing.
    ///
    /// One alone is the one an update means. Of several it is the one that says the same, the
    /// one that is left, or the only one that still names the same thing.
    ///
    /// # Errors
    ///
    /// Returns [`Unclear`] when what was sent may be that node or another one.
    pub(super) fn found(
        &self,
        all: &Siblings<'_, '_>,
        place: usize,
        at: &str,
    ) -> Result<Option<Found>, Unclear> {
        let Some(own) = all.stands.get(place) else {
            return Ok(None);
        };
        let of_kind = |node: &Json| node_id_matches(node_id(own), node_id(node));
        let (read, document) = self.element_at(at).map_or((None, None), |element| {
            (items(self.read, element), items(self.document, element))
        });
        let mut stands = parts(all.stands, of_kind, |place, _| all.shown(place));
        let mut sent = parts(&all.sent, of_kind, |_, node| Some(bare(node)));
        let is_whole = given(&mut stands, read);
        let is_sent = given(&mut sent, document);
        stands.retain(|part| part.is_shown || part.item.is_some());
        // A read can leave out a node it shows nothing of, such as a refuted reaction.
        let is_read = is_whole || given(&mut stands, read);
        let Some(mine) = stands.iter().find(|part| part.place == place) else {
            return Ok(match sent.as_slice() {
                [there] if self.stands_once(at) => Some(Found::At(there.place)),
                _ => None,
            });
        };
        if !mine.is_shown && is_read && !is_sent {
            let is_back = (document.into_iter().flatten())
                .any(|item| mine.item.is_some_and(|mine| alike(mine, item)));
            return Ok((!is_back).then_some(Found::Gone));
        }
        let is_alone = stands.len() == 1 && sent.len() == 1;
        let there = |part: &Part<'_>| {
            if self.is_another_part((mine, part), at, is_alone) {
                Found::Gone
            } else {
                Found::At(part.place)
            }
        };
        let unclear = || self.unclear(all, place, at);
        if let ([_], [only]) = (stands.as_slice(), sent.as_slice()) {
            return Ok(Some(there(only)));
        }
        let twins: Vec<&Part<'_>> = stands.iter().filter(|part| part.is_as(mine)).collect();
        let equal: Vec<&Part<'_>> = sent.iter().filter(|part| part.is_as(mine)).collect();
        if !equal.is_empty() {
            let is_one = twins.iter().all(|twin| {
                let twin = all.stands.get(twin.place);
                twin.is_some_and(|twin| same(twin, own))
            });
            if equal.len() < twins.len() && !is_one {
                return Err(unclear());
            }
            let rank = twins.iter().position(|twin| twin.place == place);
            let there = rank.and_then(|rank| equal.get(rank));
            return Ok(Some(
                there.map_or(Found::Gone, |there| Found::At(there.place)),
            ));
        }
        let is_new = |part: &&Part<'_>| !stands.iter().any(|stood| stood.is_as(part));
        let is_changed = |part: &&Part<'_>| !sent.iter().any(|sent| sent.is_as(part));
        let left: Vec<&Part<'_>> = sent.iter().filter(is_new).collect();
        let open: Vec<&Part<'_>> = stands.iter().filter(is_changed).collect();
        if let ([_], [only]) = (open.as_slice(), left.as_slice()) {
            return Ok(Some(there(only)));
        }
        let may_be =
            |one: &Part<'_>, other: &Part<'_>| !self.is_another_part((one, other), at, is_alone);
        let mut near = left.iter().filter(|part| may_be(mine, part));
        match (near.next(), near.next()) {
            (None, _) => Ok(Some(Found::Gone)),
            (Some(only), None) if open.iter().filter(|part| may_be(part, only)).count() == 1 => {
                Ok(Some(Found::At(only.place)))
            }
            _ => Err(unclear()),
        }
    }

    /// Returns why the node at `place` of `all`, which stands at `at`, cannot be told apart.
    fn unclear(&self, all: &Siblings<'_, '_>, place: usize, at: &str) -> Unclear {
        let held = all.held.get(&place).into_iter().flatten();
        Unclear {
            node: name_at(self.index, at).unwrap_or_else(|| String::from("such parts")),
            unread: held.map(|one| one.name.clone()).collect(),
            element: self.place_of(at),
        }
    }

    /// Whether `sent` is another thing than `stood`, both at `at`. An event that is the only one
    /// is the same one at any time.
    fn is_another_part(
        &self,
        (stood, sent): (&Part<'_>, &Part<'_>),
        at: &str,
        is_alone: bool,
    ) -> bool {
        let name = self.naming(at);
        let is_nameless = name.is_none() && self.element_at(at).is_none();
        if is_nameless || (is_alone && name.as_deref() == Some(TIME)) {
            return false;
        }
        let items = stood.item.zip(sent.item);
        is_another((&stood.node, &sent.node), name.as_deref(), items)
    }

    /// Whether the entry `item` at `at` is about something else than `stood`: no code by which a
    /// read names it is still sent, or, where it gives none, not its words.
    pub(super) fn is_about_another(&self, (stood, item): (&Json, &Json), at: &str) -> bool {
        let Some(name) = self.naming(at) else {
            return false;
        };
        let element = self.element_at(&format!("{at}{name}"));
        let items = element.and_then(|element| {
            let said = |resource: &'a Value| member(resource, element).map(|(_, value)| value);
            said(self.read).zip(said(self.document))
        });
        is_another((stood, item), Some(&name), items)
    }

    /// Returns the element of the resource that alone stands for the node at `at` with all
    /// below it, `None` when several do or none does.
    pub(super) fn element_at(&self, at: &str) -> Option<&'a str> {
        let mut elements = self
            .mapped
            .rows(at)
            .map(|path| own_element(self.kind, path?));
        let first = elements.next()??;
        elements.all(|other| other == Some(first)).then_some(first)
    }

    /// Returns the path, from the node at `at` on, of the first text its definition requires:
    /// the name of the thing, such as the diagnosis, the substance or the device. `None` for a
    /// node that requires none. The time tells one event from another, and an entry of orders
    /// or of events is named by what they hold.
    pub(super) fn naming(&self, at: &str) -> Option<String> {
        let own = nodes_at(self.index, at);
        if own.iter().any(|node| EVENTS.contains(&node.rm_type())) {
            return Some(String::from(TIME));
        }
        let required = |path: &str| {
            let nodes = nodes_at(self.index, path);
            nodes.iter().all(|node| {
                let class = node.rm_type();
                self.index.requires(node) || class == ACTIVITY || EVENTS.contains(&class)
            })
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
}

/// Whether `sent` is another thing than `stood`, which the text at `name` names, or any text
/// when there is none. What a read gave of the two, `items`, decides where it names one.
fn is_another(
    (stood, sent): (&Json, &Json),
    name: Option<&str>,
    items: Option<(&Value, &Value)>,
) -> bool {
    let is_same = items
        .and_then(|(read, sent)| Named::of_element(read).stands_in(&Named::of_element(sent)))
        .or_else(|| Named::of_node(stood, name).stands_in(&Named::of_node(sent, name)));
    is_same == Some(false)
}

/// Returns the items of the list `element` of `resource`, none for one that is not there, and
/// `None` for an element that is no list.
fn items<'v>(resource: &'v Value, element: &str) -> Option<&'v [Value]> {
    let Some((_, value)) = member(resource, element) else {
        return Some(&[]);
    };
    value.as_array()
}

/// Returns each of `nodes` that `is_kind` holds of, with what `shown` says a read shows of it.
fn parts<'v>(
    nodes: &[Json],
    is_kind: impl Fn(&Json) -> bool,
    shown: impl Fn(usize, &Json) -> Option<Json>,
) -> Vec<Part<'v>> {
    let nodes = nodes.iter().enumerate().filter(|(_, node)| is_kind(node));
    nodes
        .map(|(place, node)| {
            let shown = shown(place, node);
            Part {
                place,
                is_shown: shown.is_some(),
                node: shown.unwrap_or_default(),
                item: None,
            }
        })
        .collect()
}

/// Gives each of `parts` its item of `items`, and returns whether there is one for each.
fn given<'v>(parts: &mut [Part<'v>], items: Option<&'v [Value]>) -> bool {
    let Some(items) = items.filter(|items| items.len() == parts.len()) else {
        return false;
    };
    for (part, item) in parts.iter_mut().zip(items) {
        part.item = Some(item);
    }
    true
}
