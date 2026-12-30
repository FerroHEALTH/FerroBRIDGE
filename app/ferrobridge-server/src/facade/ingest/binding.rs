// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The engine run over one resource, the strict re-read of what it built,
//! and the identity record of one committed composition.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]

use std::borrow::Cow;
use std::collections::BTreeSet;

use fhirconnect::engine::arrival::{Arrival, Reached};
use fhirconnect::engine::kept::Missing;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::library::request::Standing;
use fhirconnect::engine::linked::LinkedCompositions;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::subject::SubjectIdentifier;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::occurrence::split_into;
use fhirconnect::operations::alone::at_the_time_of_its_results;
use fhirconnect::resolve::versions::{is_later, reads};
use http::StatusCode;
use ihe_iti::pixm::identifier::SourceIdentifier;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::template::Generation;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::cdr::Returned;
use crate::cdr::ids::EhrId;
use crate::facade::commit;
use crate::facade::engine;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::request::Inbound;
use crate::facade::status;
use crate::identity::ExternalResourceId;
use crate::identity::FhirResourceId;
use crate::identity::derive;
use crate::identity::derive::EntryKey;
use crate::identity::record::CompositionBinding;
use crate::identity::record::Identifier;
use crate::identity::record::SourceVersion;
use crate::identity::store::EntryWrite;
use crate::terminology::Direction;
use ferrohealth_server::run::chain;

use super::Delivery;
use super::Ingest;
use super::Mapped;
use super::Placed;
use super::Provenance;
use super::Refused;
use super::Update;
use super::Written;
use super::order::just_written;
use super::refusal;
use super::refusal::engine_refusal;
use super::refusal::store_refusal;
use super::replace::Part;
use super::several::Several;

/// The resource whose results share one entry of the record.
const REPORT: &str = "DiagnosticReport";

/// Why the composition the CDR returned cannot stand as the stored one.
#[derive(Debug, thiserror::Error)]
pub(super) enum RepresentationError {
    /// The returned composition does not read back as canonical JSON.
    #[error("the composition the CDR returned does not read back as canonical JSON")]
    Unreadable {
        /// What the JSON reader reported.
        #[source]
        source: serde_json::Error,
    },
}

/// Returns the consumed-source key of one resource: its `resourceType`, `id`
/// and `meta.versionId`, or nothing when it has no `id`.
pub(super) fn resource_source(inbound: &Inbound) -> Option<SourceVersion> {
    inbound.id().map(|external| {
        SourceVersion::new(
            inbound.resource_type(),
            external.clone(),
            inbound.version_id().map(str::to_owned),
        )
    })
}

/// Returns every `Resource.identifier` of `inbound` that carries a `value`,
/// in document order.
///
/// An `identifier` search matches on the value
/// (<https://hl7.org/fhir/R4/search.html#token>), so an `Identifier` with no
/// `value` can answer no search and has nothing to record.
fn identifiers_of(inbound: &Inbound) -> Vec<Identifier> {
    crate::identity::subject::identifiers_of(inbound.document())
        .into_iter()
        .map(|(system, value)| Identifier::new(system, value))
        .collect()
}

/// Re-reads a built composition through the strict RM reader.
///
/// The built composition is re-read before it is sent, so a bad document never
/// reaches the CDR. It already carries the `FEEDER_AUDIT` the engine wrote
/// ([`engine::inbound_from`]), so the CDR stores where the content came from.
pub(super) fn strict_read(composition: &CanonicalComposition) -> Result<Composition, Refused> {
    let text = serde_json::to_string(composition.value()).map_err(|error| {
        Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the built composition could not be written: {error}"
            )),
        )
    })?;
    openehr_its::json::from_canonical_json::<Composition>(&text).map_err(|error| {
        Refused::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            Issue::error(IssueType::Processing).diagnosing(format!(
                "the built composition is no valid openEHR COMPOSITION: {error}"
            )),
        )
    })
}

