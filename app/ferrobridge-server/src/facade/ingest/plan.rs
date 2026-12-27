// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a Bundle write plans before it commits: each mapped entry, where it
//! is placed, and what stands recorded for it.

use super::binding::canonical_of;
use super::entries::nothing_mapped;
use super::several::Several;
use super::standing::Compared;
use super::{Consumed, Delivery, Refused, Skipped, Written};
use crate::cdr::ids::EhrId;
use crate::facade::commit;
use crate::facade::engine::entry::Entry;
use crate::facade::outcome::Issue;
use crate::facade::programs::Loaded;
use crate::facade::request::Inbound;
use crate::facade::status;
use crate::identity::FhirResourceId;
use crate::identity::person::Person;
use crate::identity::record::CommittedSource;
use crate::identity::record::ConsumedSource;
use fhirconnect::engine::arrival::{Arrival, Reached};
use fhirconnect::engine::kept::Missing;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::subject::SubjectIdentifier;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::composition::composition::Composition;

/// One Bundle entry that mapped, ready to commit.
#[derive(Debug)]
pub(super) struct Mapped {
    /// The `fullUrl` the Bundle gave the entry, for a refusal that names it.
    pub(super) full_url: String,
    /// The entry's position in the Bundle.
    pub(super) position: usize,
    /// The resource the entry carries.
    pub(super) inbound: Inbound,
    /// The program the entry ran.
    pub(super) program: Loaded,
    /// The template of the composition the entry produced.
    pub(super) template_id: String,
    /// The composition as the engine built it.
    pub(super) built: CanonicalComposition,
    /// The composition as the strict reader read it back.
    pub(super) composition: Box<Composition>,
    /// The instant the engine defaulted every clock-derived time from.
    pub(super) instant: String,
    /// The literal references whose resources a `slotContext` consumed.
    pub(super) consumed: Vec<String>,
    /// The identifiers the entry offers as the subject of the EHR.
    pub(super) offered: Vec<SubjectIdentifier>,
    /// The losses the entry's mapping declared.
    pub(super) losses: Vec<Warning>,
    /// The patient number the entry came in under, once its subject is
    /// resolved.
    pub(super) number: Option<ihe_iti::pixm::identifier::SourceIdentifier>,
    /// The elements of the message or the Bundle that the composition holds.
    pub(super) arrived: Vec<Arrival>,
    /// Where each resource the entry refers to stands in the composition.
    pub(super) reached: Vec<Reached>,
    /// The `fullUrl` of each result of a message that has a node of its own,
    /// with the `uid` of that node.
    pub(super) nodes: Vec<(String, String)>,
    /// Whether the entry corrects a result that was final.
    pub(super) corrects: bool,
    /// What the entry does to the composition it changes a part of.
    pub(super) compared: Option<Compared>,
    /// The elements of the resource that do not come back from the
    /// composition ([`super::meaning`]).
    pub(super) missing: Vec<Missing>,
    /// What the composition leaves out of each resource a `slotContext` of the
    /// entry consumed, by the literal reference to it.
    pub(super) through: Vec<(String, Vec<Missing>)>,
    /// Whether the entry updates a resource that is only a part of an entry.
    pub(super) part: bool,
}

/// Which versions of a committed contribution the entries being bound
/// account for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    /// Every version is the composition of one of the entries.
    Whole,
    /// The entries are some of the versions, as one resource of a
    /// transaction is; a version no entry matches is passed over.
    Part,
}

/// What mapping one Bundle entry produced.
#[derive(Debug)]
pub(super) enum Mapping {
    /// The entry mapped, for the subject it names.
    Mapped(Box<Mapped>, crate::identity::subject::Subject),
    /// No program ran: the skip, and the issue that refuses the Bundle.
    Unmapped(Skipped, Issue),
    /// The program the entry needs waits for its template, so the whole
    /// Bundle is refused and may be sent again.
    Held(Refused),
}

