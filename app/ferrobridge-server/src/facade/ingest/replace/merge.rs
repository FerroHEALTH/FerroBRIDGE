// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What of a standing composition stays when a resource takes a place in it.
//!
//! What a row of the program writes is the resource's to say, so it is as sent
//! and gone when it is not sent. What no row writes belongs to whoever stored
//! it, and stays. No specification governs the split: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::identity::ROOT_PATH;
use fhirconnect::engine::library::directions::overall;
use fhirconnect::model::ast::keyword::Direction;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::manual::Manual;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::program::target::OpenehrTarget;
use fhirconnect::resolve::program::target::Target;
use fhirconnect::tree::Occurrence;
use fhirconnect::tree::locate::locate;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::audit::COMPOSER;
use openehr_mapping_core::composition::audit::DEFAULTED;
use openehr_mapping_core::composition::audit::keep_composer;
use openehr_mapping_core::composition::filled::START;
use openehr_mapping_core::composition::filled::Stated;
use openehr_mapping_core::composition::filled::keep_filled_times;
use openehr_mapping_core::index::matching::node_id_matches;
use openehr_rm::v1_2::paths::RmPath;

use super::outside::element_of;
use crate::facade::engine::entry::Entry;

/// The classes of the openEHR EHR IM that hold clinical content of their own.
pub(super) const ENTRIES: [&str; 6] = [
    "OBSERVATION",
    "EVALUATION",
    "INSTRUCTION",
    "ACTION",
    "ADMIN_ENTRY",
    "GENERIC_ENTRY",
];

/// The members of a `COMPOSITION` that say who made it and what it is, beside
/// its content, its `context` and its `feeder_audit` (openEHR RM EHR IM,
/// `COMPOSITION`).
const FRAME: [&str; 5] = ["language", "territory", "category", "composer", "links"];

/// The member of an `EVENT_CONTEXT` that lists who took part.
const PARTICIPATIONS: &str = "participations";

/// The member of an `EVENT_CONTEXT` that holds what a template adds to it.
const OTHER_CONTEXT: &str = "other_context";

/// The item ids of a `FEEDER_AUDIT` that list what a run filled in.
const FILLED: &str = "/feeder_audit/feeder_system_item_ids";

/// The member of a `FEEDER_AUDIT` that [`FILLED`] names.
const FILLED_ITEMS: &str = "feeder_system_item_ids";

/// A JSON object of a composition.
type Members = serde_json::Map<String, serde_json::Value>;

/// What of a composition the rows of a program map.
#[derive(Default)]
pub(super) struct Mapped {
    /// The archetypes on the way to its nodes.
    archetypes: BTreeSet<String>,
    /// The paths of the nodes it writes, with the attributes below them, each
    /// with the element of the resource it is written from, when one is named.
    paths: BTreeMap<String, Option<String>>,
    /// The functions of the participations it writes.
    functions: BTreeSet<String>,
    /// The nodes a row only reads, by their path, each with the element it is read as.
    read: BTreeMap<String, (RmPath, String)>,
    /// The nodes that say again what a function reads of the nodes beside them, each with the
    /// element that function gives.
    said_again: Vec<(String, String)>,
}

impl Mapped {
    /// Returns what the rows of `program` name.
    pub(super) fn of(program: &Program) -> Self {
        let mut mapped = Self::default();
        for root in program.roots() {
            mapped.take(root.mappings(), true);
        }
        mapped
    }

    /// Adds what `mappings` and the rows below them name, which `written` says
    /// a resource can write.
    fn take(&mut self, mappings: &[Mapping], written: bool) {
        for mapping in mappings {
            let written = written && mapping.direction() != Some(Direction::OpenehrToFhir);
            self.take(mapping.followed_by(), written);
            match mapping.method() {
                Method::Slot { mappings, .. }
                | Method::SlotContext { mappings, .. }
                | Method::Reference { mappings, .. } => self.take(mappings, written),
                Method::Participation { function } if written => {
                    self.functions.insert(function.clone());
                }
                Method::Participation { .. }
                | Method::Value
                | Method::Link { .. }
                | Method::Programmed { .. } => {}
            }
            let element = mapping
                .fhir()
                .map(|target| locate(&Value::Null, target.resolved(), &Occurrence::default()));
            if let Some(target) = mapping.openehr() {
                self.name(target, element.as_ref(), written);
                if let Some(element) = &element {
                    self.read_only(target, element, (mapping.method(), written));
                }
            }
            for entry in mapping.manual().iter().flat_map(Manual::openehr) {
                if let Target::Openehr(target) = entry.target() {
                    self.name(target, element.as_ref(), written);
                }
            }
        }
    }

