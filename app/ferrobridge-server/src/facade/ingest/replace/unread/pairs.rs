// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which node of a list of the standing entry an update is about, and whether it still is the
//! same thing.
//!
//! What a client saw decides: the item of the resource a read gives for a node is held
//! against the items that were sent. A node with no such item is held by what it says
//! itself. No specification governs it: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::kept::settled::alike;
use fhirconnect::engine::kept::settled::member;
use http::StatusCode;
use openehr_mapping_core::index::matching::node_id_matches;
use openehr_rm::v1_2::paths::RmPath;
use serde_json::Value as Json;

use super::super::mapped::own_element;
use super::super::mapped::unnamed;
use super::super::merge::node_id;
use super::super::merge::nodes_below;
use super::EVENTS;
use super::Merge;
use super::Siblings;
use super::TEXTS;
use super::TIME;
use super::nodes::bare;
use super::nodes::class;
use super::nodes::rest_of;
use crate::facade::engine::entry::name_at;
use crate::facade::engine::entry::nodes_at;
use crate::facade::engine::entry::same;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;

/// The class of an order, which an `INSTRUCTION` is about (openEHR RM EHR IM).
const ACTIVITY: &str = "ACTIVITY";

/// The element of a result that holds its values where it has several (R4 `Observation.component`).
const COMPONENT: &str = ".component";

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

/// One concept that a thing is told by: its codes and its words.
#[derive(Debug, Default)]
struct Concept {
    /// The codes.
    codes: BTreeSet<String>,
    /// The words.
    words: BTreeSet<String>,
}

impl Concept {
    /// Whether `other` can be this one medicine: one of the two has all the codes of the other, and
    /// two that are named differently have no other numbers.
    ///
    /// Two that each have a code of their own beside a shared one, such as that of their class, are
    /// two medicines, and so are two strengths with one code.
    fn is_one_medicine(&self, other: &Self) -> bool {
        let is_within = self.codes.is_subset(&other.codes) || other.codes.is_subset(&self.codes);
        is_within && !self.differs_in_a_number(other)
    }

    /// Whether both have words with numbers, none of them the same words, and the numbers differ, as
    /// those of two strengths do.
    fn differs_in_a_number(&self, other: &Self) -> bool {
        let (own, theirs) = (numbers(&self.words), numbers(&other.words));
        let is_in = |one: &Number, all: &[Number]| all.iter().any(|other| !one.is_disjoint(other));
        let is_numbered = !own.is_empty() && !theirs.is_empty();
        is_numbered
            && self.words.is_disjoint(&other.words)
            && !(own.iter().all(|one| is_in(one, &theirs))
                && theirs.iter().all(|one| is_in(one, &own)))
    }

