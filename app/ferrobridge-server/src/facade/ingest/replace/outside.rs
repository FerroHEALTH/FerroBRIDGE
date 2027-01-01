// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which elements of a resource an update would leave as they stood, because
//! they are kept outside its entry and other content shares them.
//!
//! The composition the update would store is read back, and so is the one the
//! resource alone maps to. Where the two differ, the record would not say what
//! the resource does: a value that is changed, and one that is taken away. What
//! openEHR does not keep is in neither, so it is no change. No specification
//! governs this: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is read as the canonical JSON it is committed in"
)]

use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::arrival::Place;
use fhirconnect::engine::kept::settled::agree;
use fhirconnect::engine::kept::settled::member;
use fhirconnect::engine::kept::settled::one_instant;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::seam::identity::DerivedIdentity;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::model::ast::keyword::Direction;
use fhirconnect::resolve::program::manual::Manual;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::program::root::Root;
use fhirconnect::resolve::program::target::FhirTarget;
use fhirconnect::resolve::program::target::Target;
use fhirconnect::tree::Occurrence;
use fhirconnect::tree::locate::locate;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::audit::COMPOSER;
use openehr_mapping_core::composition::filled::START;
use openehr_mapping_core::index::paths::FlatId;

use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::ingest::Ingest;
use crate::facade::ingest::Refused;
use crate::facade::ingest::binding::canonical_as;
use crate::facade::ingest::order::just_written;
use crate::facade::ingest::providers::implied;
use crate::facade::ingest::refusal::engine_refusal;
use crate::facade::ingest::revision::Revision;
use crate::facade::programs::Loaded;
use crate::terminology::failed_upstream;

use super::Sent;
use super::mapped::own_element;
use super::merge::defaulted;
use super::target_of;

impl Ingest<'_> {
    /// Returns the FHIRPath of each element of `sent` that belongs to the whole
    /// composition and that `next`, which is `standing` with the entry `target`
    /// alone replaced, does not say as `sent` does.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the engine when `next` does not map back or the
    /// terminology server did not answer, and a `500` when the template cannot
    /// answer for a place in it.
    pub(super) async fn outside_changed(
        &self,
        program: &Loaded,
        (standing, next): (&CanonicalComposition, &CanonicalComposition),
        target: &Entry,
        sent: Sent<'_>,
    ) -> Result<Vec<String>, Refused> {
        let Outside { arrived, elements } = Outside::of(program, sent)?;
        if arrived.is_empty() && elements.is_empty() {
            return Ok(Vec::new());
        }
        let after = self
            .read_out(program, &target.isolate(next))
            .await
            .map_err(|error| engine_refusal(&error))?
            .into_value();
        let read = Read {
            sent: sent.document,
            before: self.readable(program, &target.isolate(standing)).await?,
            after,
            whole: self.readable(program, &alike(standing, sent.built)).await?,
        };
        let mut changed = BTreeSet::new();
        for Arrived {
            path,
            place,
            element,
        } in arrived
        {
            let held = engine::entry::value_at(program.index(), next, place)?;
            let built = engine::entry::value_at(program.index(), sent.built, place)?;
            let stands = held
                .zip(built)
                .is_some_and(|(held, built)| one_value(&held, &built));
            if !stands && !element.is_some_and(|element| read.stands(element)) {
                changed.insert(path.to_owned());
            }
        }
        let kind = program.program().resource().as_str();
        for element in &elements {
            let path = format!("{kind}.{element}");
            let named = changed.iter().any(|named| {
                named
                    .strip_prefix(&path)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
            });
            if !named && !read.agrees(element) {
                changed.insert(path);
            }
        }
        Ok(changed.into_iter().collect())
    }

    /// Runs `composition` out to FHIR.
    ///
    /// The status of an order is not in it, and was held against the record
    /// before ([`crate::facade::ingest::order`]), so each reads as an order no
    /// step names.
    async fn read_out(
        &self,
        program: &Loaded,
        composition: &CanonicalComposition,
    ) -> Result<Outcome<Value>, EngineError> {
        self.translator
            .run(crate::terminology::Direction::ToFhir, |terminology| {
                engine::outbound(
                    program.program(),
                    program.index(),
                    composition,
                    (&DerivedIdentity, &just_written()),
                    terminology,
                    self.demographics,
                )
            })
            .await
    }

    /// Returns the resource that the entry `revision` names reads as before the update, or nothing
    /// when it does not map back.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`target_of`] and of a terminology server that did not answer.
    pub(in crate::facade::ingest) async fn standing_read(
        &self,
        program: &Loaded,
        revision: &Revision<'_>,
    ) -> Result<Option<Value>, Refused> {
        let index = program.index();
        let standing = canonical_as(revision.standing, index.template_id(), index.generation())?;
        let standing = implied(&standing);
        let target = target_of(program, &standing, revision)?;
        self.readable(program, &target.isolate(&standing)).await
    }

    /// Returns the resource `composition` reads as, or nothing when it does not
    /// map back, which then agrees with no other.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a terminology server that did not answer.
    pub(super) async fn readable(
        &self,
        program: &Loaded,
        composition: &CanonicalComposition,
    ) -> Result<Option<Value>, Refused> {
        let shown = self.shown(program, composition).await?;
        Ok(shown.map(Outcome::into_value))
    }

    /// Returns the run that reads `composition` out to FHIR, with what it left unread, or
    /// nothing when it does not map back.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a terminology server that did not answer.
    pub(super) async fn shown(
        &self,
        program: &Loaded,
        composition: &CanonicalComposition,
    ) -> Result<Option<Outcome<Value>>, Refused> {
        match self.read_out(program, composition).await {
            Ok(shown) => Ok(Some(shown)),
            Err(error) if failed_upstream(&error) => Err(engine_refusal(&error)),
            // NOTE: no specification governs this: our own design; the caller refuses what it
            // cannot show to stand, so a composition no reader can read is no error of its own.
            Err(_) => Ok(None),
        }
    }

    /// Returns the run that reads `built`, what an update maps to, out beside `standing`, to be
    /// held against `shown`, that of the standing entry; `None` when that left nothing unread, so
    /// that nothing asks what the update changes.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a terminology server that did not answer, and a `500` when the
    /// entries of a composition cannot be named.
    pub(super) async fn shown_after(
        &self,
        program: &Loaded,
        shown: &Outcome<Value>,
        (standing, built): (&CanonicalComposition, &CanonicalComposition),
    ) -> Result<Option<Outcome<Value>>, Refused> {
        let mut warnings = shown.warnings().iter();
        if !warnings.any(|warning| matches!(*warning.loss(), Loss::Unread { .. })) {
            return Ok(None);
        }
        let built = under_its_name(program, standing, alike(standing, built))?;
        self.shown(program, &built).await
    }
}