    /// Adds what a row that takes `target` out as `element` says of what no row writes: the
    /// node itself, when the row is not `written`, and what says again what its function reads.
    fn read_only(
        &mut self,
        target: &OpenehrTarget,
        element: &str,
        (method, written): (&Method, bool),
    ) {
        let node = target.node();
        let path = unnamed(node.aql_path().as_str());
        match method {
            Method::Value if !written && target.tail().segments.is_empty() => {
                let read = (node.rm_path().clone(), element.to_owned());
                self.read.insert(path, read);
            }
            Method::Programmed { code, .. } if code == overall::ORDER_DIRECTIONS => {
                let again = overall::SAID_AGAIN.iter();
                let again = again.map(|port| (format!("{path}/{port}"), element.to_owned()));
                self.said_again.extend(again);
            }
            _ => {}
        }
    }

    /// Adds the archetypes on the path of `target`, and the path itself when
    /// it is `written`, from `element`.
    fn name(&mut self, target: &OpenehrTarget, element: Option<&String>, written: bool) {
        let mut path = target.node().aql_path().as_str().to_owned();
        self.archetypes.extend(
            path.split('[')
                .skip(1)
                .filter_map(|step| step.split([']', ',', ' ']).next())
                .filter(|id| id.starts_with("openEHR-"))
                .map(String::from),
        );
        if !written {
            return;
        }
        for segment in &target.tail().segments {
            path.push('/');
            path.push_str(segment.attribute.as_str());
        }
        self.paths
            .entry(unnamed(&path))
            .or_insert_with(|| element.cloned());
    }

    /// Whether the program maps the archetype `id`.
    pub(super) fn knows(&self, id: &str) -> bool {
        self.archetypes
            .iter()
            .any(|known| node_id_matches(known, id))
    }

    /// Whether a row writes what stands at `path` or below it.
    pub(super) fn writes(&self, path: &str) -> bool {
        self.rows(path).next().is_some()
    }

    /// Whether a row writes `participation`, one of the list at `path`: one of its function,
    /// or the whole list where no row names a function.
    pub(super) fn writes_participation(
        &self,
        path: &str,
        participation: &serde_json::Value,
    ) -> bool {
        let named = self.functions.contains(function_of(participation));
        self.writes(path) && (named || self.functions.is_empty())
    }

    /// Returns the element of the resource that the mandatory node at the openEHR
    /// `path` is written from, whose row names the node or the `ELEMENT` it is the
    /// value of.
    pub(super) fn element(&self, path: &str) -> Option<String> {
        let path = unnamed(path);
        let holder = path.strip_suffix("/value").unwrap_or(&path);
        self.rows(holder).flatten().next().cloned()
    }

    /// Returns the element of the resource each row that writes at `path` or
    /// below it takes, `None` for a row that names none.
    pub(super) fn rows<'a>(&'a self, path: &str) -> impl Iterator<Item = Option<&'a String>> {
        self.paths
            .iter()
            .filter(move |(mapped, _)| {
                mapped
                    .strip_prefix(path)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '[']))
            })
            .map(|(_, element)| element.as_ref())
    }

    /// Returns each element of a resource of the type `kind` that a row writes from.
    pub(super) fn elements<'a>(&'a self, kind: &str) -> BTreeSet<&'a str> {
        let paths = self.paths.values().flatten();
        paths.filter_map(|path| own_element(kind, path)).collect()
    }

    /// Returns the path of each node that a row reads and none writes, with the element of a
    /// resource of the type `kind` that this row alone gives, so that an update that sends the
    /// element back says of the node that it stands.
    pub(super) fn one_way<'a>(&'a self, kind: &str) -> Vec<(&'a RmPath, &'a str)> {
        let written = self.elements(kind);
        let read = self.read.iter().filter(|(path, _)| !self.writes(path));
        read.filter_map(|(_, (path, element))| Some((path, own_element(kind, element)?)))
            .filter(|(_, element)| !written.contains(element))
            .collect()
    }

    /// Returns the path of each node that says again what an element says that `is_changed`
    /// holds of, with that element.
    pub(super) fn outdated<'a>(
        &'a self,
        kind: &str,
        is_changed: impl Fn(&str) -> bool,
    ) -> Vec<(&'a str, &'a str)> {
        let again = self.said_again.iter();
        again
            .filter_map(|(path, element)| Some((path.as_str(), own_element(kind, element)?)))
            .filter(|(_, element)| is_changed(element))
            .collect()
    }
}