/// Where a composition names the archetype of its root and its template.
const ROOT_ID: &str = "/archetype_node_id";
const ROOT_ARCHETYPE: &str = "/archetype_details/archetype_id/value";
const TEMPLATE_ID: &str = "/archetype_details/template_id/value";

/// Returns the template that the body of `composition` names, which can be an earlier version
/// of the one its program is over ([`as_the_record_stands`]).
pub(super) fn stated_template(composition: &CanonicalComposition) -> &str {
    let stated = composition.value().pointer(TEMPLATE_ID);
    let stated = stated.and_then(serde_json::Value::as_str);
    stated.unwrap_or_else(|| composition.template_id())
}

/// Returns `next`, which follows the version `standing`, under a template that can follow it.
///
/// The root of a composition over an ADL 2 template is named by the template with its version,
/// and every version of one composition has the same root id (openEHR RM EHR,
/// `VERSIONED_COMPOSITION.Archetype_node_id_valid`), so it stays under the version it was stored
/// with. One over an OPT 1.4 template names an archetype there and moves to the present one.
pub(super) fn as_the_record_stands(
    next: CanonicalComposition,
    standing: &CanonicalComposition,
) -> CanonicalComposition {
    let held = |place: &str| standing.value().pointer(place);
    let stays = held(ROOT_ID).is_some() && held(ROOT_ID) == held(TEMPLATE_ID);
    let (template_id, generation) = (next.template_id().to_owned(), next.generation());
    let mut value = next.into_value();
    if stays {
        for place in [ROOT_ID, ROOT_ARCHETYPE, TEMPLATE_ID] {
            if let (Some(named), Some(held)) = (value.pointer_mut(place), held(place)) {
                *named = held.clone();
            }
        }
    } else if let Some(named) = value.pointer_mut(TEMPLATE_ID) {
        *named = serde_json::Value::String(template_id.clone());
    }
    CanonicalComposition::new(value, template_id, generation)
}

/// Returns the composition the CDR stored, or the built one.
///
/// The CDR is the authority on what it stored, so its representation wins when
/// `Prefer: return=representation` produced one, and the built composition
/// stands only when the CDR returned none.
///
/// # Errors
///
/// Returns a [`Refused`] carrying [`RepresentationError::Unreadable`] when the
/// returned composition does not read back. It answers the status table's
/// [`status::INTERNAL`] row, as an undecodable CDR body does through
/// [`status::of_client_error`].
pub(super) fn representation(
    returned: Returned<Composition>,
    built: &CanonicalComposition,
) -> Result<CanonicalComposition, Refused> {
    match returned {
        Returned::Representation(stored) => canonical_of(stored.as_ref(), built),
        Returned::Minimal | Returned::Identifier(_) => Ok(built.clone()),
    }
}

/// Refuses an update of `stored`, which stands under a later version of the template `mapped`.
///
/// A mapping over the earlier version knows nothing of what the later one added, so its next
/// version would lose that (openEHR AM Identification §4.4.3).
///
/// # Errors
///
/// The refusal of a record that a newer release stored, naming both templates.
pub(super) fn refuse_newer(stored: &Composition, mapped: &str) -> Result<(), Refused> {
    let details = stored.archetype_details.as_ref();
    match details.and_then(|details| details.template_id.as_ref()) {
        Some(held) if is_later(&held.value, mapped) => {
            Err(refusal::of_a_later_version(&held.value, mapped))
        }
        _ => Ok(()),
    }
}

/// Returns the canonical form of a composition the CDR served, under the
/// template and generation of `like`.
///
/// # Errors
///
/// Returns a [`Refused`] carrying [`RepresentationError::Unreadable`] when the
/// composition does not read back, on the status table's [`status::INTERNAL`]
/// row.
pub(super) fn canonical_of(
    stored: &Composition,
    like: &CanonicalComposition,
) -> Result<CanonicalComposition, Refused> {
    canonical_as(stored, like.template_id(), like.generation())
}

