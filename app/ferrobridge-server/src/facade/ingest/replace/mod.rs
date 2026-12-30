// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an update leaves of the composition it changes: everything but the
//! entry of the resource it names.
//!
//! R4 `update` replaces one resource
//! (<https://hl7.org/fhir/R4/http.html#update>), and a composition can hold
//! what another application stored beside it: a medicine, an alert, its author
//! and who took part. So what counts is whether other content shares it:
//!
//! - A composition that holds this one entry is the resource's own, whoever
//!   wrote it. The update is applied whole, with the time, the status and the
//!   author as sent, and keeps what the resource does not say ([`merge::whole`]).
//!   One that leaves out a value that cannot be removed here is refused by name
//!   ([`merge::unstated`]).
//! - In one that holds more, the one entry is replaced, and an update that would
//!   change what the others share is refused by name ([`outside`]). A resource
//!   that is a part of an entry, such as a specimen, always shares it.
//!
//! What the entry itself holds and no read shows stays in both while it is still true, and the
//! answer names what goes ([`unread`]).
//!
//! No specification governs how one entry is put into a composition: our own
//! design.

use std::borrow::Cow;
use std::collections::BTreeSet;

use fhir_types::codec::Value;
use fhirconnect::engine::arrival::Arrival;
use fhirconnect::engine::identity::ROOT_PATH;
use fhirconnect::engine::outcome::Outcome;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::traverse::error::EngineError;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::audit::COMPOSER;
use openehr_mapping_core::index::paths::AqlPath;
use openehr_mapping_core::template::PathError;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::engine::entry::EntryError;
use crate::facade::handlers::laboratory_group::Place;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;

use super::Ingest;
use super::Refused;
use super::Revision;
use super::binding::as_the_record_stands;
use super::binding::canonical_as;
use super::binding::canonical_of;
use super::binding::strict_read;
use super::order::identified;
use super::providers::{explicit, implied};
use super::refusal::about_another;
use super::refusal::not_admitted;
use super::refusal::of_another_result;

mod mapped;
mod merge;
mod named;
mod outside;
pub(super) mod quoted;
pub(super) mod unread;

use mapped::Mapped;
use merge::ENTRIES;
use merge::around;
use merge::beside;
use merge::defaulted;
use merge::framed;
use merge::unstated;
use merge::whole;

/// The path of the place of care of a composition.
const FACILITY: &str = "/context/health_care_facility";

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
    /// Whether its place of care only fills in one the record does not state.
    pub(super) place_filled: bool,
    /// The lines that quoted the standing version and were taken out of its notes.
    pub(super) quoted: &'a BTreeSet<String>,
    /// Whether what stands may be no resource of the mapping ([`Update::withheld`]).
    pub(super) withheld: bool,
}

/// An entry that is only a part of an entry of a standing composition, such as
/// an analyte or a specimen of a laboratory result.
///
/// The resource of a part does not say what the template asks for around it,
/// such as the name of the test. The composition that stands does.
#[derive(Debug)]
pub(super) struct Part {
    /// The composition.
    standing: CanonicalComposition,
    /// The part of it.
    entry: Entry,
}

impl Part {
    /// Returns `entry` of `standing`, or nothing when it is an entry of its own
    /// or the composition itself.
    pub(super) fn of(standing: CanonicalComposition, entry: Entry) -> Option<Self> {
        part(&entry, &standing).then_some(Self { standing, entry })
    }

    /// Returns the standing composition with the part of `built` in the place of
    /// this one and no other entry of `program`, or nothing when `built` has
    /// none.
    ///
    /// # Errors
    ///
    /// Returns the [`EngineError`] of a template that cannot answer for the
    /// entries of `built`.
    pub(super) fn holding(
        &self,
        program: &Loaded,
        built: &CanonicalComposition,
    ) -> Result<Option<CanonicalComposition>, EngineError> {
        let entry = engine::entry::entry_of(program.program(), program.index(), built).map_err(
            |error| match error {
                EntryError::Engine(source) => source,
                EntryError::Place(source) => EngineError::Build {
                    source: Box::new(source),
                },
            },
        )?;
        Ok(entry
            .and_then(|entry| entry.item(built).cloned())
            .and_then(|item| self.entry.replaced(&self.standing, item))
            .map(|composition| self.entry.isolate(&composition)))
    }
}

/// What an update of one entry commits, and what is said of it.
pub(super) struct Replaced {
    /// The composition, without its `uid`.
    pub(super) composition: CanonicalComposition,
    /// What is said of what the record held beside the resource.
    told: Vec<Warning>,
    /// The path of each element of the resource that stands though no row writes it.
    stands: BTreeSet<String>,
}

