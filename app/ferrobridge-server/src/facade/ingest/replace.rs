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
use fhirconnect::engine::identity::ROOT_PATH;
use fhirconnect::engine::kept::settled::returns;
use fhirconnect::engine::seam::identity::DerivedIdentity;
use fhirconnect::resolve::program::Program;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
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
/// its content and its `context` (openEHR RM EHR IM, `COMPOSITION`).
const FRAME: [&str; 5] = [
    "language",
    "territory",
    "category",
    "composer",
    "feeder_audit",
];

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
/// and when the resource maps to no entry of the program's archetype.
fn next(
    program: &Loaded,
    system_id: &str,
    (standing, target): (&CanonicalComposition, &Entry),
    sent: Sent<'_>,
) -> Result<Next, Refused> {
    let mapped = Mapped::of(program.program());
    let beside = beside(&mapped, standing, target);
    let entries = engine::entry::entries_of(program.program(), program.index(), standing)?;
    if wrote(system_id, standing) && beside.is_empty() && entries.len() <= 1 {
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
        return Ok(Next::Replaced(framed(standing, sent, content)));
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
    Ok(Next::Replaced(target.replaced(standing, item)))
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
    /// when it is about somebody else than the patient ([`about_another`]); the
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
    /// # Errors
    ///
    /// Returns the refusal of the engine, when `composition` does not map back.
    async fn outside_changed(
        &self,
        program: &Loaded,
        composition: &CanonicalComposition,
        target: &Entry,
        sent: Sent<'_>,
    ) -> Result<Vec<String>, Refused> {
        let mut outside = outside(program, sent)?;
        if outside.is_empty() {
            return Ok(outside);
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
        outside.retain(|path| !returns(sent.document, back.value(), path));
        Ok(outside)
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

/// Returns the FHIRPath of each element of `sent` whose value stands outside
/// the entry it maps to.
fn outside(program: &Loaded, sent: Sent<'_>) -> Result<Vec<String>, Refused> {
    let entry = engine::entry::entry_of(program.program(), program.index(), sent.built)?;
    let root = entry.as_ref().map_or(ROOT_PATH, Entry::identity_path);
    if root == ROOT_PATH {
        return Ok(Vec::new());
    }
    let mut found: Vec<String> = sent
        .arrived
        .iter()
        .filter(|arrival| arrival.reference().is_none())
        .filter(|arrival| {
            arrival
                .location()
                .openehr()
                .is_some_and(|path| !path.starts_with(root))
        })
        .filter_map(|arrival| arrival.location().fhir().map(str::to_owned))
        .collect();
    found.sort_unstable();
    found.dedup();
    Ok(found)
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

/// The archetypes a program maps.
struct Mapped(Vec<String>);

impl Mapped {
    /// Returns the archetypes on the way to every openEHR node `program` names.
    fn of(program: &Program) -> Self {
        let mut found = Vec::new();
        for root in program.roots() {
            archetypes(root.mappings(), &mut found);
        }
        Self(found)
    }

    /// Whether the program maps the archetype `id`.
    fn knows(&self, id: &str) -> bool {
        self.0.iter().any(|known| node_id_matches(known, id))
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

/// Collects the archetype ids on the way to every openEHR node `mappings`
/// name.
fn archetypes(mappings: &[Mapping], found: &mut Vec<String>) {
    for mapping in mappings {
        archetypes(mapping.followed_by(), found);
        match mapping.method() {
            Method::Slot { mappings, .. }
            | Method::SlotContext { mappings, .. }
            | Method::Reference { mappings, .. } => archetypes(mappings, found),
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => {}
        }
        let mut push = |target: &OpenehrTarget| {
            let path = target.node().aql_path().as_str();
            found.extend(
                path.split('[')
                    .skip(1)
                    .filter_map(|step| step.split([']', ',', ' ']).next())
                    .filter(|id| id.starts_with("openEHR-"))
                    .map(String::from),
            );
        };
        if let Some(target) = mapping.openehr() {
            push(target);
        }
        for written in mapping
            .manual()
            .iter()
            .flat_map(fhirconnect::resolve::program::manual::Manual::openehr)
        {
            if let Target::Openehr(target) = written.target() {
                push(target);
            }
        }
    }
}

/// Returns the composition of `sent` with `content`, and with who made
/// `standing`, when and where, but for what the resource itself says of it.
fn framed(
    standing: &CanonicalComposition,
    sent: Sent<'_>,
    content: Vec<serde_json::Value>,
) -> CanonicalComposition {
    let says = |path: &str| {
        sent.arrived
            .iter()
            .filter_map(|arrival| arrival.location().openehr())
            .any(|at| at == path || at.starts_with(&format!("{path}/")))
    };
    let mut value = sent.built.value().clone();
    let held = standing.value();
    if let Some(members) = value.as_object_mut() {
        if !content.is_empty() {
            members.insert(String::from("content"), serde_json::Value::Array(content));
        }
        for name in FRAME {
            if !says(&format!("/{name}")) {
                keep(members, held, name);
            }
        }
        if !members.contains_key("links") {
            keep(members, held, "links");
        }
        let stood = held.get("context").filter(|context| context.is_object());
        match (
            members
                .get_mut("context")
                .and_then(serde_json::Value::as_object_mut),
            stood,
        ) {
            (Some(event), Some(stood)) => {
                let names: BTreeSet<String> = event
                    .keys()
                    .chain(
                        stood
                            .as_object()
                            .into_iter()
                            .flat_map(serde_json::Map::keys),
                    )
                    .cloned()
                    .collect();
                for name in names {
                    if !says(&format!("/context/{name}")) {
                        keep(event, stood, &name);
                    }
                }
            }
            _ => keep(members, held, "context"),
        }
    }
    CanonicalComposition::new(value, sent.built.template_id(), sent.built.generation())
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
