// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The linked compositions of one write, committed before the composition
//! that links them.
//!
//! A `link` whose FHIR side names a resource runs that resource's context
//! "and [saves it] as a separate composition", linked through
//! `LINK.target` (`types-of-mappings/concept-type/concept-mappings.adoc`,
//! §Linked mappings). `LINK.target` is a `DV_EHR_URI`, and the id of a new
//! composition is the CDR's to assign: ITS-REST 1.1.0 gives a
//! `CONTRIBUTION` version (`UPDATE_VERSION`) no `uid`, and `composition_create`
//! names none in the body (`ehr-codegen.openapi.yaml`). So the write runs in
//! two passes: a probe run that commits nothing finds every linked resource,
//! each is committed through the single-create path a `POST` takes, and the
//! final run writes their URIs. No specification governs the two passes: our
//! own design.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::PoisonError;

use fhir_types::codec::Value;
use fhirconnect::engine::arrival::Arrival;
use fhirconnect::engine::library::request::Standing;
use fhirconnect::engine::linked::Linked;
use fhirconnect::engine::linked::LinkedCompositions;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::ReferenceError;
use fhirconnect::engine::subject::SubjectIdentifier;
use fhirconnect::engine::traverse::error::EngineError;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::paths::EhrUri;

use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::references;
use crate::facade::request::Inbound;
use ferrohealth_server::run::chain;

use super::Ingest;
use super::Provenance;
use super::Recognised;
use super::Refused;
use super::binding::Engined;
use super::refusal::store_refusal;
use super::replace::Part;

/// The URI a probe run writes for every linked composition; the run is
/// discarded, so it never reaches the CDR.
const PROBE: &str =
    "ehr:/00000000-0000-4000-8000-000000000000/compositions/00000000-0000-4000-8000-000000000000";

/// The answers one run of a linking resource reads.
///
/// The default linker is a probe run's, which answers every linked resource
/// with [`PROBE`] and records it.
#[derive(Debug, Default)]
pub(crate) struct Linker {
    /// Where each linked resource's composition stands, by literal
    /// reference.
    answers: BTreeMap<String, Linked>,
    /// The linked resources this run met that [`Self::answers`] does not
    /// hold, in the order met.
    asked: Mutex<Vec<(String, Value)>>,
}

impl Linker {
    /// Returns the linker of the final run, which answers from `answers`.
    fn answering(answers: BTreeMap<String, Linked>) -> Self {
        Self {
            answers,
            asked: Mutex::default(),
        }
    }

