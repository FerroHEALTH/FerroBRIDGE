// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an update leaves of the composition it changes: everything but the
//! entry of the resource it names.
//!
//! R4 `update` replaces one resource
//! (<https://hl7.org/fhir/R4/http.html#update>), and a composition can hold
//! what another application stored beside it: a medicine, an alert, its author
//! and who took part. So the new version is the standing one with the one
//! entry in it replaced. The composition the resource maps to is taken whole
//! only for one this bridge wrote that holds nothing else, whose author and
//! times are the resource's own too. No specification governs how one entry is
//! put into a composition: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]

use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::arrival::Arrival;
use fhirconnect::engine::arrival::Place;
use fhirconnect::engine::family::DEFAULTED;
use fhirconnect::engine::identity::ROOT_PATH;
use fhirconnect::engine::kept::settled::returns;
use fhirconnect::engine::seam::identity::DerivedIdentity;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::manual::Manual;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::program::root::Root;
use fhirconnect::resolve::program::target::OpenehrTarget;
use fhirconnect::resolve::program::target::Target;
use http::StatusCode;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::matching::node_id_matches;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::terminology::Direction;

use super::Ingest;
use super::Refused;
use super::Revision;
use super::binding::canonical_of;
use super::binding::strict_read;
use super::refusal::about_another;
use super::refusal::engine_refusal;
use super::refusal::not_admitted;

/// The classes of the openEHR EHR IM that hold clinical content of their own.
const ENTRIES: [&str; 6] = [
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

/// The member of an `EVENT_CONTEXT` that says when the event began, which every
/// one has (openEHR RM EHR IM, `EVENT_CONTEXT`).
const START_TIME: &str = "start_time";

/// The member of an `EVENT_CONTEXT` that lists who took part.
const PARTICIPATIONS: &str = "participations";

/// The resource an update sends, and what of it the composition it maps to
/// holds.
#[derive(Clone, Copy)]
pub(super) struct Sent<'a> {
    /// The resource.
    pub(super) document: &'a Value,
    /// The composition it maps to.
    pub(super) built: &'a CanonicalComposition,
    /// The elements of it that composition holds, each with its place there.
    pub(super) arrived: &'a [Arrival],
}

/// How the next version of a composition came about.
#[derive(Debug, Clone, PartialEq)]
enum Next {
    /// It is the composition the resource maps to: the standing one was this
    /// bridge's and held nothing else.
    Built(CanonicalComposition),
    /// It is the standing composition with the one entry replaced.
    Replaced(CanonicalComposition),
}

impl Next {
    /// Returns the composition.
    fn into_composition(self) -> CanonicalComposition {
        match self {
            Self::Built(composition) | Self::Replaced(composition) => composition,
        }
    }
}

/// Returns the version of `standing` in which the entry `target` is the one of
/// `sent`, for the bridge named `system_id`.
///
/// # Errors
///
/// Returns a `422` when the resource maps to the whole composition and a
/// section of that holds an entry the resource does not have beside its own,
/// and when the resource maps to no entry of the program's archetype; and a
/// `500` when the entry is not found again.
fn next(
    program: &Loaded,
    system_id: &str,
    (standing, target): (&CanonicalComposition, &Entry),
    sent: Sent<'_>,
) -> Result<Next, Refused> {
    let mapped = Mapped::of(program.program());
    let beside = beside(&mapped, standing, target);
    let entries = engine::entry::entries_of(program.program(), program.index(), standing)?;
    let own = wrote(system_id, standing);
    if own && beside.is_empty() && entries.len() <= 1 {
        return Ok(Next::Built(sent.built.clone()));
    }
    if target.identity_path() == ROOT_PATH {
        let content = around(&mapped, standing, sent.built).ok_or_else(|| {
            Refused::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::error(IssueType::NotSupported).diagnosing(format!(
                    "a section of the composition holds {} beside what this {} says, and replacing it would take that out of the record, so nothing is changed",
                    beside.join(", "),
                    program.program().resource().as_str()
                )),
            )
        })?;
        return Ok(Next::Replaced(framed(
            &mapped,
            (standing, own),
            sent.built,
            content,
        )));
    }
    let item = engine::entry::entry_of(program.program(), program.index(), sent.built)?
        .and_then(|entry| entry.item(sent.built).cloned())
        .ok_or_else(|| {
            Refused::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::error(IssueType::Processing)
                    .diagnosing("the resource maps to no entry of the archetype the program maps"),
            )
        })?;
    let replaced = target.replaced(standing, item).ok_or_else(|| {
        Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the entry {} is not where the composition was read to hold it, so nothing is changed",
                target.identity_path()
            )),
        )
    })?;
    Ok(Next::Replaced(replaced))
}