/// Returns the element of a resource of the type `kind` that the FHIRPath `path` stands in,
/// `None` for the path of the resource itself and for one of another type.
pub(super) fn own_element<'p>(kind: &str, path: &'p str) -> Option<&'p str> {
    let is_own = path
        .strip_prefix(kind)
        .is_some_and(|rest| rest.starts_with('.'));
    element_of(path).filter(|_| is_own)
}

/// Returns the element of the resource for each value `standing` states that a
/// row writes and that nobody sent, which `unsaid` names by its path.
///
/// The value cannot be removed here, so to keep it would answer a success for
/// what was not done. A value the run that wrote `standing` filled in says
/// nothing, so that one is never named here.
pub(super) fn unstated(
    mapped: &Mapped,
    standing: &CanonicalComposition,
    unsaid: &BTreeSet<String>,
) -> BTreeSet<String> {
    unsaid
        .difference(&defaulted(standing))
        .filter(|path| standing.value().pointer(path).is_some() && mapped.writes(path))
        .map(|path| mapped.rows(path).flatten().next().unwrap_or(path).clone())
        .collect()
}

/// Returns the openEHR `path` with each step named by its node id alone, without
/// the name a template tells two nodes of one id apart by.
pub(super) fn unnamed(path: &str) -> String {
    let mut steps = path.split('[');
    let mut plain = String::from(steps.next().unwrap_or_default());
    for step in steps {
        let (inside, rest) = step.split_once(']').unwrap_or((step, ""));
        let id = inside.split([',', ' ']).next().unwrap_or_default();
        for part in ["[", id, "]", rest] {
            plain.push_str(part);
        }
    }
    plain
}

/// Returns the archetype of each entry of `composition` that is not in
/// `target` and that the program does not map.
pub(super) fn beside(
    mapped: &Mapped,
    composition: &CanonicalComposition,
    target: &Entry,
) -> Vec<String> {
    let own = |node: &serde_json::Value, id: &str| {
        mapped.knows(id)
            || (target.identity_path() != ROOT_PATH && target.holds(composition.value(), node))
    };
    let mut found = Vec::new();
    others(composition.value(), &own, &mut found);
    found.sort_unstable();
    found.dedup();
    found
}

/// Returns the content of `built` with each item of `standing` the program does
/// not map at the place it stands, or nothing when one item holds both.
///
/// The place counts, because a later entry of one kind is named by it
/// ([`Entry::identity_path`]).
pub(super) fn around(
    mapped: &Mapped,
    standing: &CanonicalComposition,
    built: &CanonicalComposition,
) -> Option<Vec<serde_json::Value>> {
    let content = |composition: &CanonicalComposition| listed(composition.value().get("content"));
    let mut own = content(built).into_iter();
    let mut placed = Vec::new();
    for item in content(standing) {
        let (mut foreign, mut ours) = (Vec::new(), Vec::new());
        others(&item, &|_, id| mapped.knows(id), &mut foreign);
        others(&item, &|_, id| !mapped.knows(id), &mut ours);
        match (foreign.is_empty(), ours.is_empty()) {
            (false, false) => return None,
            (true, false) => placed.extend(own.next()),
            (_, true) => placed.push(item),
        }
    }
    placed.extend(own);
    Some(placed)
}

/// Collects the archetype of each openEHR entry at or below `value` that `own`
/// does not know.
fn others(
    value: &serde_json::Value,
    own: &impl Fn(&serde_json::Value, &str) -> bool,
    found: &mut Vec<String>,
) {
    let text = |name: &str| value.get(name).and_then(serde_json::Value::as_str);
    if text("_type").is_some_and(|class| ENTRIES.contains(&class)) {
        let id = text("archetype_node_id").unwrap_or_default();
        if !own(value, id) {
            found.push(id.to_owned());
        }
        return;
    }
    match value {
        serde_json::Value::Object(members) => {
            for member in members.values() {
                others(member, own, found);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                others(item, own, found);
            }
        }
        _ => {}
    }
}