/// The resource an update sends and what the compositions about it read as.
struct Read<'a> {
    /// The resource.
    sent: &'a Value,
    /// The standing entry.
    before: Option<Value>,
    /// The entry the update would leave.
    after: Value,
    /// The composition the resource alone maps to.
    whole: Option<Value>,
}

impl Read<'_> {
    /// Whether the update would leave `element` as the resource says it.
    ///
    /// A server's own reading is held against the resource itself too, so what a
    /// client sends as it was given is never a change.
    fn agrees(&self, element: &str) -> bool {
        agree(self.sent, &self.after, element)
            || self
                .whole
                .as_ref()
                .is_some_and(|whole| agree(whole, &self.after, element))
    }

    /// Whether `element` stood already as the resource says it, though the
    /// record writes it otherwise.
    ///
    /// One that stands in the entry too is read from there, so what it reads as
    /// has to have been the same before the entry was replaced. One that is not
    /// read at all shows nothing.
    fn stands(&self, element: &str) -> bool {
        member(&self.after, element).is_some()
            && self.agrees(element)
            && self
                .before
                .as_ref()
                .is_some_and(|before| agree(before, &self.after, element))
    }
}

/// One element of a resource with a value outside its entry.
struct Arrived<'a> {
    /// Its FHIRPath.
    path: &'a str,
    /// Where the value is.
    place: &'a Place,
    /// The element of the resource, `None` when it is one of a resource it
    /// references.
    element: Option<&'a str>,
}

/// What of a resource stands outside the entry it maps to.
#[derive(Default)]
struct Outside<'a> {
    /// The elements it was sent with, once for each place.
    ///
    /// An element can stand in the entry as well, such as a time that is the
    /// start of the composition too. The part outside counts.
    arrived: Vec<Arrived<'a>>,
    /// Every element of the resource type the program writes there.
    elements: BTreeSet<String>,
}

impl<'a> Outside<'a> {
    /// Returns what of `sent` stands outside its entry.
    fn of(program: &Loaded, sent: Sent<'a>) -> Result<Self, Refused> {
        let mut outside = Self::default();
        let entry = engine::entry::entry_of(program.program(), program.index(), sent.built)?;
        let under = entry.and_then(|entry| program.program().root_at(entry.root()));
        let Some((under, root)) = under.and_then(|under| Some((under, Root::node(under)?))) else {
            return Ok(outside);
        };
        for arrival in sent.arrived {
            let Some(path) = arrival.location().fhir() else {
                continue;
            };
            let element = arrival.reference().is_none().then(|| element_of(path));
            outside.arrived.extend(
                arrival
                    .places()
                    .iter()
                    .filter(|place| !place.node().lies_in(root))
                    .map(|place| Arrived {
                        path,
                        place,
                        element: element.flatten(),
                    }),
            );
        }
        let kind = program.program().resource().as_str();
        written(under.mappings(), (root, kind), None, &mut outside.elements);
        Ok(outside)
    }
}