/// Returns the canonical form of a composition the CDR served, under
/// `template_id` and `generation`, whichever version of that template it names.
///
/// # Errors
///
/// The refusal of [`canonical_of`], and [`refusal::of_another_template`] for a record that a
/// mapping over `template_id` does not read ([`reads`]).
pub(crate) fn canonical_as(
    stored: &Composition,
    template_id: &str,
    generation: Generation,
) -> Result<CanonicalComposition, Refused> {
    let details = stored.archetype_details.as_ref();
    let held = details.and_then(|details| details.template_id.as_ref());
    if let Some(held) = held.filter(|held| !reads(template_id, &held.value)) {
        return Err(refusal::of_another_template(&held.value, template_id));
    }
    let value = openehr_its::json::to_canonical_json(stored)
        .parse::<serde_json::Value>()
        .map_err(|source| {
            let error = RepresentationError::Unreadable { source };
            Refused::of_answer(&status::Answer::new(status::INTERNAL, chain(&error)))
        })?;
    Ok(CanonicalComposition::new(value, template_id, generation))
}

/// Returns `seams` answering linked compositions through `linked`, when the
/// run is handed one.
fn linking<'s>(seams: Seams<'s>, linked: Option<&'s dyn LinkedCompositions>) -> Seams<'s> {
    match linked {
        Some(linked) => seams.with_linked(linked),
        None => seams,
    }
}

/// What one engine run answers.
#[derive(Debug)]
pub(super) struct Engined {
    /// The composition the run built.
    pub(super) composition: CanonicalComposition,
    /// The instant every defaulted time was taken from.
    pub(super) instant: String,
    /// The literal references whose resources a `slotContext` consumed.
    pub(super) consumed: Vec<String>,
    /// The identifiers the run offered as the subject of the EHR
    /// (`fhirconnect::engine::subject`).
    pub(super) subject: Vec<SubjectIdentifier>,
    /// The losses the run declared, in the order it took them
    /// (`fhirconnect::engine::outcome::Outcome::warnings`).
    pub(super) losses: Vec<Warning>,
    /// The elements of the source that the composition holds
    /// (`fhirconnect::engine::outcome::Outcome::arrived`).
    pub(super) arrived: Vec<Arrival>,
    /// Where each resource the source refers to stands in the composition
    /// (`fhirconnect::engine::outcome::Outcome::reached`).
    pub(super) reached: Vec<Reached>,
    /// The elements of the source that do not come back from the composition
    /// ([`super::meaning`]); none for a message.
    pub(super) missing: Vec<Missing>,
    /// What the composition leaves out of each resource a `slotContext`
    /// consumed, by the literal reference to it; none for a message.
    pub(super) through: Vec<(String, Vec<Missing>)>,
}