impl Ingest<'_> {
    /// Returns the composition an update of one entry commits: the standing one
    /// of `revision` with that entry replaced by the one of `sent`.
    ///
    /// The standing `uid` names the version the update follows, so the new
    /// composition leaves it out, as a built one carries none (no specification
    /// governs this: our own design).
    ///
    /// # Errors
    ///
    /// Returns a `404` when the standing version no longer holds the entry, or
    /// when it is about somebody else than the patient ([`about_another`]) or is
    /// no resource of the mapping ([`not_admitted`]); a `422` when the entry
    /// answers as more than one resource ([`super::several::refuse`]); the
    /// refusal of [`next`]; and a `422` naming each element the resource would
    /// change outside its entry, where other content shares it.
    pub(super) async fn replaced(
        &self,
        program: &Loaded,
        revision: &Revision<'_>,
        sent: Sent<'_>,
    ) -> Result<CanonicalComposition, Refused> {
        let standing = canonical_of(revision.standing, sent.built)?;
        let target = engine::entry::entry_named(
            program.program(),
            program.index(),
            &standing,
            revision.entry_path,
        )?
        .ok_or_else(|| {
            Refused::new(
                StatusCode::NOT_FOUND,
                Issue::error(IssueType::NotFound).diagnosing(format!(
                    "the composition version {} no longer holds the entry the resource names",
                    revision.preceding.value()
                )),
            )
        })?;
        if !target.is_about_patient() {
            return Err(about_another("the resource to update"));
        }
        if !target.is_admitted() {
            return Err(not_admitted("the resource to update"));
        }
        super::several::refuse(program, &target, &standing)?;
        let next = next(
            program,
            &self.settings.system_id,
            (&standing, &target),
            sent,
        )?;
        if let Next::Replaced(composition) = &next {
            let changed = self
                .outside_changed(program, composition, &target, sent)
                .await?;
            if !changed.is_empty() {
                return Err(shared(changed));
            }
        }
        Ok(without_uid(&next.into_composition()))
    }

    /// Returns what an update of the entry `target` of `standing` by `sent`
    /// would commit, or nothing when it would change what the whole composition
    /// shares. A create sent again changes nothing, so it is held against this.
    ///
    /// # Errors
    ///
    /// Returns the refusal of [`next`], and a `422` when the composition is no
    /// valid openEHR `COMPOSITION`.
    pub(super) async fn resent(
        &self,
        program: &Loaded,
        (standing, target): (&CanonicalComposition, &Entry),
        sent: Sent<'_>,
    ) -> Result<Option<Composition>, Refused> {
        let next = next(program, &self.settings.system_id, (standing, target), sent)?;
        if let Next::Replaced(composition) = &next
            && !self
                .outside_changed(program, composition, target, sent)
                .await?
                .is_empty()
        {
            return Ok(None);
        }
        strict_read(&next.into_composition()).map(Some)
    }

    /// Returns the FHIRPath of each element of `sent` that belongs to the whole
    /// composition and that `composition`, which replaces the entry `target`
    /// alone, holds with another value: a time or an author.
    ///
    /// An element of the resource is held against what `composition` reads as.
    /// One of a resource it references, such as the name of a requester, is
    /// held against the value it became.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the engine, when `composition` does not map back,
    /// and a `500` when the template cannot answer for a place in it.
    async fn outside_changed(
        &self,
        program: &Loaded,
        composition: &CanonicalComposition,
        target: &Entry,
        sent: Sent<'_>,
    ) -> Result<Vec<String>, Refused> {
        let (own, reached) = outside(program, sent)?;
        let mut changed = Vec::new();
        for (path, place) in reached {
            let held = engine::entry::value_at(program.index(), composition, place)?;
            let built = engine::entry::value_at(program.index(), sent.built, place)?;
            if built.is_none() || held != built {
                changed.push(path.to_owned());
            }
        }
        if own.is_empty() {
            return Ok(listed(changed));
        }
        let alone = target.isolate(composition);
        let back = self
            .translator
            .run(Direction::ToFhir, |terminology| {
                engine::outbound(
                    program.program(),
                    program.index(),
                    &alone,
                    &DerivedIdentity,
                    terminology,
                    self.demographics,
                )
            })
            .await
            .map_err(|error| engine_refusal(&error))?;
        changed.extend(
            own.into_iter()
                .filter(|path| !returns(sent.document, back.value(), path))
                .map(str::to_owned),
        );
        Ok(listed(changed))
    }
}

/// Returns the refusal of an update that would change `changed`, which belongs
/// to the whole composition and is shared with its other content.
fn shared(changed: Vec<String>) -> Refused {
    let issues = changed
        .into_iter()
        .map(|path| {
            Issue::error(IssueType::NotSupported)
                .diagnosing(format!(
                    "`{path}` belongs to the whole composition, which this update shares with other content or another author, so an update of this resource alone cannot change it"
                ))
                .at(path)
        })
        .collect();
    Refused::of(StatusCode::UNPROCESSABLE_ENTITY, issues)
}