impl Replaced {
    /// Returns `losses`, those of the run that mapped the resource, without those of an element
    /// that stands all the same, and with what is said of the record.
    pub(super) fn beside(&self, losses: &[Warning]) -> Vec<Warning> {
        let stands = |warning: &&Warning| {
            let path = warning.location().fhir().unwrap_or_default();
            self.stands.iter().any(|element| {
                path.strip_prefix(element.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
            })
        };
        let lost = losses.iter().filter(|warning| !stands(warning));
        lost.chain(&self.told).cloned().collect()
    }
}

/// How the next version of a composition came about.
#[derive(Debug, Clone, PartialEq)]
enum Next {
    /// It is the composition the resource maps to, with what the resource does not
    /// say of the standing one, which held nothing else.
    Whole(CanonicalComposition),
    /// It is the standing composition with the one entry replaced, which other
    /// content shares.
    Shared(CanonicalComposition),
}

impl Next {
    /// Returns the composition.
    fn into_composition(self) -> CanonicalComposition {
        match self {
            Self::Whole(composition) | Self::Shared(composition) => composition,
        }
    }
}

/// Whether `standing` holds nothing but the entry `target`, so an update of its
/// resource by `program` replaces the whole of it.
///
/// # Errors
///
/// Returns a `500` when the entries of `standing` cannot be named.
pub(super) fn alone(
    program: &Loaded,
    standing: &CanonicalComposition,
    target: &Entry,
) -> Result<bool, Refused> {
    let entries = engine::entry::entries_of(program.program(), program.index(), standing)?;
    let mapped = Mapped::of(program.program());
    Ok(entries.len() <= 1
        && !part(target, standing)
        && beside(&mapped, standing, target).is_empty())
}

/// Returns whether a read by `program` gives who is responsible for a node of an archetype.
pub(super) fn shows_observers(program: &Loaded) -> impl Fn(&str) -> bool + use<> {
    let mapped = Mapped::of(program.program());
    move |id| mapped.shows_the_handler_of(id)
}

/// Returns the version of `standing` in which the entry `target` is the one of
/// `sent`, for the bridge named `system_id`.
///
/// `unsaid` is the path of each value of the composition `sent` maps to that
/// nobody sent.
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
    (mapped, unsaid): (&Mapped, &BTreeSet<String>),
) -> Result<Next, Refused> {
    if alone(program, standing, target)? {
        return Ok(Next::Whole(whole(mapped, standing, sent.built, unsaid)));
    }
    if target.identity_path() == ROOT_PATH {
        let content = around(mapped, standing, sent.built).ok_or_else(|| {
            Refused::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::error(IssueType::NotSupported).diagnosing(format!(
                    "a section of the composition holds {} beside what this {} says, and replacing it would take that out of the record, so nothing is changed",
                    beside(mapped, standing, target).join(", "),
                    program.program().resource().as_str()
                )),
            )
        })?;
        return Ok(Next::Shared(framed(
            mapped,
            (standing, wrote(system_id, standing)),
            (sent.built, unsaid),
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
                target.path()
            )),
        )
    })?;
    Ok(Next::Shared(replaced))
}

/// Returns the entry of `standing` that `revision` names.
///
/// # Errors
///
/// Returns a `404` when `standing` no longer holds it, or when it is about somebody else than
/// the patient or is no resource of the mapping, unless it is `withheld`.
fn target_of(
    program: &Loaded,
    standing: &CanonicalComposition,
    revision: &Revision<'_>,
    withheld: bool,
) -> Result<Entry, Refused> {
    let path = revision.entry_path;
    let target = engine::entry::entry_named(program.program(), program.index(), standing, path)?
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
    if !target.is_admitted() && !withheld {
        return Err(unadmitted(&target, standing, revision));
    }
    Ok(target)
}

/// Returns the refusal of an update of `target`, an entry of the version `standing` of
/// `revision` that the program does not map: a result of a report names where it is read.
fn unadmitted(target: &Entry, standing: &CanonicalComposition, revision: &Revision<'_>) -> Refused {
    if target.standing().is_none() {
        return not_admitted("the resource to update");
    }
    let report = String::from("the DiagnosticReport of the same composition");
    let place = match engine::entry::unnamed_in(standing, "") {
        Some(unnamed) => Place::Unread {
            report,
            composition: revision.preceding.value().to_owned(),
            unnamed,
        },
        None => Place::Report(report),
    };
    of_another_result("the resource to update", &place)
}