/// Collects the elements of the resource type `kind` that `mappings` write
/// outside the entry at `root`.
///
/// `within` is the element that holds a resource the rows are about, when they
/// are about one the resource references.
fn written(
    mappings: &[Mapping],
    (root, kind): (&FlatId, &str),
    within: Option<&str>,
    found: &mut BTreeSet<String>,
) {
    for mapping in mappings {
        if mapping.direction() == Some(Direction::OpenehrToFhir) {
            continue;
        }
        let own = |target: &FhirTarget| {
            let path = locate(&Value::Null, target.resolved(), &Occurrence::default());
            own_element(kind, &path).map(String::from)
        };
        let mut elements: Vec<String> = match within {
            Some(within) => vec![within.to_owned()],
            None => mapping.fhir().and_then(own).into_iter().collect(),
        };
        if elements.is_empty() {
            let entries = mapping.manual().iter().flat_map(Manual::fhir);
            elements.extend(entries.filter_map(|entry| match entry.target() {
                Target::Fhir(target) => own(target),
                Target::Openehr(_) => None,
            }));
        }
        let entries = mapping.manual().iter().flat_map(Manual::openehr);
        let mut targets = mapping
            .openehr()
            .into_iter()
            .chain(entries.filter_map(|entry| match entry.target() {
                Target::Openehr(target) => Some(target.as_ref()),
                Target::Fhir(_) => None,
            }));
        if targets.any(|target| !target.node().flat_id().lies_in(root)) {
            found.extend(elements.iter().cloned());
        }
        written(mapping.followed_by(), (root, kind), within, found);
        match mapping.method() {
            Method::Slot { mappings, .. } | Method::SlotContext { mappings, .. } => {
                written(mappings, (root, kind), within, found);
            }
            Method::Reference { mappings, .. } => {
                let holds = elements.first().map(String::as_str);
                if let Some(holds) = holds {
                    written(mappings, (root, kind), Some(holds), found);
                }
            }
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => {}
        }
    }
}

/// Returns the element of a resource that `path`, a FHIRPath from the type of
/// the resource on, stands in, without its index.
pub(super) fn element_of(path: &str) -> Option<&str> {
    path.split('.').nth(1)?.split('[').next()
}

/// Returns `built` with its entry under the `uid` of that of `standing`, which it keeps
/// ([`super::unread`]) and which goes out as an identifier where the entry has no number.
///
/// # Errors
///
/// Returns a `500` when the entries of a composition cannot be named.
fn under_its_name(
    program: &Loaded,
    standing: &CanonicalComposition,
    built: CanonicalComposition,
) -> Result<CanonicalComposition, Refused> {
    let entry_of = |composition: &CanonicalComposition| {
        engine::entry::entry_of(program.program(), program.index(), composition)
    };
    let (Some(stood), Some(entry)) = (entry_of(standing)?, entry_of(&built)?) else {
        return Ok(built);
    };
    let uid = stood.item(standing).and_then(|item| item.get("uid"));
    let (Some(uid), Some(mut item)) = (uid, entry.item(&built).cloned()) else {
        return Ok(built);
    };
    if let Some(members) = item.as_object_mut() {
        members.insert(String::from("uid"), uid.clone());
    }
    Ok(entry.replaced(&built, item).unwrap_or(built))
}

/// Returns `built` as it is read beside `standing`: under the `uid` of that, and
/// with its values where the runs of both filled in their own.
///
/// Neither is a word of the resource, so a difference there is no change of it.
/// The author and the start keep what the run of `built` filled in, since its
/// audit says of that value alone that nobody stated it, and no reader gives it.
fn alike(standing: &CanonicalComposition, built: &CanonicalComposition) -> CanonicalComposition {
    let (mut value, held) = (built.value().clone(), standing.value());
    if let (Some(members), Some(uid)) = (value.as_object_mut(), held.get("uid")) {
        members.insert(String::from("uid"), uid.clone());
    }
    let stood = defaulted(standing);
    let filled = defaulted(built);
    let both = filled.intersection(&stood);
    for path in both.filter(|path| ![COMPOSER, START].contains(&path.as_str())) {
        if let (Some(slot), Some(member)) = (value.pointer_mut(path), held.pointer(path)) {
            *slot = member.clone();
        }
    }
    CanonicalComposition::new(value, built.template_id(), built.generation())
}

/// Whether two values of a composition are the same, an instant in any way of
/// writing it.
fn one_value(held: &serde_json::Value, built: &serde_json::Value) -> bool {
    match (held, built) {
        (serde_json::Value::Object(held), serde_json::Value::Object(built)) => {
            held.len() == built.len()
                && held
                    .iter()
                    .all(|(name, held)| built.get(name).is_some_and(|built| one_value(held, built)))
        }
        (serde_json::Value::Array(held), serde_json::Value::Array(built)) => {
            held.len() == built.len()
                && held
                    .iter()
                    .zip(built)
                    .all(|(held, built)| one_value(held, built))
        }
        (serde_json::Value::String(held), serde_json::Value::String(built)) => {
            held == built || one_instant(held, built)
        }
        _ => held == built,
    }
}