    /// Returns the linked resources the run met that it held no answer for.
    fn asked(self) -> Vec<(String, Value)> {
        self.asked
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl LinkedCompositions for Linker {
    fn composition(&self, reference: &str, resource: &Value) -> Result<Linked, ReferenceError> {
        if let Some(answer) = self.answers.get(reference) {
            return Ok(answer.clone());
        }
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        if !asked.iter().any(|(held, _)| held == reference) {
            asked.push((String::from(reference), resource.clone()));
        }
        PROBE
            .parse::<EhrUri>()
            .map(Linked::At)
            .map_err(|source| ReferenceError::Fetch {
                reference: String::from(reference),
                source: Box::new(source),
            })
    }
}

/// A linked composition this write committed.
#[derive(Debug, Clone)]
pub(super) struct CommittedLink {
    /// The literal reference that named the linked resource.
    pub(super) reference: String,
    /// The version the commit produced.
    pub(super) version: ObjectVersionId,
}

/// The composition a linking resource maps to, and what it committed first.
#[derive(Debug)]
pub(super) struct Built {
    /// The composition, with every linked composition's URI written.
    pub(super) composition: CanonicalComposition,
    /// The linked compositions this write committed, in the order met.
    pub(super) committed: Vec<CommittedLink>,
    /// The identifiers the run offered as the subject of the EHR
    /// (`fhirconnect::engine::subject`).
    pub(super) subject: Vec<SubjectIdentifier>,
    /// The losses the final run declared, in the order it took them.
    pub(super) losses: Vec<Warning>,
    /// The elements of the resource that the composition holds.
    pub(super) arrived: Vec<Arrival>,
}

/// What the first run over a resource built, before anything was committed for it.
///
/// The run needs no patient, so it can stand before the identity source said whose the number is.
#[derive(Debug)]
pub(super) struct FirstRun {
    /// The linked resources the run met, by the reference that names each.
    asked: Vec<(String, Value)>,
    /// What the run built.
    engined: Engined,
}

impl FirstRun {
    /// Returns the composition the run built when it met no linked resource, which is then the one
    /// that is committed; `None` when a run follows that writes where the linked ones stand.
    pub(super) fn last(&self) -> Option<&CanonicalComposition> {
        self.asked.is_empty().then_some(&self.engined.composition)
    }
}

impl Ingest<'_> {
    /// Runs the engine once over `inbound`, and commits nothing. `part` is the one of a standing
    /// composition that `inbound` updates, when it is no entry of its own; `is_linking` says whether
    /// the `link` mappings are followed.
    ///
    /// # Errors
    ///
    /// Returns the [`Refused`] of a run that the engine refused, as `refuse` renders it, and of what
    /// the composition has no place for.
    pub(super) async fn first_run(
        &self,
        program: &Loaded,
        inbound: &Inbound,
        provenance: &Provenance,
        (part, order, is_linking): (Option<&Part>, &Standing, bool),
        refuse: &(dyn Fn(&EngineError) -> Refused + Sync),
    ) -> Result<FirstRun, Refused> {
        let linker = is_linking.then(Linker::default);
        let met = linker
            .as_ref()
            .map(|one| -> &dyn LinkedCompositions { one });
        let engined = self
            .run_linking(program, inbound, provenance, (met, part, order))
            .await
            .map_err(|error| refuse(&error))?;
        super::meaning::kept(&engined.missing, part.is_some())?;
        let asked = linker.map_or_else(Vec::new, Linker::asked);
        Ok(FirstRun { asked, engined })
    }

    /// Returns what the engine builds of `inbound`, of which `first` is the first run, committing
    /// each linked composition its `link` mappings name before the final run writes their URIs.
    ///
    /// A linked resource this server already serves is linked where it
    /// stands; any other is selected by its `meta.profile` and committed as a
    /// create would commit it, so a replay links the composition the first
    /// delivery produced. A resource no context maps is a declared loss
    /// (`SkipReason::UnmappedLink`). The linked composition's own links are
    /// not followed: a `link` in it that names a resource refuses, one link
    /// level per write (no specification governs this: our own design). `order`
    /// is what became of the order the resource writes.
    ///
    /// `part` is the one of a standing composition that `inbound` updates, when
    /// it is no entry of its own. `refuse` renders why the engine refused a run.
    ///
    /// # Errors
    ///
    /// Returns the [`Refused`] of the final run, of a linked resource that cannot be read, selected or committed, a `409` for a
    /// linked resource the map consumed with other content, and a `500` when
    /// the final run meets a linked resource the probe did not.
    pub(super) async fn build_linked(
        &self,
        first: FirstRun,
        program: &Loaded,
        inbound: &Inbound,
        provenance: &Provenance,
        (part, order): (Option<&Part>, &Standing),
        refuse: &(dyn Fn(&EngineError) -> Refused + Sync),
    ) -> Result<Built, Refused> {
        // NOTE: ITS-REST 1.1.0 `UpdateVersion` carries no `uid`, so a linked composition's
        // id exists only after its commit, and the linking run waits for it (our own design).
        let FirstRun { asked, engined } = first;
        let Engined {
            composition: probed,
            subject: offered,
            losses: probed_losses,
            arrived,
            ..
        } = engined;
        if asked.is_empty() {
            return Ok(Built {
                composition: probed,
                committed: Vec::new(),
                subject: offered,
                losses: probed_losses,
                arrived,
            });
        }
        let mut answers = BTreeMap::new();
        let mut committed = Vec::new();
        for (reference, resource) in asked {
            let (linked, version) = self
                .commit_linked(&reference, resource)
                .await
                .map_err(|refused| with_committed(refused, &committed))?;
            if let Some(version) = version {
                committed.push(CommittedLink {
                    reference: reference.clone(),
                    version,
                });
            }
            answers.insert(reference, linked);
        }
        let last = Linker::answering(answers);
        let Engined {
            composition,
            subject,
            losses,
            arrived,
            ..
        } = self
            .run_linking(program, inbound, provenance, (Some(&last), part, order))
            .await
            .map_err(|error| with_committed(refuse(&error), &committed))?;
        if let Some((reference, _)) = last.asked().first() {
            return Err(with_committed(
                Refused::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Issue::error(IssueType::Exception).diagnosing(format!(
                        "the final run linked {reference}, which its probe run never met"
                    )),
                ),
                &committed,
            ));
        }
        Ok(Built {
            composition,
            committed,
            subject,
            losses,
            arrived,
        })
    }