impl Ingest<'_> {
    /// Returns the composition an update of one entry commits: the standing one
    /// of `revision` with that entry replaced by the one of `sent`, and what is said of each
    /// quote of the record that it replaces ([`quoted`]) and of each element no read shows
    /// ([`unread`]).
    ///
    /// The standing `uid` names the version the update follows, so the new
    /// composition leaves it out, as a built one carries none (no specification
    /// governs this: our own design). An order keeps the `uid` it has there
    /// ([`identified`]), from before the two are compared.
    ///
    /// # Errors
    ///
    /// Returns a `404` when the standing version no longer holds the entry, or
    /// when it is about somebody else than the patient ([`about_another`]) or is
    /// no resource of the mapping ([`not_admitted`]); a `422` when the entry
    /// answers as more than one resource ([`super::several::refuse`]) or can hold
    /// another report than the one sent ([`super::several::refuse_left_out`]); the
    /// refusal of [`next`]; those of [`unread::kept`] and [`stays_itself`]; a `422` naming each element the resource would
    /// change outside its entry, where other content shares it; and one naming
    /// each it leaves out that the record states and that cannot be removed here
    /// ([`unstated`]).
    pub(super) async fn replaced(
        &self,
        program: &Loaded,
        revision: &Revision<'_>,
        sent: Sent<'_>,
    ) -> Result<Replaced, Refused> {
        let standing = canonical_of(revision.standing, sent.built)?;
        let standing = implied(&standing).into_owned();
        let target = target_of(program, &standing, revision, sent.withheld)?;
        super::several::refuse(program, &target, &standing)?;
        super::several::refuse_left_out(
            program,
            (&standing, &target, revision.preceding),
            sent.built,
        )?;
        let view = target.isolate(&standing);
        let shown = self.shown(program, &view).await?;
        let read = shown.as_ref().map(Outcome::value);
        let kept = quoted::with_quoted(program, (&standing, &target), read, sent)?;
        let (kept, replaced) = kept.unzip();
        let sent = Sent {
            built: kept.as_ref().unwrap_or(sent.built),
            ..sent
        };
        let mapped = Mapped::of(program.program());
        let whole = match &shown {
            Some(shown) => {
                let compared = (&view, sent.built);
                let back = self.shown_after(program, shown, compared).await?;
                let read = (&view, shown, back.as_ref());
                unread::kept(program, &mapped, (&standing, &target), read, sent)?
            }
            None => None,
        };
        let mut told = replaced.unwrap_or_default();
        let is_another = whole.as_ref().is_some_and(|whole| whole.is_another);
        let left_out = (sent, is_another);
        told.extend(named::left_out(
            program,
            (&standing, &target),
            read,
            left_out,
        ));
        let (whole, stands) = whole.map_or_default(|whole| {
            told.extend(whole.told);
            (Some(whole.built), whole.stands)
        });
        let built = whole.as_ref().unwrap_or(sent.built);
        if shown.is_none() {
            told.push(unread::unreadable());
        }
        let named = identified(program, built, target.item(&standing))?;
        let sent = Sent {
            built: named.as_ref().unwrap_or(built),
            ..sent
        };
        let unsaid = self.unsaid(&mapped, &standing, (sent.built, sent.place_filled));
        let next = next(
            program,
            &self.settings.system_id,
            (&standing, &target),
            sent,
            (&mapped, &unsaid),
        )?;
        let left_out = unstated(&mapped, &standing, &unsaid);
        match &next {
            Next::Whole(_) => {
                if !left_out.is_empty() {
                    return Err(refused(left_out, REQUIRED));
                }
            }
            Next::Shared(composition) => {
                let mut changed = self
                    .outside_changed(program, (&standing, composition), &target, sent)
                    .await?;
                changed.extend(left_out);
                if !changed.is_empty() {
                    let why = shared(&target, revision.preceding);
                    return Err(refused(changed, &why));
                }
            }
        }
        let next = next.into_composition();
        if target.is_identified() {
            stays_itself(program, &next, revision.entry_path)?;
        }
        logged(revision, &told);
        Ok(Replaced {
            composition: as_the_record_stands(without_uid(&next), &standing),
            told,
            stands,
        })
    }

    /// Returns what an update of the entry `target` of `standing` by `sent`
    /// would commit, or nothing when it would change what the whole composition
    /// shares or leaves out what that states and cannot be removed here. A create sent
    /// again changes nothing, so it is held against this. An order is held under
    /// the `uid` it has in `standing` ([`identified`]).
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
        let standing = &*implied(standing);
        let mapped = Mapped::of(program.program());
        let named = identified(program, sent.built, target.item(standing))?;
        let sent = Sent {
            built: named.as_ref().unwrap_or(sent.built),
            ..sent
        };
        let unsaid = self.unsaid(&mapped, standing, (sent.built, sent.place_filled));
        if !unstated(&mapped, standing, &unsaid).is_empty() {
            return Ok(None);
        }
        let next = next(
            program,
            &self.settings.system_id,
            (standing, target),
            sent,
            (&mapped, &unsaid),
        )?;
        if let Next::Shared(composition) = &next
            && !self
                .outside_changed(program, (standing, composition), target, sent)
                .await?
                .is_empty()
        {
            return Ok(None);
        }
        strict_read(&explicit(&next.into_composition())).map(Some)
    }

    /// Returns the path of each value of `built` that nobody sent, and that of
    /// the place of care when a request left it out.
    ///
    /// The author this request comes from is no word of the resource, so where a
    /// row of `mapped` writes the author, it is not sent. Where none does, an
    /// HL7 v2 message can state the author itself, which is then none of the values
    /// filled in. Who sends a write over FHIR, and who a message names for another
    /// reason, such as who ordered a test, take the place only of the bridge itself
    /// ([`unauthored`]), and the commit audit names who sent it. A message that changes a
    /// result is another matter ([`super::authored`]). The place of care is the one an HL7 v2 message names;
    /// who registers a write over FHIR is no place of care. Nor is
    /// the sender of a message, so where `place_filled` says that nothing else named
    /// one, the place the record states stays.
    fn unsaid(
        &self,
        mapped: &Mapped,
        standing: &CanonicalComposition,
        (built, place_filled): (&CanonicalComposition, bool),
    ) -> BTreeSet<String> {
        let mut unsaid = defaulted(built);
        if !names_bridge(built) && unauthored(standing) && !mapped.writes(COMPOSER) {
            unsaid.remove(COMPOSER);
        }
        if place_filled {
            unsaid.insert(String::from(FACILITY));
        } else if !self.registered {
            unsaid.remove(FACILITY);
        } else if built.value().pointer(FACILITY).is_none() {
            unsaid.insert(String::from(FACILITY));
        }
        unsaid
    }
}