impl Ingest<'_> {
    /// Runs the engine over one inbound resource, and returns what it built,
    /// the identifiers it offers as the subject of the EHR and the losses it
    /// declared among them.
    pub(super) async fn build_offering(
        &self,
        program: &Loaded,
        inbound: &Inbound,
        provenance: &Provenance,
    ) -> Result<Engined, Refused> {
        let engined = self
            .run_linking(program, inbound, provenance, (None, None, &just_written()))
            .await
            .map_err(|error| engine_refusal(&error))?;
        super::meaning::kept(&engined.missing, false)?;
        Ok(engined)
    }

    /// Runs the engine over one inbound resource, and returns the composition
    /// with the instant it defaulted every clock-derived time from.
    ///
    /// Every `conceptmap` code is translated with `reverse=true` before the
    /// composition is built ([`crate::terminology::Translator::run`]).
    pub(super) async fn run(
        &self,
        program: &Loaded,
        inbound: &Inbound,
        provenance: &Provenance,
    ) -> Result<(CanonicalComposition, String), EngineError> {
        self.run_linking(program, inbound, provenance, (None, None, &just_written()))
            .await
            .map(|engined| (engined.composition, engined.instant))
    }

    /// Returns the origin a run of `inbound` records in its `FEEDER_AUDIT`: the
    /// bridge, the source item `provenance` names, and what the face named
    /// apart from it.
    fn origin(&self, provenance: &Provenance, inbound: &Inbound) -> engine::Recorded {
        let own = inbound.attribution();
        let recorded = engine::origin_of(
            self.settings,
            provenance.source_for(inbound.document()),
            own.and_then(|own| own.originating.as_deref())
                .or(self.originating.as_deref()),
        );
        let mut origin = recorded.origin.with_feeder_items(self.feeder_items.clone());
        if let Some(items) = self.originating_items.as_ref() {
            origin = origin.with_originating_items(items.clone());
        }
        if let Some(provider) = own.and_then(|own| own.provider.as_ref()) {
            origin = origin.with_provider(provider.clone());
        }
        if let Some(content) = inbound.original_content() {
            origin = origin.with_original_content(content.clone());
        }
        engine::Recorded {
            origin,
            facility: own
                .and_then(|own| own.facility.as_ref())
                .or(self.facility.as_ref())
                .cloned(),
            composer: own
                .and_then(|own| own.composer.as_ref())
                .or(self.composer.as_ref())
                .cloned(),
            part: false,
        }
    }

    /// Returns the document of `inbound` as the run maps it, and each time it states that the
    /// record does not hold ([`at_the_time_of_its_results`]).
    ///
    /// Each result of a message brings its own time (OBX-14), and the message is split by it.
    fn timed<'i>(
        &self,
        program: &Loaded,
        inbound: &'i Inbound,
        provenance: &Provenance,
    ) -> Result<(Cow<'i, fhir_types::codec::Value>, Vec<Warning>), EngineError> {
        let document = inbound.document();
        let timed = match *provenance {
            Provenance::Message { .. } => None,
            Provenance::EachResource => {
                at_the_time_of_its_results(program.program(), document, self.references)?
            }
        };
        Ok(timed.map_or_else(
            || (Cow::Borrowed(document), Vec::new()),
            |(document, told)| (Cow::Owned(document), told),
        ))
    }

    /// Runs the engine as [`Ingest::run`] does, and also returns the literal
    /// references whose resources a `slotContext` consumed
    /// (`fhirconnect::engine::outcome::Outcome::consumed`), answering each
    /// linked composition through `linked`; with none, a `link` that names a
    /// resource refuses.
    ///
    /// An update of a `part` of a composition maps that part alone, and what
    /// comes back of the resource is read where the part takes its place. That is
    /// judged by `order`, what became of the order the resource writes.
    pub(super) async fn run_linking(
        &self,
        program: &Loaded,
        inbound: &Inbound,
        provenance: &Provenance,
        (linked, part, order): (Option<&dyn LinkedCompositions>, Option<&Part>, &Standing),
    ) -> Result<Engined, EngineError> {
        // NOTE: no specification governs this: our own design, one instant serves
        // every defaulted time of one ingest, so each resource reads the clock once.
        let now = jiff::Timestamp::now().to_string();
        let (document, untimely) = self.timed(program, inbound, provenance)?;
        let document = document.as_ref();
        let built = self
            .translator
            .run(Direction::ToOpenehr, |terminology| {
                engine::inbound_from(
                    program.program(),
                    program.index(),
                    document,
                    &now,
                    self.settings,
                    engine::Recorded {
                        part: part.is_some(),
                        ..self.origin(provenance, inbound)
                    },
                    &linking(
                        Seams::default()
                            .with_functions(&Library)
                            .with_terminology(terminology)
                            .with_references(self.references)
                            .with_demographics(self.demographics),
                        linked,
                    ),
                )
            })
            .await;
        if let Some(traffic) = self.traffic {
            traffic.record_run(program.program().context().as_str(), built.is_ok());
        }
        if let (Err(error), Some(queue)) = (&built, self.failures) {
            refusal::queued(queue, program, inbound, error).await;
        }
        let built = built.inspect_err(|_| {
            if let Some(usage) = self.usage {
                crate::usage_report::record_mapping_failure(usage);
            }
        })?;
        let built = match *provenance {
            // A message names who observed each result beside its resources ([`super::nodes::stamp`]).
            Provenance::Message { .. } => built,
            Provenance::EachResource => {
                super::observers::stated(program, (document, self.references), built)
            }
        };
        // The results of a message have a check of their own, so what is missing of it only judges
        // its one-way rows.
        let (missing, through, unstored) = if matches!(*provenance, Provenance::Message { .. }) {
            let unstored = fhirconnect::engine::kept::missing(
                program.program(),
                (document, self.references),
                (built.arrived(), built.displaced()),
            );
            (Vec::new(), Vec::new(), Some(unstored))
        } else {
            let placed = match part {
                Some(part) => part.holding(program, built.value())?,
                None => None,
            };
            let mut consumed = self.consumed_by(program, &built);
            consumed.extend(self.entered_by(program, &built));
            let (missing, through) = super::meaning::not_kept(
                (self.translator, self.demographics),
                program,
                (document, self.references, &consumed),
                &built,
                placed.as_ref().unwrap_or_else(|| built.value()),
                order,
            )
            .await?;
            (missing, through, None)
        };
        let mut consumed = built.consumed().to_vec();
        let entered = through.iter().map(|(literal, _)| literal);
        consumed.extend(
            entered
                .filter(|literal| !built.consumed().contains(literal))
                .cloned(),
        );
        let subject = built.subject().to_vec();
        let arrived = built.arrived().to_vec();
        let reached = built.reached().to_vec();
        let mut losses = super::meaning::losses(
            (document, self.references),
            &built,
            (&missing, unstored.as_deref()),
        );
        losses.extend(untimely);
        Ok(Engined {
            composition: built.into_value(),
            instant: now,
            consumed,
            subject,
            losses,
            arrived,
            reached,
            missing,
            through,
        })
    }

    /// Returns each resource a `slotContext` of `program` consumed on the way to
    /// `built`, with the literal reference to it.
    fn consumed_by(
        &self,
        program: &Loaded,
        built: &fhirconnect::engine::outcome::Outcome<CanonicalComposition>,
    ) -> Vec<(String, fhir_types::codec::Value)> {
        let types = fhirconnect::engine::kept::entered::entered(program.program());
        let fetch = |literal: &String| {
            // NOTE: no specification governs this: our own design; the run read each of these from
            // the same source, so one it does not answer now is of another of the `types`.
            types
                .iter()
                .find_map(|kind| self.references.fetch(literal, kind).ok().flatten())
        };
        let consumed = built.consumed().iter();
        consumed
            .filter_map(|literal| Some((literal.clone(), fetch(literal)?)))
            .collect()
    }

    /// Returns each resource that `built` holds with the one that refers to it, where no
    /// mapping stores a resource of that type on its own, with the literal reference to it: the
    /// `Device` of a `DeviceUseStatement`, or the `Medication` of a `MedicationStatement`.
    ///
    /// A `reference` mapping writes such a resource into the entry of the one that refers to it
    /// (FHIRconnect v1.0.0 `types-of-mappings/concept-type/concept-mappings.adoc`). A contained
    /// one is judged with the resource itself. A program that reads a report answers none: the
    /// results and the specimens of a report stay entries that no mapping takes on its own, since
    /// its results have a check of their own ([`fhirconnect::engine::kept::unfit`]) and a member of
    /// a panel cannot be held against what is read back. No specification says what becomes of the
    /// entry of a Bundle that holds one: our own design.
    fn entered_by(
        &self,
        program: &Loaded,
        built: &fhirconnect::engine::outcome::Outcome<CanonicalComposition>,
    ) -> Vec<(String, fhir_types::codec::Value)> {
        let mut types = fhirconnect::engine::kept::entered::entered(program.program());
        let own = program.program().resource();
        if own.as_str() == REPORT || types.iter().any(|kind| kind.as_str() == REPORT) {
            return Vec::new();
        }
        types.retain(|kind| !self.programs.supports(kind.as_str()));
        let arrived: BTreeSet<&str> = built
            .arrived()
            .iter()
            .filter_map(Arrival::reference)
            .filter(|literal| !literal.starts_with('#'))
            .filter(|literal| !built.consumed().iter().any(|taken| taken == literal))
            .collect();
        arrived
            .into_iter()
            .filter_map(|literal| {
                let found = types
                    .iter()
                    .find_map(|kind| self.references.fetch(literal, kind).ok().flatten())?;
                Some((literal.to_owned(), found))
            })
            .collect()
    }

    /// Returns the commit headers one composition write carries.
    pub(super) fn commit_context(
        &self,
        change: commit::Change,
        composition: &CanonicalComposition,
    ) -> Result<crate::cdr::commit::CommitContext, Refused> {
        commit::context(
            change,
            &self.settings.system_id,
            stated_template(composition),
        )
        .map_err(|error| {
            Refused::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception).diagnosing(chain(&error)),
            )
        })
    }

    /// Records the identity of a committed write that came in under `number`,
    /// and returns what stands.
    pub(super) async fn record(
        &self,
        program: &Loaded,
        (inbound, number): (&Inbound, Option<&SourceIdentifier>),
        ehr_id: &EhrId,
        version: &ObjectVersionId,
        composition: &CanonicalComposition,
    ) -> Result<Written, Refused> {
        let entry = only_entry(program, composition)?;
        self.written_entry(
            program,
            (inbound, number),
            (ehr_id, version),
            composition,
            &entry,
            None,
        )
        .await
    }

    /// Records the identity of a committed update of the entry `path` names,
    /// which came in under `number`, and returns what stands, with the entry
    /// the resource is.
    ///
    /// # Errors
    ///
    /// Returns a `500` [`Refused`] when the committed composition holds no
    /// entry at `path`, and an identity store that cannot be written.
    pub(super) async fn record_entry(
        &self,
        program: &Loaded,
        (inbound, number): (&Inbound, Option<&SourceIdentifier>),
        ehr_id: &EhrId,
        version: &ObjectVersionId,
        composition: &CanonicalComposition,
        path: &str,
    ) -> Result<Written, Refused> {
        let entry = engine::entry::entry_named(program.program(), program.index(), composition, path)?.ok_or_else(|| {
            Refused::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception).diagnosing(
                    "the committed composition holds no entry where the updated resource's entry was",
                ),
            )
        })?;
        self.written_entry(
            program,
            (inbound, number),
            (ehr_id, version),
            composition,
            &entry,
            Some(entry.clone()),
        )
        .await
    }

    /// Binds, indexes and consumes each mapped entry at the version `stored`
    /// pairs with it, in entry order.
    ///
    /// The identity is read from the composition the CDR stored at that
    /// version, so a retry that maps the resource again binds what the first
    /// delivery committed, never a fresh build that differs from it in its
    /// clock-filled times (no specification governs the identity: our own
    /// design).
    pub(super) async fn place(
        &self,
        mapped: &[Mapped],
        (sources, targets): (&[Option<SourceVersion>], &[Option<Update>]),
        ehr_id: &EhrId,
        stored: Vec<(ObjectVersionId, Composition)>,
    ) -> Result<Vec<Placed>, Refused> {
        let mut placed = Vec::with_capacity(stored.len());
        let keyed = sources.iter().zip(targets.iter().map(Option::as_ref));
        for ((entry, (version, held)), (source, target)) in mapped.iter().zip(stored).zip(keyed) {
            let composition = canonical_of(&held, &entry.built)?;
            let first = match target {
                Some(update) => updated_entry(&entry.program, &composition, update)?,
                None => only_entry(&entry.program, &composition)?,
            };
            let (id, _stood) = self
                .write_entry(
                    &entry.program,
                    (&entry.inbound, entry.number.as_ref()),
                    (ehr_id, &version),
                    &composition,
                    &first,
                    source.as_ref(),
                )
                .await?;
            placed.push(Placed {
                id,
                version,
                change: None,
                several: several(&entry.program, composition, first),
            });
        }
        Ok(placed)
    }

    /// Records the identity binding of one committed composition, and returns
    /// the resource id and the binding that stand.
    pub(crate) async fn bind(
        &self,
        program: &Loaded,
        resource_type: &str,
        ehr_id: &EhrId,
        version: &ObjectVersionId,
        composition: &CanonicalComposition,
    ) -> Result<(FhirResourceId, CompositionBinding), Refused> {
        let entry = only_entry(program, composition)?;
        self.bind_entry(EntrySite {
            program,
            resource_type,
            ehr_id,
            version,
            composition,
            entry: &entry,
        })
        .await
    }

    /// Returns the resource id and the binding of the entry at `site` as the
    /// map holds them, or as [`Ingest::bind_entry`] would record them,
    /// writing nothing.
    pub(crate) async fn entry_identity(
        &self,
        site: EntrySite<'_>,
    ) -> Result<(FhirResourceId, CompositionBinding), Refused> {
        let bound = Bound::of(site);
        // NOTE: no specification governs this: our own design; an entry the map does
        // not hold yet is not defective, it is recorded under exactly these values.
        let id = self
            .store
            .internal_of(site.resource_type, &bound.key)
            .await
            .map_err(|error| store_refusal(&error))?
            .unwrap_or(bound.derived);
        let binding = self
            .store
            .binding_of(site.resource_type, &id)
            .await
            .map_err(|error| store_refusal(&error))?
            .unwrap_or(bound.binding);
        Ok((id, binding))
    }

    /// Records the identity binding of the entry at `site`, and returns the
    /// resource id and the binding that stand.
    ///
    /// Each entry of the program's archetype is a resource of its own, keyed
    /// by the composition and [`engine::entry::Entry::identity_path`].
    pub(crate) async fn bind_entry(
        &self,
        site: EntrySite<'_>,
    ) -> Result<(FhirResourceId, CompositionBinding), Refused> {
        self.store
            .record_entry(&Bound::of(site).write(site.resource_type, &[], (None, None)))
            .await
            .map_err(|error| store_refusal(&error))
    }

    /// Records the entry of a written resource with the source it names,
    /// and returns the committed write, which names the entry as `one`.
    async fn written_entry(
        &self,
        program: &Loaded,
        (inbound, number): (&Inbound, Option<&SourceIdentifier>),
        (ehr_id, version): (&EhrId, &ObjectVersionId),
        composition: &CanonicalComposition,
        entry: &engine::entry::Entry,
        one: Option<engine::entry::Entry>,
    ) -> Result<Written, Refused> {
        let source = resource_source(inbound);
        let (id, _stood) = self
            .write_entry(
                program,
                (inbound, number),
                (ehr_id, version),
                composition,
                entry,
                source.as_ref(),
            )
            .await?;
        Ok(Written {
            id,
            ehr_id: ehr_id.clone(),
            version: version.clone(),
            composition: composition.clone(),
            entry: one,
            delivery: Delivery::Committed,
            losses: Vec::new(),
        })
    }

    /// Records the binding of one entry of a written resource with every
    /// `Resource.identifier` it carries, so a conditional create's
    /// `identifier` search finds it (<https://hl7.org/fhir/R4/http.html#ccreate>),
    /// the `source` it consumed and the patient `number` it came in under, in
    /// one store write.
    ///
    /// Every lane that commits a composition for a patient records it here.
    async fn write_entry(
        &self,
        program: &Loaded,
        (inbound, number): (&Inbound, Option<&SourceIdentifier>),
        located: (&EhrId, &ObjectVersionId),
        composition: &CanonicalComposition,
        entry: &engine::entry::Entry,
        source: Option<&SourceVersion>,
    ) -> Result<(FhirResourceId, CompositionBinding), Refused> {
        let resource_type = inbound.resource_type();
        let (ehr_id, version) = located;
        let bound = Bound::of(EntrySite {
            program,
            resource_type,
            ehr_id,
            version,
            composition,
            entry,
        });
        let identifiers = identifiers_of(inbound);
        self.store
            .record_entry(&bound.write(resource_type, &identifiers, (source, number)))
            .await
            .map_err(|error| store_refusal(&error))
    }
}