/// Returns `built` with what of `standing` the resource does not say, where
/// `standing` holds nothing but the entry of that resource.
///
/// `unsaid` is the path of each value nobody sent. The standing value stays
/// there; one it states and a row writes is refused before ([`unstated`]). The
/// `feeder_audit` is the new one, which names the source of the version.
pub(super) fn whole(
    mapped: &Mapped,
    standing: &CanonicalComposition,
    built: &CanonicalComposition,
    unsaid: &BTreeSet<String>,
) -> CanonicalComposition {
    let (mut value, held) = (built.value().clone(), standing.value());
    let mut stays = BTreeSet::new();
    let mut settle = |members: &mut Members, held: &serde_json::Value, name: &str, path: String| {
        let sent = members.contains_key(name) && !unsaid.contains(&path);
        let gone = !members.contains_key(name) && mapped.writes(&path);
        if let Some(member) = held.get(name).filter(|_| !sent && !gone) {
            members.insert(name.to_owned(), member.clone());
            stays.insert(path);
        }
    };
    if let Some(members) = value.as_object_mut() {
        for name in FRAME {
            settle(members, held, name, format!("/{name}"));
        }
        if let Some(stood) = held.get("context") {
            match members
                .get_mut("context")
                .and_then(serde_json::Value::as_object_mut)
            {
                Some(event) => {
                    for name in stood.as_object().into_iter().flat_map(Members::keys) {
                        match name.as_str() {
                            PARTICIPATIONS => take_part(mapped, stood, event, true),
                            OTHER_CONTEXT => add_context(mapped, stood, event),
                            _ => settle(event, stood, name, format!("/context/{name}")),
                        }
                    }
                }
                None => keep(members, held, "context"),
            }
        }
    }
    list_filled(&mut value, (standing, built), &stays);
    CanonicalComposition::new(value, built.template_id(), built.generation())
}

/// Makes the audit of `value` say which of its values a run filled in, and what
/// with.
///
/// Of the values at `stays`, taken from `standing`, those are the ones
/// `standing` says it of, and no other. The author and the start are the only
/// ones an audit holds the value of too, so what it says of them comes from the
/// composition each was taken from. One `built` states is stated from then on,
/// also when it is the filled one.
fn list_filled(
    value: &mut serde_json::Value,
    (standing, built): (&CanonicalComposition, &CanonicalComposition),
    stays: &BTreeSet<String>,
) {
    list_stayed(value, standing, stays);
    keep_filled_times(standing.value(), built.value(), value);
    let author = if stays.contains(COMPOSER) {
        standing
    } else {
        built
    };
    keep_composer(author.value(), built.value(), value);
}

/// Lists in the audit of `value` the path of each value at `stays` that a run
/// filled in, as `standing` says.
fn list_stayed(
    value: &mut serde_json::Value,
    standing: &CanonicalComposition,
    stays: &BTreeSet<String>,
) {
    let Some(audit) = value
        .get_mut("feeder_audit")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return;
    };
    let stayed = |item: &serde_json::Value| filled_path(item).is_some_and(|at| stays.contains(at));
    let mut items = listed(audit.remove(FILLED_ITEMS).as_ref());
    items.retain(|item| !stayed(item));
    let stood = listed(standing.value().pointer(FILLED));
    let filled = defaulted(standing);
    let still = |item: &serde_json::Value| filled_path(item).is_some_and(|at| filled.contains(at));
    items.extend(stood.into_iter().filter(|item| stayed(item) && still(item)));
    if !items.is_empty() {
        audit.insert(String::from(FILLED_ITEMS), serde_json::Value::Array(items));
    }
}

/// Returns `built` with `content` and with what of `standing` no row of the
/// program writes.
///
/// A member a row writes is the one `built` has, and is gone when that has none:
/// the resource took it out. A value nobody sent, whose path `unsaid` holds, says
/// nothing, so the standing one stays. The `feeder_audit` names the
/// source of the version, so it is the new one, unless another application wrote
/// the standing one: `own` is whether this bridge did.
pub(super) fn framed(
    mapped: &Mapped,
    (standing, own): (&CanonicalComposition, bool),
    (built, unsaid): (&CanonicalComposition, &BTreeSet<String>),
    content: Vec<serde_json::Value>,
) -> CanonicalComposition {
    let mut value = built.value().clone();
    let held = standing.value();
    let mut stays = BTreeSet::new();
    if let Some(members) = value.as_object_mut() {
        if !content.is_empty() {
            members.insert(String::from("content"), serde_json::Value::Array(content));
        }
        for name in FRAME {
            let path = format!("/{name}");
            if !mapped.writes(&path) || unsaid.contains(&path) {
                keep(members, held, name);
                stays.insert(path);
            }
        }
        if !own {
            keep(members, held, "feeder_audit");
        }
        let stood = held.get("context").filter(|stood| stood.is_object());
        let event = members
            .get_mut("context")
            .and_then(serde_json::Value::as_object_mut);
        match (event, stood) {
            (Some(event), Some(stood)) => {
                around_event(mapped, stood, event, (unsaid, &mut stays));
            }
            _ => keep(members, held, "context"),
        }
    }
    list_filled(&mut value, (standing, built), &stays);
    CanonicalComposition::new(value, built.template_id(), built.generation())
}