/// Logs what of `told` the next version of the composition `revision` names does not hold any
/// more, by name and place and never by value.
fn logged(revision: &Revision<'_>, told: &[Warning]) {
    let gone = no_longer_held(told);
    if !gone.is_empty() {
        tracing::warn!(
            version = revision.preceding.value(),
            gone = gone.join(", "),
            "an update replaced this version, which holds more than the one after it"
        );
    }
}

/// Returns the name of each value in `told` that is no longer in the record, with the element of
/// the resource it belonged to.
fn no_longer_held(told: &[Warning]) -> Vec<String> {
    let names = told.iter().filter_map(|warning| {
        let about = warning.loss().no_longer_held()?;
        let at = warning.location().fhir();
        Some(at.map_or_else(|| about.to_owned(), |at| format!("{about} ({at})")))
    });
    names.collect()
}

/// Refuses an update that makes the analyte or the specimen named `path` another
/// one in `next`, the composition it would commit.
///
/// Its id is made of what identifies it, and of all it holds where the report
/// has another one identified alike. The id would then name nothing any more, and
/// a client that kept it must never read another result under it (no
/// specification governs this: our own design).
fn stays_itself(program: &Loaded, next: &CanonicalComposition, path: &str) -> Result<(), Refused> {
    let held = engine::entry::entry_named(program.program(), program.index(), next, path)?;
    if held.is_some() {
        return Ok(());
    }
    Err(Refused::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(IssueType::NotSupported).diagnosing(
            "the update changes what the id of the resource is made of: the code or the specimen of a result, the identifier or the type of a specimen, or anything at all of one that the report holds several of. The id would no longer name it, so nothing is changed; send the whole report with the change",
        ),
    ))
}

/// Why an update cannot change or leave out an element other content shares.
const SHARED: &str = "belongs to the whole composition, and other content of it shares that, so an update of this resource alone cannot change it or take it away; send the value as the server gives it, or change it in the application that wrote the record";

/// Returns why an update of `target` cannot change or leave out an element other
/// content of the composition `version` shares.
///
/// A report whose groups of results the record does not tell apart is read by nobody,
/// so the server gives no value to send again.
fn shared(target: &Entry, version: &ObjectVersionId) -> Cow<'static, str> {
    if target.unnamed_events().is_none() {
        return Cow::Borrowed(SHARED);
    }
    Cow::Owned(format!(
        "is not as the record has it, and other content of the composition shares it, so nothing is changed. The record does not say which of its groups of results is this report, and the report cannot be made readable this way: read it in the CDR, in the composition {}, or have the application that wrote it change the record",
        version.value()
    ))
}