/// Returns `paths` in order, each once.
fn listed(mut paths: Vec<String>) -> Vec<String> {
    paths.sort_unstable();
    paths.dedup();
    paths
}

/// The elements of a resource that stand outside its entry: the FHIRPath of
/// each of its own, and of each of a resource it references with the place.
type Outside<'a> = (Vec<&'a str>, Vec<(&'a str, &'a Place)>);

/// Returns each element of `sent` with a value outside the entry it maps to.
///
/// An element can stand in the entry as well, such as a time that is the start
/// of the composition too. The part outside counts.
fn outside<'a>(program: &Loaded, sent: Sent<'a>) -> Result<Outside<'a>, Refused> {
    let entry = engine::entry::entry_of(program.program(), program.index(), sent.built)?;
    let root = entry
        .and_then(|entry| program.program().root_at(entry.root()))
        .and_then(Root::node);
    let (mut own, mut reached) = (Vec::new(), Vec::new());
    let Some(root) = root else {
        return Ok((own, reached));
    };
    for arrival in sent.arrived {
        let Some(path) = arrival.location().fhir() else {
            continue;
        };
        for place in arrival.places() {
            if place.node().lies_in(root) {
                continue;
            }
            if arrival.reference().is_none() {
                own.push(path);
            } else {
                reached.push((path, place));
            }
        }
    }
    Ok((own, reached))
}

/// Whether the bridge named `system_id` wrote `composition`, which its
/// `FEEDER_AUDIT` says ([`fhirconnect::engine::origin::Origin`]).
fn wrote(system_id: &str, composition: &CanonicalComposition) -> bool {
    let audit = composition.value().get("feeder_audit");
    ["feeder_system_audit", "originating_system_audit"]
        .iter()
        .any(|part| {
            audit
                .and_then(|audit| audit.get(part)?.get("system_id")?.as_str())
                .is_some_and(|named| named == system_id)
        })
}

/// What of a composition the rows of a program read and write.
#[derive(Default)]
struct Mapped {
    /// The archetypes on the way to its nodes.
    archetypes: BTreeSet<String>,
    /// The paths of its nodes, with the attributes below them.
    paths: BTreeSet<String>,
    /// The functions of the participations it writes.
    functions: BTreeSet<String>,
}

impl Mapped {
    /// Returns what the rows of `program` name.
    fn of(program: &Program) -> Self {
        let mut mapped = Self::default();
        for root in program.roots() {
            mapped.take(root.mappings());
        }
        mapped
    }

    /// Adds what `mappings` and the rows below them name.
    fn take(&mut self, mappings: &[Mapping]) {
        for mapping in mappings {
            self.take(mapping.followed_by());
            match mapping.method() {
                Method::Slot { mappings, .. }
                | Method::SlotContext { mappings, .. }
                | Method::Reference { mappings, .. } => self.take(mappings),
                Method::Participation { function } => {
                    self.functions.insert(function.clone());
                }
                Method::Value | Method::Link { .. } | Method::Programmed { .. } => {}
            }
            if let Some(target) = mapping.openehr() {
                self.name(target);
            }
            for written in mapping.manual().iter().flat_map(Manual::openehr) {
                if let Target::Openehr(target) = written.target() {
                    self.name(target);
                }
            }
        }
    }

    /// Adds the path of `target` and the archetypes on it.
    fn name(&mut self, target: &OpenehrTarget) {
        let mut path = target.node().aql_path().as_str().to_owned();
        self.archetypes.extend(
            path.split('[')
                .skip(1)
                .filter_map(|step| step.split([']', ',', ' ']).next())
                .filter(|id| id.starts_with("openEHR-"))
                .map(String::from),
        );
        for segment in &target.tail().segments {
            path.push('/');
            path.push_str(segment.attribute.as_str());
        }
        self.paths.insert(path);
    }

    /// Whether the program maps the archetype `id`.
    fn knows(&self, id: &str) -> bool {
        self.archetypes
            .iter()
            .any(|known| node_id_matches(known, id))
    }

    /// Whether a row reads or writes what stands at `path` or below it.
    fn reads(&self, path: &str) -> bool {
        self.paths.iter().any(|mapped| {
            mapped
                .strip_prefix(path)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '[']))
        })
    }
}