/// Gives the `EVENT_CONTEXT` `event` what of `stood` no row writes or nobody
/// sent, as [`framed`] says, and adds the path of each to `stays`.
fn around_event(
    mapped: &Mapped,
    stood: &serde_json::Value,
    event: &mut Members,
    (unsaid, stays): (&BTreeSet<String>, &mut BTreeSet<String>),
) {
    let held = stood.as_object().into_iter().flat_map(Members::keys);
    let names: BTreeSet<String> = event.keys().chain(held).cloned().collect();
    for name in names {
        let path = format!("/context/{name}");
        if name == PARTICIPATIONS {
            take_part(mapped, stood, event, false);
        } else if name == OTHER_CONTEXT {
            add_context(mapped, stood, event);
        } else if !mapped.writes(&path) || unsaid.contains(&path) {
            keep(event, stood, &name);
            stays.insert(path);
        }
    }
}

/// Gives `event` the participations of `stood` with a function no row writes,
/// each where it stood, beside its own.
///
/// A run also names who a source only mentions, such as the operator of a
/// message, so a function no row writes can stand in both. `replacing` is
/// whether the one sent then takes the place of the other; otherwise each stays,
/// once. Where a row writes the whole list, it is the one sent.
fn take_part(mapped: &Mapped, stood: &serde_json::Value, event: &mut Members, replacing: bool) {
    if mapped.functions.is_empty() && mapped.writes("/context/participations") {
        return;
    }
    let sent = listed(event.get(PARTICIPATIONS));
    let mut both = listed(stood.get(PARTICIPATIONS));
    both.retain(|one| {
        let function = function_of(one);
        let named = replacing && sent.iter().any(|other| function_of(other) == function);
        sent.contains(one) || !(named || mapped.functions.contains(function))
    });
    for one in sent {
        if !both.contains(&one) {
            both.push(one);
        }
    }
    if !both.is_empty() {
        event.insert(String::from(PARTICIPATIONS), serde_json::Value::Array(both));
    }
}

/// Returns the function `participation` names, empty when it names none.
fn function_of(participation: &serde_json::Value) -> &str {
    participation
        .pointer("/function/value")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
}

/// Gives `event` the items of the `other_context` of `stood` that no row
/// writes, beside its own.
fn add_context(mapped: &Mapped, stood: &serde_json::Value, event: &mut Members) {
    let Some(held) = stood.get(OTHER_CONTEXT) else {
        return;
    };
    let path = format!("/context/{OTHER_CONTEXT}[{}]", node_id(held));
    let writes = |at: &str| mapped.writes(at);
    if let Some(merged) = beside_items(&writes, &path, held, event.remove(OTHER_CONTEXT)) {
        event.insert(String::from(OTHER_CONTEXT), merged);
    }
}

/// Returns `sent`, the node at `path`, with the items of `stood` there that
/// `writes` does not say of their path that a resource writes them, each where it
/// stood.
///
/// A node `sent` holds itself is never one of them, whatever `writes` says of it.
pub(super) fn beside_items(
    writes: &dyn Fn(&str) -> bool,
    path: &str,
    stood: &serde_json::Value,
    sent: Option<serde_json::Value>,
) -> Option<serde_json::Value> {
    if stood.get("items").is_none() {
        return sent;
    }
    let mut own = listed(sent.as_ref().and_then(|sent| sent.get("items")));
    let said: BTreeSet<String> = own.iter().map(|item| node_id(item).to_owned()).collect();
    let mut items = Vec::new();
    for item in listed(stood.get("items")) {
        let id = node_id(&item);
        let at = format!("{path}/items[{id}]");
        if !said.iter().any(|sent| node_id_matches(sent, id)) && !writes(&at) {
            items.push(item);
            continue;
        }
        let place = own
            .iter()
            .position(|sent| node_id_matches(node_id(sent), id));
        let sent = place.map(|place| own.remove(place));
        items.extend(beside_items(writes, &at, &item, sent));
    }
    items.extend(own);
    if items.is_empty() {
        return sent;
    }
    let mut node = sent.unwrap_or_else(|| stood.clone());
    if let Some(members) = node.as_object_mut() {
        members.insert(String::from("items"), serde_json::Value::Array(items));
    }
    Some(node)
}