    /// Returns where the composition of one linked resource stands, and the
    /// version this write committed for it, when it committed one.
    async fn commit_linked(
        &self,
        reference: &str,
        resource: Value,
    ) -> Result<(Linked, Option<ObjectVersionId>), Refused> {
        if let Some((resource_type, id)) = references::local(reference, &self.settings.base_url) {
            let binding = self
                .store
                .binding_of(&resource_type, &id)
                .await
                .map_err(|error| store_refusal(&error))?;
            if let Some(binding) = binding {
                let uri =
                    composition_uri(reference, &binding.ehr_id, &binding.versioned_object_uid)?;
                return Ok((Linked::At(uri), None));
            }
        }
        let linked = Inbound::of(resource, "").map_err(|error| {
            Refused::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::error(IssueType::Invalid).diagnosing(format!(
                    "the resource {reference} links cannot be read: {}",
                    chain(&error)
                )),
            )
        })?;
        if self.programs.candidates(linked.profiles()).is_empty() {
            return Ok((Linked::Unmapped, None));
        }
        let program = super::selection::select(&self.programs, &linked, None)?;
        let claim = self.claim_resource(&linked)?;
        let written = match self
            .recognise(&claim, &linked, program, &Provenance::EachResource)
            .await?
        {
            Recognised::Replayed(written) => *written,
            Recognised::Revised(_) => {
                return Err(Refused::new(
                    StatusCode::CONFLICT,
                    Issue::error(IssueType::Conflict).diagnosing(format!(
                        "the resource {reference} links was committed before with other \
                         content; update it on its own before linking it"
                    )),
                ));
            }
            Recognised::Unknown => {
                Box::pin(self.ingest_resource(
                    &claim,
                    &linked,
                    program,
                    &Provenance::EachResource,
                    super::single::Linking::Refuse,
                ))
                .await?
            }
        };
        let committed =
            matches!(written.delivery, super::Delivery::Committed).then(|| written.version.clone());
        let uri = composition_uri(
            reference,
            written.ehr_id.as_str(),
            written.version.versioned_object_id().value(),
        )?;
        Ok((Linked::At(uri), committed))
    }
}

/// Returns the `ehr:` URI of the versioned composition `container` in the
/// EHR `ehr_id`.
///
/// BASE `paths` §EHR URIs: `ehr:/<ehr_id>/<top_level_structure_locator>`,
/// the locator named by the `EHR` attribute (`compositions`) and the
/// versioned object, and "when a URI uses the object identifier, the latest
/// trunk version is always assumed", so a later version of the linked
/// composition keeps the link.
fn composition_uri(reference: &str, ehr_id: &str, container: &str) -> Result<EhrUri, Refused> {
    format!("ehr:/{ehr_id}/compositions/{container}")
        .parse::<EhrUri>()
        .map_err(|error| {
            Refused::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception).diagnosing(format!(
                    "the composition {reference} was committed as names no ehr: URI: {error}"
                )),
            )
        })
}

/// Returns `refused` with one issue per linked composition this write
/// committed before it refused, so nothing committed goes unreported.
pub(super) fn with_committed(refused: Refused, committed: &[CommittedLink]) -> Refused {
    committed.iter().fold(refused, |refused, link| {
        refused.with_issue(Issue::warning(IssueType::Informational).diagnosing(format!(
            "the linked composition of {} was committed as {} before this write was refused",
            link.reference,
            link.version.value()
        )))
    })
}

/// The linked compositions of a Bundle entry, which the Bundle path refuses.
///
/// A transaction commits its entries in one `CONTRIBUTION` and answers all
/// or nothing (<https://hl7.org/fhir/R4/http.html#transaction>), and the id
/// of a linked composition is known only once the CDR has committed it:
/// ITS-REST 1.1.0 gives an `UPDATE_VERSION` no `uid` and names no
/// client-assigned composition id (`ehr-codegen.openapi.yaml`,
/// `contribution_create`, `composition_create`). Committing the linked
/// composition first and deleting it when the transaction fails would leave a
/// deleted version in the CDR's history and show the composition to a reader
/// meanwhile, which is not all or nothing, so a `link` naming a resource is
/// refused inside a Bundle and followed by a single write or a `batch` entry,
/// which commit one at a time. No specification governs the refusal: our own
/// design.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct InBundle;

impl LinkedCompositions for InBundle {
    fn composition(&self, reference: &str, _resource: &Value) -> Result<Linked, ReferenceError> {
        Err(ReferenceError::Link {
            reference: String::from(reference),
            source: Box::new(BundleLink),
        })
    }
}

/// Why a Bundle entry's `link` to a resource is refused.
#[derive(Debug, thiserror::Error)]
#[error(
    "a transaction commits its entries in one CONTRIBUTION, all or nothing, and a linked \
     composition's id is known only once the CDR commits it; send the linking resource on its \
     own or as an entry of a batch, which commits each entry by itself"
)]
pub(super) struct BundleLink;

/// Returns whether the cause chain of `error` holds a [`BundleLink`].
pub(super) fn bundle_link(error: &(dyn core::error::Error + 'static)) -> bool {
    let mut cause = Some(error);
    while let Some(current) = cause {
        if current.is::<BundleLink>() {
            return true;
        }
        cause = current.source();
    }
    false
}