/// Returns the archetype of each entry of `composition` that is not in
/// `target` and that the program does not map.
fn beside(mapped: &Mapped, composition: &CanonicalComposition, target: &Entry) -> Vec<String> {
    let own = |node: &serde_json::Value, id: &str| {
        mapped.knows(id) || (target.identity_path() != ROOT_PATH && target.holds(composition, node))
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
fn around(
    mapped: &Mapped,
    standing: &CanonicalComposition,
    built: &CanonicalComposition,
) -> Option<Vec<serde_json::Value>> {
    let content = |composition: &CanonicalComposition| {
        composition
            .value()
            .get("content")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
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

/// Returns `built` with `content` and with what of `standing` no row of the
/// program reads.
///
/// A member a row reads is the one `built` has, and is gone when that has none:
/// the resource took it out. A start time the run filled in from its clock says
/// nothing of the event, so the standing one stays. The `feeder_audit` names the
/// source of the version, so it is the new one, unless another application wrote
/// the standing one.
fn framed(
    mapped: &Mapped,
    (standing, own): (&CanonicalComposition, bool),
    built: &CanonicalComposition,
    content: Vec<serde_json::Value>,
) -> CanonicalComposition {
    let mut value = built.value().clone();
    let held = standing.value();
    if let Some(members) = value.as_object_mut() {
        if !content.is_empty() {
            members.insert(String::from("content"), serde_json::Value::Array(content));
        }
        for name in FRAME {
            if !mapped.reads(&format!("/{name}")) {
                keep(members, held, name);
            }
        }
        if !own {
            keep(members, held, "feeder_audit");
        }
        let stood = held.get("context").and_then(serde_json::Value::as_object);
        let event = members
            .get_mut("context")
            .and_then(serde_json::Value::as_object_mut);
        match (event, stood) {
            (Some(event), Some(stood)) => {
                around_event(mapped, stood, event, starts_by_default(built));
            }
            _ => keep(members, held, "context"),
        }
    }
    CanonicalComposition::new(value, built.template_id(), built.generation())
}

/// Gives the `EVENT_CONTEXT` `event` what of `stood` no row reads, as [`framed`]
/// says; `filled` tells whether the run filled in its start time.
fn around_event(
    mapped: &Mapped,
    stood: &serde_json::Map<String, serde_json::Value>,
    event: &mut serde_json::Map<String, serde_json::Value>,
    filled: bool,
) {
    let names: BTreeSet<String> = event.keys().chain(stood.keys()).cloned().collect();
    for name in names {
        let read = mapped.reads(&format!("/context/{name}"));
        if name == PARTICIPATIONS && (!read || !mapped.functions.is_empty()) {
            let both = who_took_part(mapped, stood.get(&name), event.get(&name));
            if !both.is_empty() {
                event.insert(name, serde_json::Value::Array(both));
            }
        } else if !read || (name == START_TIME && filled) {
            match stood.get(&name) {
                Some(member) => event.insert(name, member.clone()),
                None => event.remove(&name),
            };
        }
    }
}

/// Returns the participations of `sent` after those of `stood` with a function no
/// row writes.
///
/// A run also names who a source only mentions, such as the operator of a
/// message, so a function no row writes can stand in both: each stays, once.
fn who_took_part(
    mapped: &Mapped,
    stood: Option<&serde_json::Value>,
    sent: Option<&serde_json::Value>,
) -> Vec<serde_json::Value> {
    let list = |member: Option<&serde_json::Value>| {
        member
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let sent = list(sent);
    let mut both = list(stood);
    both.retain(|one| !mapped.functions.contains(function_of(one)) && !sent.contains(one));
    both.extend(sent);
    both
}

/// Returns the function `participation` names, empty when it names none.
fn function_of(participation: &serde_json::Value) -> &str {
    participation
        .pointer("/function/value")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
}

/// Whether the run that built `composition` filled in its start time, which its
/// `FEEDER_AUDIT` lists ([`fhirconnect::engine::family::feeder_audit`]).
fn starts_by_default(composition: &CanonicalComposition) -> bool {
    composition
        .value()
        .pointer("/feeder_audit/feeder_system_item_ids")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .any(|item| {
            let text = |name: &str| item.get(name).and_then(serde_json::Value::as_str);
            text("type") == Some(DEFAULTED) && text("id") == Some("/context/start_time")
        })
}

/// Gives `members` the member `name` as `held` has it, and none when it has
/// none.
fn keep(
    members: &mut serde_json::Map<String, serde_json::Value>,
    held: &serde_json::Value,
    name: &str,
) {
    match held.get(name) {
        Some(member) => {
            members.insert(name.to_owned(), member.clone());
        }
        None => {
            members.remove(name);
        }
    }
}

/// Returns `composition` without its `uid`.
fn without_uid(composition: &CanonicalComposition) -> CanonicalComposition {
    let mut value = composition.value().clone();
    if let Some(members) = value.as_object_mut() {
        members.remove("uid");
    }
    CanonicalComposition::new(value, composition.template_id(), composition.generation())
}