/// Returns the node id of the `LOCATABLE` `node`, empty when it has none.
pub(super) fn node_id(node: &serde_json::Value) -> &str {
    node.get("archetype_node_id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
}

/// Returns the items of the list `member`, none when there is no list.
fn listed(member: Option<&serde_json::Value>) -> Vec<serde_json::Value> {
    member
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Returns the path of each value the run that built `composition` filled in,
/// which its `FEEDER_AUDIT` lists
/// ([`fhirconnect::engine::family::feeder_audit`]).
///
/// The audit holds what the author and the start were filled with, so one that
/// was corrected since is stated and is none of these.
pub(super) fn defaulted(composition: &CanonicalComposition) -> BTreeSet<String> {
    composition
        .value()
        .pointer(FILLED)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(filled_path)
        .filter(|path| match *path {
            COMPOSER => composition.has_no_stated_composer(),
            START => Stated::start_in(composition.value()).is_none(),
            _ => true,
        })
        .map(String::from)
        .collect()
}

/// Returns the path `item` of a `FEEDER_AUDIT` says a run filled in, `None`
/// for an item of another kind.
fn filled_path(item: &serde_json::Value) -> Option<&str> {
    let text = |name: &str| item.get(name).and_then(serde_json::Value::as_str);
    text("id").filter(|_| text("type") == Some(DEFAULTED))
}

/// Gives `members` the member `name` as `held` has it, and none when it has
/// none.
fn keep(members: &mut Members, held: &serde_json::Value, name: &str) {
    match held.get(name) {
        Some(member) => {
            members.insert(name.to_owned(), member.clone());
        }
        None => {
            members.remove(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use openehr_mapping_core::composition::CanonicalComposition;
    use openehr_mapping_core::composition::audit::COMPOSER;
    use openehr_mapping_core::composition::audit::FILLED_VALUE;
    use openehr_mapping_core::composition::audit::unhandled;
    use openehr_mapping_core::composition::filled::START;
    use openehr_mapping_core::composition::filled::Stated;
    use openehr_mapping_core::template::Generation;

    use super::Mapped;
    use super::beside_items;
    use super::defaulted;
    use super::framed;
    use super::unstated;
    use super::whole;

    /// The rows of a program that writes `paths`.
    fn writing(paths: &[&str]) -> Mapped {
        Mapped {
            paths: paths
                .iter()
                .map(|path| (String::from(*path), None))
                .collect(),
            ..Mapped::default()
        }
    }

    /// The composition with the members of `value`.
    fn composition(value: serde_json::Value) -> CanonicalComposition {
        CanonicalComposition::new(value, "synthetic.v1", Generation::Adl14)
    }

    #[test]
    fn what_was_filled_in_gives_way_to_what_stands_and_is_no_longer_listed() {
        let filled = |ids: &[&str]| {
            let ids: Vec<_> = ids
                .iter()
                .map(|id| serde_json::json!({ "id": id, "type": "defaulted" }))
                .collect();
            serde_json::json!({ "feeder_system_item_ids": ids })
        };
        let standing = composition(serde_json::json!({
            "composer": { "name": "Dr A" },
            "context": {
                "start_time": { "value": "2026-02-16T08:00:00+01:00" },
                "location": "Room 1",
                "end_time": { "value": "2026-02-16T09:00:00+01:00" }
            }
        }));
        let built = composition(serde_json::json!({
            "composer": { "name": "Dr B" },
            "context": { "start_time": { "value": "2026-03-01T10:00:00Z" } },
            "feeder_audit": filled(&["/context/start_time", "/context/setting"])
        }));
        let mapped = writing(&["/composer", "/context/start_time", "/context/end_time"]);
        assert_eq!(
            &serde_json::json!({
                "composer": { "name": "Dr B" },
                "context": {
                    "start_time": { "value": "2026-02-16T08:00:00+01:00" },
                    "location": "Room 1"
                },
                "feeder_audit": filled(&["/context/setting"])
            }),
            whole(&mapped, &standing, &built, &defaulted(&built)).value(),
            "the author is the one sent, the end is taken away, and the start and the place stand"
        );
    }

    #[test]
    fn a_value_left_out_is_named_where_a_row_writes_it_and_the_record_states_it() {
        let standing = |filled: &[&str]| {
            let ids: Vec<_> = filled
                .iter()
                .map(|id| serde_json::json!({ "id": id, "type": "defaulted" }))
                .collect();
            composition(serde_json::json!({
                "composer": { "name": "Dr A" },
                "context": {
                    "start_time": { "value": "2026-02-16T08:00:00+01:00" },
                    "health_care_facility": { "name": "Invented Place" }
                },
                "feeder_audit": { "feeder_system_item_ids": ids }
            }))
        };
        let mapped = Mapped {
            paths: [
                ("/composer", "MedicationRequest.requester"),
                ("/context/start_time", "MedicationRequest.authoredOn"),
            ]
            .map(|(path, element)| (String::from(path), Some(String::from(element))))
            .into(),
            ..Mapped::default()
        };
        let unsaid = [
            "/composer",
            "/context/start_time",
            "/context/health_care_facility",
        ]
        .map(String::from)
        .into();
        for (filled, left_out) in [
            (
                vec![],
                vec![
                    "MedicationRequest.authoredOn",
                    "MedicationRequest.requester",
                ],
            ),
            (
                vec!["/context/start_time"],
                vec!["MedicationRequest.requester"],
            ),
            (vec!["/composer", "/context/start_time"], vec![]),
        ] {
            assert_eq!(
                left_out,
                Vec::from_iter(unstated(&mapped, &standing(&filled), &unsaid)),
                "{filled:?} was filled in"
            );
        }
    }

    #[test]
    fn a_kept_value_is_listed_as_filled_in_only_where_the_record_lists_it() {
        let place = serde_json::json!({ "name": "Invented Place" });
        let item = |id: &str| serde_json::json!({ "id": id, "type": "defaulted" });
        let standing = composition(serde_json::json!({
            "composer": { "name": "Dr A" },
            "context": { "health_care_facility": place },
            "feeder_audit": {
                "feeder_system_item_ids": [item("/context/health_care_facility")]
            }
        }));
        let built = composition(serde_json::json!({
            "composer": { "name": "Dr B" },
            "context": {},
            "feeder_audit": { "feeder_system_item_ids": [item("/composer")] }
        }));
        let unsaid = [String::from("/composer")].into();
        let framed = framed(
            &writing(&["/composer"]),
            (&standing, true),
            (&built, &unsaid),
            Vec::new(),
        );
        assert_eq!(standing.value(), framed.value());
        assert_eq!(
            standing.value(),
            whole(&writing(&["/composer"]), &standing, &built, &unsaid).value()
        );
    }

    /// A composition by `author` that starts at `start`, whose audit says that a
    /// run filled both in, with `filled` in this order, and handled it at `at`.
    fn filled_in([author, start]: [&str; 2], filled: [&str; 2], at: &str) -> CanonicalComposition {
        let time = |value: &str| serde_json::json!({ "_type": "DV_DATE_TIME", "value": value });
        let text = |value: &str| serde_json::json!({ "_type": "DV_TEXT", "value": value });
        let element = |name: &str, value: serde_json::Value| {
            serde_json::json!({
                "_type": "ELEMENT", "archetype_node_id": FILLED_VALUE,
                "name": text(name), "value": value
            })
        };
        let item = |id: &str| serde_json::json!({ "id": id, "type": "defaulted" });
        composition(serde_json::json!({
            "composer": { "name": author },
            "context": { "start_time": time(start) },
            "feeder_audit": {
                "originating_system_audit": { "system_id": "bridge" },
                "feeder_system_audit": {
                    "system_id": "bridge",
                    "time": time(at),
                    "other_details": { "items": [
                        element(START, time(filled[1])),
                        element("/composer/name", text(filled[0]))
                    ]}
                },
                "feeder_system_item_ids": [item(COMPOSER), item(START)]
            }
        }))
    }

    /// The caller who stood in for the author first, and the time of it.
    const FIRST: [&str; 2] = ["Synthetic Clerk", "2026-03-01T10:00:00.123Z"];

    /// Another caller, and a later time.
    const LATER: [&str; 2] = ["Synthetic Machine", "2026-03-02T11:00:00.456Z"];

    /// Returns both versions an update leaves of `standing`: of one that holds
    /// nothing else, and of one that holds more.
    fn both(
        standing: &CanonicalComposition,
        built: &CanonicalComposition,
    ) -> [CanonicalComposition; 2] {
        let mapped = writing(&[COMPOSER, START]);
        let unsaid = defaulted(built);
        [
            whole(&mapped, standing, built, &unsaid),
            framed(&mapped, (standing, true), (built, &unsaid), Vec::new()),
        ]
    }

    #[test]
    fn a_filled_author_and_start_that_stay_are_still_filled_and_a_resend_is_no_change() {
        let standing = filled_in(FIRST, FIRST, FIRST[1]);
        for next in both(&standing, &filled_in(LATER, LATER, LATER[1])) {
            let held = next.value();
            assert_eq!(Some(FIRST[0]), held["composer"]["name"].as_str());
            assert_eq!(
                Some(FIRST[1]),
                held["context"]["start_time"]["value"].as_str()
            );
            let stated = Stated::of(held);
            assert!(stated.value().get("composer").is_none(), "{held}");
            assert_eq!(None, stated.start(), "{held}");
            assert_eq!(
                Some(LATER[1]),
                held["feeder_audit"]["feeder_system_audit"]["time"]["value"].as_str(),
                "the audit says when the later one was handled"
            );
            assert_eq!(unhandled(standing.value().clone()), unhandled(held.clone()));
        }
    }

    #[test]
    fn an_author_and_a_start_corrected_since_stay_and_are_stated() {
        let corrected = ["Dr A", "2026-02-16T08:00:00+01:00"];
        let standing = filled_in(corrected, FIRST, FIRST[1]);
        assert!(defaulted(&standing).is_empty(), "both were corrected");
        let built = filled_in(LATER, LATER, LATER[1]);
        assert_eq!(
            2,
            unstated(&writing(&[COMPOSER, START]), &standing, &defaulted(&built)).len(),
            "an update that leaves them out takes stated values away"
        );
        for next in both(&standing, &built) {
            let stated = Stated::of(next.value());
            assert_eq!(
                Some(corrected[0]),
                stated.value()["composer"]["name"].as_str()
            );
            assert_eq!(Some(corrected[1]), stated.start());
            assert!(defaulted(&next).is_empty(), "{}", next.value());
        }
    }

    #[test]
    fn a_stated_author_and_start_take_the_place_of_filled_ones() {
        let sent = ["Dr B", "2026-02-17T09:00:00+01:00"];
        let mut said = filled_in(sent, sent, LATER[1]).value().clone();
        said["feeder_audit"] = serde_json::json!({
            "originating_system_audit": { "system_id": "bridge" }
        });
        for next in both(&filled_in(FIRST, FIRST, FIRST[1]), &composition(said)) {
            let stated = Stated::of(next.value());
            assert_eq!(Some(sent[0]), stated.value()["composer"]["name"].as_str());
            assert_eq!(Some(sent[1]), stated.start());
            assert!(defaulted(&next).is_empty(), "{}", next.value());
        }
    }

    #[test]
    fn a_participant_the_resource_does_not_name_stays() {
        let of = |function: &str, name: &str| {
            serde_json::json!({
                "function": { "value": function }, "performer": { "name": name }
            })
        };
        let event = |participants: &[serde_json::Value]| {
            composition(serde_json::json!({ "context": { "participations": participants } }))
        };
        let standing = event(&[
            of("operator", "First"),
            of("witness", "Invented Witness"),
            of("requester", "Taken away"),
        ]);
        let mapped = Mapped {
            functions: BTreeSet::from([String::from("requester")]),
            ..Mapped::default()
        };
        assert_eq!(
            &event(&[of("witness", "Invented Witness"), of("operator", "Second")]),
            &whole(
                &mapped,
                &standing,
                &event(&[of("operator", "Second")]),
                &BTreeSet::new()
            )
        );
    }

    #[test]
    fn an_item_of_the_context_no_row_writes_stays_where_it_stood() {
        let node = |items: &[(&str, &str)]| {
            let items: Vec<_> = items
                .iter()
                .map(|(id, value)| serde_json::json!({ "archetype_node_id": id, "value": value }))
                .collect();
            serde_json::json!({ "archetype_node_id": "at0001", "items": items })
        };
        let path = "/context/other_context[at0001]";
        let mapped = writing(&[
            "/context/other_context[at0001]/items[at0002]",
            "/context/other_context[at0001]/items[at0005]",
        ]);
        let stood = node(&[
            ("at0002", "R-1"),
            ("at0009", "of another application"),
            ("at0005", "preliminary"),
        ]);
        assert_eq!(
            Some(node(&[
                ("at0009", "of another application"),
                ("at0005", "final")
            ])),
            beside_items(
                &|at| mapped.writes(at),
                path,
                &stood,
                Some(node(&[("at0005", "final")]))
            ),
            "the number is taken away and the status is the one sent"
        );
    }
}