/// The entry of `composition` an update replaced: the one at the path the
/// identity map binds the updated resource by.
fn updated_entry(
    program: &Loaded,
    composition: &CanonicalComposition,
    update: &Update,
) -> Result<engine::entry::Entry, Refused> {
    engine::entry::entry_named(
        program.program(),
        program.index(),
        composition,
        &update.binding.entry_path,
    )?
    .ok_or_else(|| {
        Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the committed composition no longer holds the entry {} was bound to",
                update.id.as_str()
            )),
        )
    })
}

/// Returns what gives the resources of `entry` of `composition` through
/// `program`, when it gives several.
fn several(
    program: &Loaded,
    composition: CanonicalComposition,
    entry: engine::entry::Entry,
) -> Option<Box<Several>> {
    // NOTE: no specification governs this: our own design; the entry is committed, so one that
    // cannot be counted is answered by its own id.
    let count = split_into(
        program.program(),
        program.index(),
        &entry.view(&composition),
    );
    count.is_ok_and(|count| count > 1).then(|| {
        Box::new(Several {
            context: program.program().context().to_string(),
            composition,
            entry,
        })
    })
}

/// The first entry of the program's archetype in `composition`.
fn only_entry(
    program: &Loaded,
    composition: &CanonicalComposition,
) -> Result<engine::entry::Entry, Refused> {
    engine::entry::entry_of(program.program(), program.index(), composition)?.ok_or_else(|| {
        Refused::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(
                "the committed composition carries no entry of the archetype the program maps",
            ),
        )
    })
}