/// Why an update cannot leave out an element its composition states.
const REQUIRED: &str = "is stated in the record and cannot be removed here, so nothing is changed; send the value as the server gives it, or another one";

/// Returns the refusal of the update of `revision` that names each element it
/// leaves out and its template requires, from the `error` of a run that could not
/// build a composition without them. Nothing when the run was refused for
/// another reason, or for a value the record does not state either.
pub(super) fn left_out(
    program: &Loaded,
    revision: &Revision<'_>,
    error: &EngineError,
) -> Option<Refused> {
    let EngineError::Build { source } = error else {
        return None;
    };
    let PathError::InvalidComposition { missing, .. } = source.as_ref() else {
        return None;
    };
    let index = program.index();
    let standing = canonical_as(revision.standing, index.template_id(), index.generation()).ok()?;
    let path = revision.entry_path;
    let target = engine::entry::entry_named(program.program(), index, &standing, path).ok()??;
    let mapped = Mapped::of(program.program());
    let elements: BTreeSet<String> = missing
        .iter()
        .filter(|path| {
            // NOTE: no specification governs this: our own design; a path that names no one place
            // of the record shows nothing it states, so the engine's own refusal stands.
            index
                .node(&AqlPath::new(path.as_str()))
                .and_then(|node| index.holds(&standing, node, &[]))
                .unwrap_or(false)
        })
        .filter_map(|path| mapped.element(path))
        .collect();
    if elements.is_empty() {
        return None;
    }
    let own = alone(program, &standing, &target).ok()?;
    let why = if own {
        Cow::Borrowed(REQUIRED)
    } else {
        shared(&target, revision.preceding)
    };
    Some(refused(elements, &why))
}

/// Returns the refusal of an update for each element of `elements`, for the
/// reason `why`.
fn refused(elements: impl IntoIterator<Item = String>, why: &str) -> Refused {
    let elements: BTreeSet<String> = elements.into_iter().collect();
    let issues = elements
        .into_iter()
        .map(|path| {
            Issue::error(IssueType::NotSupported)
                .diagnosing(format!("`{path}` {why}"))
                .at(path)
        })
        .collect();
    Refused::of(StatusCode::UNPROCESSABLE_ENTITY, issues)
}

/// Whether `target` is only a part of an entry of `standing`, such as an analyte
/// or a specimen of a laboratory result.
fn part(target: &Entry, standing: &CanonicalComposition) -> bool {
    target.identity_path() != ROOT_PATH
        && !target.item(standing).is_some_and(|item| {
            item.get("_type")
                .and_then(|class| class.as_str())
                .is_some_and(|class| ENTRIES.contains(&class))
        })
}

/// Whether nobody stated the author of `composition`: the bridge filled it in
/// and named itself.
// NOTE: no specification governs this: our own design; a caller, who ordered a test and the
// system that sent a result are filled in too, and each stays until somebody states an author, so
// the name counts too.
fn unauthored(composition: &CanonicalComposition) -> bool {
    names_bridge(composition) && defaulted(composition).contains(COMPOSER)
}

/// Whether the composer of `composition` is the bridge itself, as when nobody is
/// known.
fn names_bridge(composition: &CanonicalComposition) -> bool {
    let name = composition.value().pointer("/composer/name");
    name.and_then(|name| name.as_str()) == Some(engine::COMPOSER)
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

/// Returns `composition` without its `uid`.
fn without_uid(composition: &CanonicalComposition) -> CanonicalComposition {
    let mut value = composition.value().clone();
    if let Some(members) = value.as_object_mut() {
        members.remove("uid");
    }
    CanonicalComposition::new(value, composition.template_id(), composition.generation())
}

#[cfg(test)]
mod tests {
    use fhirconnect::engine::outcome::{Location, Loss, Warning};

    use super::no_longer_held;

    #[test]
    fn the_log_names_what_went_by_its_place() {
        let about = String::from("number of the order");
        let at = || Location::default().with_fhir("MedicationStatement.basedOn");
        let went = [
            Loss::LeftOut {
                about: about.clone(),
            },
            Loss::LeftBehind {
                about: about.clone(),
            },
            Loss::Unseen {
                about: about.clone(),
            },
        ];
        for loss in went {
            assert_eq!(
                vec!["number of the order (MedicationStatement.basedOn)"],
                no_longer_held(&[Warning::new(loss, at())])
            );
        }
        let stays = Warning::new(Loss::StillHeld { about }, at());
        assert!(no_longer_held(&[stays]).is_empty(), "it is still there");
    }
}