    /// Whether it says nothing.
    fn is_empty(&self) -> bool {
        self.codes.is_empty() && self.words.is_empty()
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

/// What tells a thing from another one: its codes, or its words where it has none, each with the
/// concept that says it.
#[derive(Debug, Default)]
struct Named(Vec<Concept>);

impl Named {
    /// Whether `other` still names the same thing: a code of `self` is among its codes, or
    /// for one with no code, its words are. `None` when `self` names nothing.
    ///
    /// Of a medicine (`is_medicine`), one coded concept has to stand as that medicine too
    /// (`is_one_medicine`).
    fn stands_in(&self, other: &Self, is_medicine: bool) -> Option<bool> {
        let codes = |of: &Self| -> BTreeSet<String> {
            of.0.iter().flat_map(|one| one.codes.clone()).collect()
        };
        let (own, theirs) = (codes(self), codes(other));
        if own.is_empty() {
            let has_words = self.0.iter().any(|one| !one.words.is_empty());
            let is_said =
                |one: &Concept| other.0.iter().any(|of| !one.words.is_disjoint(&of.words));
            return has_words.then(|| self.0.iter().any(is_said));
        }
        let is_one = |one: &Concept| {
            let mut others = other.0.iter().filter(|of| !of.codes.is_empty());
            !one.codes.is_empty() && others.any(|of| one.is_one_medicine(of))
        };
        Some(!own.is_disjoint(&theirs) && (!is_medicine || self.0.iter().any(is_one)))
    }

    /// Returns what the element `value` of a resource names.
    fn of_element(value: &Value) -> Self {
        let mut named = Self::default();
        named.take_element(value);
        named
    }

    /// Adds each concept that `value` names. The codings of one `CodeableConcept` are one.
    fn take_element(&mut self, value: &Value) {
        match *value {
            Value::Object(ref members) => {
                let text = |name: &str| members.get(name).and_then(Value::as_str);
                let mut own = Concept::default();
                // The code of a quantity is that of its unit.
                if let (Some(code), None) = (text("code"), members.get("value")) {
                    let system = text("system").unwrap_or_default();
                    own.codes.insert(format!("{system}|{code}"));
                }
                let words = ["text", "display", "description"];
                own.words
                    .extend(words.into_iter().filter_map(text).map(plain));
                for (name, member) in members {
                    let mut below = Self::default();
                    below.take_element(member);
                    if name == "coding" {
                        for one in below.0 {
                            own.codes.extend(one.codes);
                            own.words.extend(one.words);
                        }
                    } else {
                        self.0.append(&mut below.0);
                    }
                }
                self.take(own);
            }
            Value::Array(ref items) => items.iter().for_each(|item| self.take_element(item)),
            _ => {}
        }
    }

    /// Returns what `node` names at `path`.
    ///
    /// A code counts without its terminology, which records spell in more than one way.
    fn of_node(node: &Json, path: &str) -> Self {
        let mut named = Self::default();
        for node in nodes_below(node, path) {
            let value = node.get("value").filter(|value| value.is_object());
            named.take_text(value.unwrap_or(node));
        }
        named
    }

    /// Adds the concept that `text` is.
    fn take_text(&mut self, text: &Json) {
        let mut concept = Concept::default();
        concept.take_text(text);
        self.take(concept);
    }

    /// Adds `concept` when it says something.
    fn take(&mut self, concept: Concept) {
        if !concept.is_empty() {
            self.0.push(concept);
        }
    }
}

/// What each member of a thing names, by the name of the member or the id of the element.
type Members = BTreeMap<String, Named>;

/// Returns what each member of `item`, an item of a resource, names. A note is what somebody
/// says of the item, and names nothing.
fn members_of(item: &Value) -> Members {
    let members = item.as_object().into_iter().flat_map(|item| item.iter());
    members
        .filter(|(name, _)| *name != "note")
        .map(|(name, member)| (name.to_owned(), Named::of_element(member)))
        .collect()
}

/// Adds to `found` each text in `node`, which stands in the element `id`. An answer from a list
/// of the archetype, such as a severity, names nothing.
fn take_texts(node: &Json, id: &str, found: &mut Members) {
    match node {
        Json::Object(members) => {
            if TEXTS.contains(&class(node)) {
                let terminology = node.pointer("/defining_code/terminology_id/value");
                if terminology.and_then(Json::as_str) != Some(LOCAL) {
                    found.entry(id.to_owned()).or_default().take_text(node);
                }
                return;
            }
            let own = node_id(node);
            let id = if own.is_empty() { id } else { own };
            for member in members.values() {
                take_texts(member, id, found);
            }
        }
        Json::Array(items) => items.iter().for_each(|item| take_texts(item, id, found)),
        _ => {}
    }
}

/// Whether `sent` names the same thing as `stood`: each member that names something in `stood`
/// and that `sent` still has names it there too, so a route that two reactions share makes them
/// no one reaction. `None` when there is no such member. For `is_medicine` see
/// `Named::stands_in`.
fn stand_in(stood: &Members, sent: &Members, is_medicine: bool) -> Option<bool> {
    let mut same = stood
        .iter()
        .filter_map(|(name, one)| one.stands_in(sent.get(name)?, is_medicine))
        .peekable();
    same.peek()?;
    Some(same.all(|is_same| is_same))
}

/// Returns `words` in lower case, one space apart, without the punctuation around each.
fn plain(words: &str) -> String {
    let words = words.to_lowercase();
    let words = words.split_whitespace();
    let words = words.map(|word| word.trim_matches([',', '.', ';', ':']));
    Vec::from_iter(words.filter(|word| !word.is_empty())).join(" ")
}

/// What a number that is written can say: the one value, or two where the sign in it can part the
/// thousands as well as the decimals, such as `1.000`.
type Number = BTreeSet<String>;

/// Returns the numbers in `words`, by their value, so `0,5` and `0.50` are one.
fn numbers(words: &BTreeSet<String>) -> Vec<Number> {
    let is_part = |one: char| one.is_ascii_digit() || ['.', ','].contains(&one);
    let parts = words
        .iter()
        .flat_map(|words| words.split(move |one| !is_part(one)));
    let parts = parts.map(|part| part.trim_matches(['.', ',']));
    parts.filter(|part| !part.is_empty()).map(number).collect()
}

/// Returns what `written`, digits with a point or a comma between some, can say.
fn number(written: &str) -> Number {
    let value = |whole: &str, rest: &str| {
        let digits = |part: &str| part.replace(['.', ','], "");
        let whole = digits(whole);
        let whole = Some(whole.trim_start_matches('0')).filter(|whole| !whole.is_empty());
        format!("{}.{}", whole.unwrap_or("0"), rest.trim_end_matches('0'))
    };
    let mut groups = written.split(['.', ',']);
    let first = groups.next().unwrap_or_default();
    let mut groups = groups.peekable();
    let is_grouped = groups.peek().is_some()
        && !first.starts_with('0')
        && first.len() <= 3
        && groups.all(|group| group.len() == 3);
    let grouped = is_grouped.then(|| value(written, ""));
    let read = match written.rsplit_once(['.', ',']) {
        Some((whole, rest)) => value(whole, rest),
        None => value(written, ""),
    };
    grouped.into_iter().chain([read]).collect()
}

impl<'a> Merge<'a> {
    /// Returns where the node at `place` of `all`, which stands at `at` and holds something
    /// unread, is in what was sent; `None` for one that stays by itself, since no read shows
    /// it or the update sends it back as nothing.
    ///
    /// It is the one that says the same, or else the only one that still names the same thing.
    ///
    /// # Errors
    ///
    /// Returns a `422` when what was sent may be that node or another one.
    pub(super) fn found(
        &self,
        all: &Siblings<'_, '_>,
        place: usize,
        at: &str,
    ) -> Result<Option<Found>, Refused> {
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
                [there] if self.stands_once(at, None) => Some(Found::At(there.place)),
                _ => None,
            });
        };
        if !mine.is_shown && is_read && !is_sent {
            let is_back = (document.into_iter().flatten())
                .any(|item| mine.item.is_some_and(|mine| alike(mine, item)));
            return Ok((!is_back).then_some(Found::Gone));
        }
        let is_alone = stands.len() == 1 && sent.len() == 1;
        let unclear = || self.unclear(all, place, at);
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
        let may_be =
            |one: &Part<'_>, other: &Part<'_>| !self.is_another_part((one, other), at, is_alone);
        let mut near = sent.iter().filter(is_new).filter(|part| may_be(mine, part));
        let mut open = stands.iter().filter(is_changed);
        match (near.next(), near.next()) {
            (None, _) => Ok(Some(Found::Gone)),
            (Some(only), None) if !open.any(|one| one.place != place && may_be(one, only)) => {
                Ok(Some(Found::At(only.place)))
            }
            _ => Err(unclear()),
        }
    }

    /// Returns the refusal of an update that may be about the node at `place` of `all`, which
    /// stands at `at`, or about another one.
    fn unclear(&self, all: &Siblings<'_, '_>, place: usize, at: &str) -> Refused {
        let held = all.held.get(&place).into_iter().flatten();
        let names: BTreeSet<&str> = held.map(|one| one.name.as_str()).collect();
        let node = name_at(self.index, at).unwrap_or_else(|| String::from("such parts"));
        let why = format!(
            "the record holds several {node}, and more about them than a read shows ({}). It is not clear which of them this update changes, so nothing is saved. Change one at a time, and send the others as they were read",
            Vec::from_iter(names).join(", "),
        );
        Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::NotSupported)
                .diagnosing(why)
                .at(self.place_of(at)),
        )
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
        let is_medicine = self.is_of_a_medicine();
        let items = stood.item.zip(sent.item);
        let is_same = items
            .and_then(|(read, sent)| stand_in(&members_of(read), &members_of(sent), is_medicine))
            .or_else(|| {
                let (stood, sent) = (&stood.node, &sent.node);
                if let Some(name) = name.as_deref() {
                    let sent = Named::of_node(sent, name);
                    return Named::of_node(stood, name).stands_in(&sent, is_medicine);
                }
                let [stood, sent] = [stood, sent].map(|node| {
                    let mut found = Members::new();
                    take_texts(&bare(node), "", &mut found);
                    found
                });
                stand_in(&stood, &sent, is_medicine)
            });
        is_same == Some(false)
    }

    /// Whether the entry `item` at `at` is about something else than `stood`: no code by which a
    /// read names it is still sent, or, where it gives none, not its words.
    pub(super) fn is_about_another(&self, (stood, item): (&Json, &Json), at: &str) -> bool {
        let Some(name) = self.naming(at) else {
            return false;
        };
        let is_medicine = self.is_of_a_medicine();
        let element = self.element_at(&format!("{at}{name}"));
        let items = element.and_then(|element| {
            let said = |resource: &'a Value| member(resource, element).map(|(_, value)| value);
            said(self.read).zip(said(self.document))
        });
        let is_same = items
            .and_then(|(read, sent)| {
                Named::of_element(read).stands_in(&Named::of_element(sent), is_medicine)
            })
            .or_else(|| {
                Named::of_node(stood, &name).stands_in(&Named::of_node(item, &name), is_medicine)
            });
        is_same == Some(false)
    }

    /// Whether the resource is about a medicine: an order, a use or a dose of one, or a vaccination.
    ///
    /// Its strength makes it another one, and codes of a class name many. A diagnosis or a reaction
    /// whose code or words are corrected is still that one while a code of it stands.
    fn is_of_a_medicine(&self) -> bool {
        self.kind.starts_with("Medication") || self.kind == "Immunization"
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

    /// Whether `one`, one of `sent`, stands for `stood`, the node at `at`: it is of the same node of
    /// the template, or says the same element where the update sends none of that node, as when one
    /// value becomes several.
    pub(super) fn is_place_of(
        &self,
        sent: &[Json],
        (one, stood): (&Json, &Json),
        at: &str,
    ) -> bool {
        self.is_alike(one, stood, at)
            || (!sent.iter().any(|sent| self.is_alike(sent, stood, at))
                && self.is_of_one_element(one, stood, at))
    }

    /// Whether `one` says the same element of the resource as `stood`, the node at `at`. A template
    /// can name one value and one of several differently, and give one id to siblings that say
    /// different things, such as the range and the comment of a result, so the rows that write them
    /// decide.
    pub(super) fn is_of_one_element(&self, one: &Json, stood: &Json, at: &str) -> bool {
        if self.is_alike(one, stood, at) {
            return true;
        }
        let from = |node: &Json| {
            let name = node.pointer("/name/value").and_then(Json::as_str);
            written_from(&self.mapped.named, at, name)
        };
        let is_at = node_id_matches(node_id(stood), node_id(one));
        is_at && !from(stood).is_disjoint(&from(one))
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

/// Returns the elements of the resource that `rows` write the node `name` at `at` from. An element
/// of a component of a result is that of the result, which has either.
fn written_from(rows: &[(RmPath, String)], at: &str, name: Option<&str>) -> BTreeSet<String> {
    let Some(last) = at.split('/').skip(1).count().checked_sub(1) else {
        return BTreeSet::new();
    };
    let rows = rows.iter().filter(|(path, _)| {
        let named = path.segments.get(last);
        let named = named.map(|step| step.predicate.name_value.as_deref());
        named.is_some_and(|named| named.is_none() || named == name)
            && rest_of(&unnamed(&path.to_string()), at).is_some()
    });
    let elements = rows.map(|(_, element)| element.replacen(COMPONENT, "", 1));
    elements.filter(|element| element.contains('.')).collect()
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

#[cfg(test)]
mod tests {
    use openehr_rm::v1_2::paths::RmPath;
    use serde_json::{Value as Json, json};

    use super::super::nodes::Lists;
    use super::{Named, plain, written_from};

    /// The node of an analyte that holds its elements.
    const ANALYTE: &str = "/items[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]";

    /// The rows of a result: its value, one of several, its range and its comment.
    fn rows() -> Vec<(RmPath, String)> {
        let rows = [
            ("at0001", "Analyte result", "Observation.value"),
            ("at0001", "One of several", "Observation.component"),
            ("at0001", "One of several", "Observation.component.value"),
            (
                "at0003",
                "Reference range",
                "Observation.referenceRange.text",
            ),
            ("at0003", "Comment", "Observation.note.text"),
        ];
        let rows = rows.map(|(id, name, element)| {
            let path = format!("{ANALYTE}/items[{id} and name/value='{name}']");
            (path.parse().expect("the path reads"), element.to_owned())
        });
        rows.to_vec()
    }

    /// Returns the element `id` with the name `name`, and a value when `is_valued`.
    fn element((id, name): (&str, &str), is_valued: bool) -> Json {
        let value = is_valued.then(|| json!({ "_type": "DV_TEXT", "value": "Invented" }));
        json!({ "_type": "ELEMENT", "archetype_node_id": id,
            "name": { "_type": "DV_TEXT", "value": name }, "value": value })
    }

    #[test]
    fn one_value_and_one_of_several_are_one_element_and_a_range_and_a_comment_are_two() {
        let of = |id: &str, name: &str| {
            written_from(&rows(), &format!("{ANALYTE}/items[{id}]"), Some(name))
        };
        let (one, several) = (
            of("at0001", "Analyte result"),
            of("at0001", "One of several"),
        );
        assert!(!one.is_disjoint(&several), "{one:?} and {several:?}");
        let (range, comment) = (of("at0003", "Reference range"), of("at0003", "Comment"));
        assert!(!range.is_empty() && !comment.is_empty());
        assert!(range.is_disjoint(&comment), "{range:?} and {comment:?}");
    }

    #[test]
    fn filling_a_sibling_of_another_meaning_takes_no_value_out() {
        let (range, comment) = (("at0003", "Reference range"), ("at0003", "Comment"));
        let at = format!("{ANALYTE}/items[at0003]");
        let stands = [element(range, true), element(comment, false)];
        let of = |node: &Json| written_from(&rows(), &at, node["name"]["value"].as_str());
        let is_range = |node: &Json| !of(node).is_disjoint(&of(&stands[0]));
        for (sent, is_filled) in [(comment, false), (range, true)] {
            let sent = [element(sent, true)];
            let lists = Lists {
                stands: &stands,
                sent: &sent,
            };
            assert_eq!(is_filled, lists.is_filled(is_range), "{sent:?}");
        }
    }

    /// What a medicine with the codes `codes` and the words `words` is named.
    fn medicine(words: &str, codes: &[&str]) -> Named {
        let targets: Vec<Json> = codes
            .iter()
            .skip(1)
            .map(|code| json!({"target": {"code_string": code}}))
            .collect();
        let mut named = Named::default();
        named.take_text(&json!({"value": words, "mappings": targets,
            "defining_code": codes.first().map(|code| json!({"code_string": code}))}));
        named
    }

    #[test]
    fn a_strength_is_told_by_its_number_and_not_by_how_it_is_written() {
        for (one, other, is_one) in [
            ("Synthetol 0,5 mg", "Synthetol tablet 0.50 mg", true),
            ("Synthetol 1000 mg", "Synthetol tablet 1.000 mg", true),
            ("Synthetol 1,000.5 mg", "Synthetol tablet 1000,5 mg", true),
            ("Synthetol", "Synthetol 500 mg", true),
            ("Synthetol type 2", "Synthetol type II", true),
            ("Synthetol 0.125 mg", "Synthetol 125 mg", false),
            ("Synthetol 0.5 mg", "Synthetol 5 mg", false),
            ("Synthetol 50 mg", "Synthetol 100 mg", false),
        ] {
            let [first, second] = [one, other].map(|words| medicine(words, &["X01"]));
            assert_eq!(
                Some(is_one),
                first.stands_in(&second, true),
                "{one}, {other}"
            );
            assert_eq!(
                Some(true),
                first.stands_in(&second, false),
                "{one}, {other}"
            );
        }
    }

    #[test]
    fn a_shared_code_beside_a_code_of_each_makes_two_medicines_alone() {
        let [first, second] = ["A", "B"].map(|own| medicine("Synthetol", &[own, "X01"]));
        assert_eq!(Some(false), first.stands_in(&second, true));
        assert_eq!(Some(true), first.stands_in(&second, false));
    }

    #[test]
    fn capitals_spaces_and_punctuation_tell_no_two_things_apart() {
        assert_eq!(plain("Asthma, mild"), plain(" asthma  MILD."));
    }

    #[test]
    fn a_sign_and_another_number_tell_two_things_apart() {
        for (one, other) in [
            ("HIV +", "HIV -"),
            ("HIV", "HIV -"),
            ("Ferritin < 15", "Ferritin > 15"),
            ("HbA1c 1.5", "HbA1c 15"),
            ("Diabetes type 1", "Diabetes type 2"),
        ] {
            assert_ne!(plain(one), plain(other), "{one}");
        }
    }
}