/// Where one entry of a Bundle stands before the commit.
#[derive(Debug)]
pub(super) enum Pending {
    /// The entry mapped: its index among the mapped entries.
    Mapped(usize),
    /// No program ran over the entry.
    Skipped(Skipped),
    /// Another entry's mapping consumed the entry.
    Consumed(Consumed),
}

/// Every entry of a Bundle, mapped and partitioned, for the subject `P` names.
#[derive(Debug)]
pub(super) struct Partition<P = Person> {
    /// The entries that mapped, in Bundle order.
    pub(super) mapped: Vec<Mapped>,
    /// One slot per entry that mapped or was skipped, in Bundle order.
    pub(super) pending: Vec<Pending>,
    /// The issues that refuse the Bundle.
    pub(super) failures: Vec<Issue>,
    /// The one subject every mapped entry names.
    pub(super) subject: Option<P>,
    /// The refusal of the identity source, which answers the Bundle with its
    /// own status.
    pub(super) refused: Option<Refused>,
}

impl<P> Default for Partition<P> {
    fn default() -> Self {
        Self {
            mapped: Vec::new(),
            pending: Vec::new(),
            failures: Vec::new(),
            subject: None,
            refused: None,
        }
    }
}

impl<P> Partition<P> {
    /// Returns the subject every mapped entry names, or the refusal of a
    /// Bundle that cannot be committed as it mapped.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the subject, one that names every failing
    /// entry, and one of a Bundle no entry of which mapped.
    pub(super) fn one_subject(&mut self) -> Result<P, Refused> {
        if let Some(refused) = self.refused.take() {
            return Err(refused);
        }
        if !self.failures.is_empty() {
            // NOTE: no specification governs this: our own design, an entry that failed
            // upstream (a reference fetch) answers the bundle as the `UPSTREAM` row does.
            let upstream = status::UPSTREAM;
            let status = if self
                .failures
                .iter()
                .any(|issue| issue.code() == upstream.issue())
            {
                upstream.status()
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            };
            return Err(Refused::of(status, std::mem::take(&mut self.failures)));
        }
        self.subject.take().ok_or_else(|| nothing_mapped(self))
    }
}

/// Where one committed entry stands.
#[derive(Debug)]
pub(super) struct Placed {
    /// The logical id the entry's resource has.
    pub(super) id: FhirResourceId,
    /// The composition version the entry stands at.
    pub(super) version: ObjectVersionId,
    /// The change this delivery committed for the entry, when it committed
    /// one.
    pub(super) change: Option<commit::Change>,
    /// What gives the resources of the entry, when it gives several.
    pub(super) several: Option<Box<Several>>,
}

/// What the identity map records of one Bundle entry's source.
#[derive(Debug, Default)]
pub(super) struct Recorded {
    /// What consumed the exact source.
    pub(super) consumed: Option<ConsumedSource>,
    /// The contribution that committed the exact source.
    pub(super) committed: Option<CommittedSource>,
}

/// Where the composition a consumed source produced stands now.
#[derive(Debug)]
pub(super) struct Standing {
    /// The EHR the composition lives in.
    pub(super) ehr_id: EhrId,
    /// The logical id the resource has.
    pub(super) id: FhirResourceId,
    /// The version the composition stands at.
    pub(super) version: ObjectVersionId,
    /// The composition the CDR holds at that version.
    pub(super) composition: Composition,
}

impl Standing {
    /// Returns the answer of a write that found this composition and
    /// committed nothing, with `built` as the mapping the answer renders
    /// through.
    pub(super) fn written(self, built: &CanonicalComposition) -> Result<Written, Refused> {
        let composition = canonical_of(&self.composition, built)?;
        Ok(self.replayed(composition, None))
    }

    /// Returns the answer of a write that found this composition and
    /// committed nothing, rendering `entry` of `composition`.
    pub(super) fn replayed(
        self,
        composition: CanonicalComposition,
        entry: Option<Entry>,
    ) -> Written {
        Written {
            id: self.id,
            ehr_id: self.ehr_id,
            version: self.version,
            composition,
            entry,
            delivery: Delivery::Replayed,
            losses: Vec::new(),
        }
    }
}