/// One entry of a committed composition, served as `resource_type` under
/// `program`: what the identity map keys a resource by.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EntrySite<'a> {
    /// The program the entry is mapped by.
    pub(crate) program: &'a Loaded,
    /// The resource type the entry is served as.
    pub(crate) resource_type: &'a str,
    /// The EHR the composition lives in.
    pub(crate) ehr_id: &'a EhrId,
    /// The committed version of the composition.
    pub(crate) version: &'a ObjectVersionId,
    /// The composition.
    pub(crate) composition: &'a CanonicalComposition,
    /// The entry.
    pub(crate) entry: &'a engine::entry::Entry,
}

/// The key, the derived id and the binding one committed entry is recorded
/// under.
struct Bound {
    /// The key the internal id is recorded under.
    key: ExternalResourceId,
    /// The internal id derived for the entry.
    derived: FhirResourceId,
    /// Where the entry lives.
    binding: CompositionBinding,
}

impl Bound {
    /// Returns the record of the entry at `site`.
    fn of(site: EntrySite<'_>) -> Self {
        let EntrySite {
            program,
            resource_type,
            ehr_id,
            version,
            composition,
            entry,
        } = site;
        // NOTE: no specification governs this: our own design, every further resource
        // of a split is bound as a created resource of its own when the entry is
        // rendered, so the entry's identity is its first occurrence.
        let path = entry.identity_path().to_owned();
        let key = EntryKey::new(version.versioned_object_id(), path.as_str());
        Self {
            key: derive::map_key(&key),
            derived: derive::entry_id(&key),
            binding: CompositionBinding {
                ehr_id: String::from(ehr_id.as_str()),
                versioned_object_uid: String::from(version.versioned_object_id().value()),
                template_id: String::from(composition.template_id()),
                resource_type: String::from(resource_type),
                entry_path: path,
                split: 0,
                context: program.program().context().to_string(),
                derivation: Some(derive::DERIVATION),
                created: None,
            },
        }
    }

    /// Returns the store write of this record with `identifiers`, the
    /// consumed `source` and the patient `number`.
    fn write<'a>(
        &'a self,
        resource_type: &'a str,
        identifiers: &'a [Identifier],
        (source, number): (Option<&'a SourceVersion>, Option<&'a SourceIdentifier>),
    ) -> EntryWrite<'a> {
        EntryWrite {
            resource_type,
            key: &self.key,
            derived: &self.derived,
            binding: &self.binding,
            identifiers,
            source,
            number,
        }
    }
}
