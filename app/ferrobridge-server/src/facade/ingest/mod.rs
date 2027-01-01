// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The ingest service: one resource or one Bundle, mapped and committed.
//!
//! Every face that writes clinical content into the CDR runs one pipeline.
//! The inbound resource is mapped through its FHIRconnect program with the
//! origin on the engine defaults, the EHR is resolved or created by subject
//! under the configured policy, the built composition is re-read through the
//! strict RM reader, the commit goes out over ITS-REST, and a single write
//! records its identity binding and the consumed source version. [`Ingest`]
//! owns that pipeline over plain values, so the FHIR facade's handlers and a
//! face that is no HTTP interaction share one path (no specification governs
//! this: our own design).
//!
//! A refusal is a [`Refused`]: the status and the `OperationOutcome` issues a
//! handler renders, left unrendered so the service carries no transport.

pub mod arrived;
mod authored;
pub(crate) mod binding;
pub mod blocks;
pub(crate) mod claim;
mod ehr_status;
mod entries;
pub mod files;
pub(crate) mod finish;
mod fitted;
mod held;
pub(crate) mod in_error;
pub(crate) mod ingested;
mod judged;
mod known;
pub(crate) mod linked;
pub(crate) mod meaning;
pub mod nodes;
mod observers;
pub(crate) mod order;
mod pairing;
mod plan;
mod providers;
mod reconcile;
pub(crate) mod refusal;
pub mod remarks;
mod replace;
mod results;
pub mod selection;
pub mod several;
pub(crate) mod single;
pub mod standing;
mod transaction;
pub mod trial;
pub mod whose;
pub mod withdrawal;

use plan::{Mapped, Mapping, Partition, Pending, Placed, Recorded, Scope, Standing};

use fhir_types::codec::Value;
use fhirconnect::engine::demographics::Demographics;
use fhirconnect::engine::demographics::NoDemographics;
use fhirconnect::engine::origin::ItemId;
use fhirconnect::engine::origin::OriginalContent;
use fhirconnect::engine::origin::Party;
use fhirconnect::engine::origin::SourceItem;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::NoReferenceSource;
use fhirconnect::engine::seam::ReferenceSource;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::composition::composition::Composition;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use crate::cdr::CdrClient;
use crate::cdr::held::Stored;
use crate::cdr::ids::ContributionUid;
use crate::cdr::ids::EhrId;
use crate::facade::Settings;
use crate::facade::commit;
use crate::facade::commit::Committer;
use crate::facade::engine::entry::Entry;
use crate::facade::engine::{Attribution, Composer};
use crate::facade::outcome::Issue;
use crate::facade::programs::Programs;
use crate::facade::status;
use crate::identity::FhirResourceId;
use crate::identity::claims::Claims;
use crate::identity::message::MessageKey;
use crate::identity::record::CompositionBinding;
use crate::identity::record::ConsumedSource;
use crate::identity::store::Store;
use crate::terminology::Translator;
use ferrohealth_usage_report::window::Window;

/// What a Bundle entry no loaded program maps does to the Bundle.
///
/// No specification governs this: our own design. A FHIR `transaction` is all
/// or nothing (<https://hl7.org/fhir/R4/http.html#transaction>), so the facade
/// refuses; a face whose Bundle carries resources beside the ones it commits
/// skips them and reports how many it skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnmappedEntries {
    /// The whole Bundle is refused, naming every such entry.
    Refuse,
    /// The entry is skipped with a typed reason, and the others commit.
    SkipAndCount,
}

/// What each composition's `FEEDER_AUDIT` names as the item it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provenance {
    /// Each composition names the resource it was mapped from, by its
    /// `resourceType`, `id` and `meta.versionId`.
    EachResource,
    /// Every composition names the one message a face received.
    Message {
        /// The item each `FEEDER_AUDIT` names.
        item: SourceItem,
        /// What the identity map recognises the message by.
        key: MessageKey,
    },
}

impl Provenance {
    /// Returns the source item the composition mapped from `document` names.
    fn source_for(&self, document: &Value) -> Option<SourceItem> {
        match self {
            Self::EachResource => SourceItem::of(document),
            Self::Message { item, .. } => Some(item.clone()),
        }
    }
}

/// A refusal the service answers with, before any transport renders it.
///
/// The status is the one the facade answers on the wire, from the status
/// table where a CDR answer decided it, and the issues are the
/// `OperationOutcome` content in order.
#[derive(Debug, Clone)]
pub struct Refused {
    /// The status the refusal answers with.
    status: StatusCode,
    /// The issues, in the order they are rendered.
    issues: Vec<Issue>,
    /// The `ETag` the refusal carries, when the status table states one.
    entity_tag: Option<String>,
    /// The `WWW-Authenticate` challenge the CDR sent, when it sent one.
    challenge: Option<String>,
    /// The status the CDR answered, when the refusal is the CDR's.
    upstream: Option<StatusCode>,
    /// Why, when a lane names the refusal by its cause.
    cause: Option<Cause>,
    /// The commit of an earlier delivery of the message, which the CDR holds and from
    /// which a face finishes it.
    earlier: Option<Arc<finish::Earlier>>,
    /// The entry that was refused for what stands, with the version it was compared with.
    standing: Option<Box<(String, String)>>,
    /// The `fullUrl` of each entry the CDR names in its refusal.
    named: Vec<String>,
}

/// A cause of a refusal that a lane names in words of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The sender used the message number of a committed message for another
    /// one.
    NumberReused,
    /// An earlier delivery consumed some entries of the Bundle and not the others.
    ConsumedInPart,
    /// The identity source knows no patient by the identifier.
    PatientUnknown,
    /// The patient has no identifier the identity source may be asked with.
    NoAcceptedIdentifier,
    /// The identity source does not know the domain of the identifier.
    DomainUnknown,
    /// No loaded mapping takes any entry of the Bundle.
    NothingMapped,
    /// The composition does not hold a result where the bridge left it.
    ResultUnclear,
    /// An antibiotic that stands beside one organism would read as one of another as well.
    OrganismUnclear,
    /// Somebody else wrote a version of the composition to withdraw since it was checked.
    WrittenSince,
    /// The same, after another part of the message was withdrawn already.
    WrittenSinceInPart,
    /// Somebody else wrote a version of the composition to change since the change was judged.
    ChangedSince,
    /// A person has to decide first in whose record the composition belongs.
    AwaitsDecision,
    /// The number a composition came in under is another patient's now.
    NumberPassedOn,
    /// The patient was merged, has a record under the old number alone, and none is created.
    MergedWithoutRecord,
    /// The number names another person at the identity source than the message does.
    AnotherPerson,
    /// The number has two active patients at the identity source, and nothing says whose it is.
    TwoPatients,
    /// What is sent was done before the number was theirs, and may be of who had it before.
    BeforeTheirs,
    /// The identity source decides whose the number is, and what is sent differs from the holder.
    DecidedInTheIndex,
    /// The number names another record than the one an earlier delivery was stored in.
    AnotherRecord,
    /// A registration under the number is open, and the message is not surely about who has it.
    NumberInDoubt,
    /// The Bundle changes something in each of the two records a merged patient has.
    TwoRecords,
    /// The author of the composition is still writing its latest version.
    BeingWritten,
    /// The composition is marked as no longer valid for use.
    MarkedInactive,
    /// Another delivery of the same source is being stored.
    InFlight,
    /// Another delivery took what this one holds, or made the record it goes into, so
    /// nothing of it is committed.
    TakenOver,
    /// An entry of the record holds several values where its resource takes one.
    SeveralValues,
    /// An entry of the record holds a value that no resource has a form for, and that the rest
    /// of its resource is not given without.
    NoForm,
    /// The record holds a date of death and says that the person has not died.
    DeathUnclear,
    /// The record of a person or an organisation does not read as one, or holds
    /// something its resource has no form for.
    PartyUnreadable,
    /// The CDR refuses the caller the record of a person or an organisation.
    PartyWithheld,
    /// The CDR gave no answer to a commit, or one that does not say whether it is stored.
    Unanswered,
    /// The CDR does not serve the template the mapping stores its entry on.
    TemplateHeld,
}

impl Refused {
    /// Returns the refusal carrying one issue under `status`.
    #[must_use]
    pub fn new(status: StatusCode, issue: Issue) -> Self {
        Self::of(status, vec![issue])
    }

    /// Returns the refusal carrying `issues` under `status`.
    #[must_use]
    pub const fn of(status: StatusCode, issues: Vec<Issue>) -> Self {
        Self {
            status,
            issues,
            entity_tag: None,
            challenge: None,
            upstream: None,
            cause: None,
            earlier: None,
            standing: None,
            named: Vec::new(),
        }
    }

    /// Returns the refusal one status-table answer decides.
    #[must_use]
    pub fn of_answer(answer: &status::Answer) -> Self {
        Self {
            status: answer.status(),
            issues: vec![answer.issue().clone()],
            entity_tag: answer.entity_tag().map(str::to_owned),
            challenge: answer.challenge().map(str::to_owned),
            upstream: None,
            cause: None,
            earlier: None,
            standing: None,
            named: Vec::new(),
        }
    }

    /// Returns this refusal recording `upstream`, the status the CDR answered.
    #[must_use]
    pub const fn with_upstream(mut self, upstream: Option<StatusCode>) -> Self {
        self.upstream = upstream;
        self
    }

    /// Returns this refusal as one that has `cause`.
    #[must_use]
    pub const fn with_cause(mut self, cause: Cause) -> Self {
        self.cause = Some(cause);
        self
    }

    /// Returns this refusal as one of the entry at `full_url` for what the `version` holds.
    #[must_use]
    pub fn with_standing(mut self, full_url: &str, version: &str) -> Self {
        self.standing = Some(Box::new((full_url.to_owned(), version.to_owned())));
        self
    }

    /// Returns the entry that was refused for what stands, by its `fullUrl`, with the version it
    /// was compared with, `None` for any other refusal.
    #[must_use]
    pub fn standing(&self) -> Option<(&str, &str)> {
        let standing = self.standing.as_deref();
        standing.map(|(full_url, version)| (full_url.as_str(), version.as_str()))
    }

    /// Returns this refusal as one that comes after a part of the message was withdrawn.
    #[must_use]
    pub fn after_a_part(mut self) -> Self {
        if matches!(self.cause, Some(Cause::WrittenSince | Cause::ChangedSince)) {
            self.cause = Some(Cause::WrittenSinceInPart);
        }
        self
    }

    /// Returns whether the sender used the number of a committed message for
    /// another one.
    #[must_use]
    pub const fn number_reused(&self) -> bool {
        matches!(self.cause, Some(Cause::NumberReused))
    }

    /// Returns whether the message number stands for a message that was committed,
    /// this one in part or another one.
    #[must_use]
    pub const fn number_stands(&self) -> bool {
        self.number_reused() || matches!(self.cause, Some(Cause::ConsumedInPart))
    }

    /// Returns the cause a lane names in words of its own, when it has one.
    #[must_use]
    pub const fn cause(&self) -> Option<Cause> {
        self.cause
    }

    /// Returns this refusal with `issue` rendered after its own.
    #[must_use]
    pub fn with_issue(mut self, issue: Issue) -> Self {
        self.issues.push(issue);
        self
    }

    /// Returns this refusal with each issue at `place`: the entry of a Bundle, by
    /// its `fullUrl`, or the path in the record it is about.
    #[must_use]
    pub(crate) fn at(mut self, place: &str) -> Self {
        self.issues = self
            .issues
            .into_iter()
            .map(|issue| issue.at(place.to_owned()))
            .collect();
        self
    }

    /// Returns the status the refusal answers with.
    #[must_use]
    pub const fn status(&self) -> StatusCode {
        self.status
    }

    /// Returns the issues, in order.
    #[must_use]
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// Returns the `ETag` the refusal carries.
    #[must_use]
    pub fn entity_tag(&self) -> Option<&str> {
        self.entity_tag.as_deref()
    }

    /// Returns the `WWW-Authenticate` challenge the refusal propagates.
    #[must_use]
    pub fn challenge(&self) -> Option<&str> {
        self.challenge.as_deref()
    }

    /// Returns the status the CDR answered, when the refusal is the CDR's:
    /// the status table may answer a different one.
    #[must_use]
    pub const fn upstream(&self) -> Option<StatusCode> {
        self.upstream
    }
}

/// What one committed single write produced.
#[derive(Debug, Clone)]
pub struct Written {
    /// The logical id the resource now has.
    pub id: FhirResourceId,
    /// The EHR the composition lives in.
    pub ehr_id: EhrId,
    /// The composition version the commit produced.
    pub version: ObjectVersionId,
    /// The composition as it now stands, with every entry it holds.
    pub composition: CanonicalComposition,
    /// The entry the resource is, when the write named one of the composition;
    /// `None` for a composition written for the resource alone.
    pub entry: Option<Entry>,
    /// Whether this write committed the composition or found it committed.
    pub delivery: Delivery,
    /// The losses the mapping this write committed declared, in the order it
    /// took them; empty when the write committed nothing.
    pub losses: Vec<Warning>,
}

impl Written {
    /// Returns this write with `losses` as the losses its mapping declared.
    #[must_use]
    pub fn with_losses(mut self, losses: Vec<Warning>) -> Self {
        self.losses = losses;
        self
    }
}

/// A transaction entry that updates a resource the identity map binds.
///
/// It is the `PUT` of `[type]/[id]`, or a conditional update whose search
/// found one resource (<https://hl7.org/fhir/R4/http.html#update>, §3.1.0.4).
#[derive(Debug, Clone)]
pub struct Update {
    /// The logical id the entry updates.
    pub id: FhirResourceId,
    /// Where the identity map binds that id.
    pub binding: CompositionBinding,
    /// The version of the composition the change was judged on, which it follows. One without
    /// follows the latest when it is stored.
    pub standing: Option<Arc<Stored>>,
    /// Whether what stands may be no resource of the mapping: its source withheld it.
    pub withheld: bool,
}

/// The composition version one update follows, and the entry of it the
/// update replaces.
#[derive(Debug, Clone, Copy)]
pub struct Revision<'a> {
    /// The EHR the composition lives in.
    pub ehr_id: &'a EhrId,
    /// The version container of the composition.
    pub container: &'a HierObjectId,
    /// The version the write follows, so a concurrent writer meets the `412`
    /// the CDR answers.
    pub preceding: &'a ObjectVersionId,
    /// The composition the CDR holds as `preceding`.
    pub standing: &'a Composition,
    /// The path the identity map binds the updated resource's entry by.
    pub entry_path: &'a str,
    /// Whether what stands may be no resource of the mapping ([`Update::withheld`]).
    pub withheld: bool,
}

/// How the composition one single write answers with reached the CDR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// This write committed the composition.
    Committed,
    /// An earlier transaction committed the composition and did not finish
    /// binding it, so this write bound it from the contribution read back
    /// and committed nothing.
    Reconciled,
    /// An earlier delivery of the same source produced the composition, so
    /// this write committed nothing and answers where that composition
    /// stands.
    Replayed,
}

/// What the identity map knows of the source one single create carries.
#[derive(Debug)]
pub enum Recognised {
    /// The map consumed no version of the source's `id`: the create runs
    /// `Ingest::ingest_resource`, which also finishes the binding a
    /// transaction left undone.
    Unknown,
    /// The source repeats one the map consumed, so nothing is committed and
    /// the answer names the composition the first delivery produced.
    Replayed(Box<Written>),
    /// The map consumed another version of the source's `id`, so the create
    /// commits a later version of the composition that version produced.
    Revised(ConsumedSource),
}

/// Why an entry of a Bundle was skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SkipReason {
    /// No loaded program maps the entry's resource type.
    NoProgramForType,
    /// Programs map the type, and none claims a profile the entry claims.
    NoProgramForProfiles {
        /// The profiles the entry claims, in document order.
        profiles: Vec<String>,
    },
    /// The program that answers for the entry writes nothing into openEHR.
    ReadOnly,
    /// An earlier delivery stored what the entry says as a composition of its own, and
    /// another message stored the one the entry would change now.
    StoredApart,
    /// An earlier delivery of the same message was stored without the entry.
    LeftOutBefore,
    /// An earlier delivery of the same message stored something on the template of the
    /// entry that says something else, so neither is taken for the other.
    DiffersBefore,
}

/// One Bundle entry the service skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// The `fullUrl` of the entry, or its position when it has none.
    pub full_url: String,
    /// The `resourceType` the entry declares.
    pub resource_type: String,
    /// Why no program ran over it.
    pub reason: SkipReason,
}

/// One Bundle entry another entry's mapping consumed through a
/// `slotContext`, so it was not processed as a root.
///
/// "A resource that a parent context pulls in via `slotContext` is marked as
/// resolved. The engine does not process it again as a root"
/// (`docs/specs/fhirconnect/modules/ROOT/pages/engine/bundles.adoc`,
/// §Resources consumed by a sub-context).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consumed {
    /// The `fullUrl` of the entry, or its position when it has none.
    pub full_url: String,
    /// The `resourceType` the entry declares.
    pub resource_type: String,
    /// The `fullUrl` of the entry whose mapping consumed it.
    pub by: String,
}

/// One Bundle entry the service committed.
#[derive(Debug, Clone, PartialEq)]
pub struct Committed {
    /// The `fullUrl` of the entry, or its position when it has none.
    pub full_url: String,
    /// The `resourceType` the entry declares.
    pub resource_type: String,
    /// The template of the composition the entry produced.
    pub template_id: String,
    /// The logical id the entry's resource has.
    pub id: FhirResourceId,
    /// The composition version the entry stands at.
    pub version: ObjectVersionId,
    /// The change this delivery committed for the entry: a first version of
    /// a composition, or a later version of the one an earlier version of
    /// the entry's `id` produced. Nothing when this delivery committed
    /// nothing for it.
    pub change: Option<commit::Change>,
    /// The losses the entry's mapping declared, in the order it took them;
    /// empty when this delivery committed nothing for the entry.
    pub losses: Vec<Warning>,
    /// The `fullUrl` of each result of a message that has a node of its own in
    /// the composition, with the `uid` of that node.
    pub nodes: Vec<(String, String)>,
    /// What gives the resources of the entry, when it gives several and
    /// [`Self::id`] names none of them.
    pub several: Option<Box<several::Several>>,
}

/// How the committed entries of a Bundle reached the CDR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Commit {
    /// Every committed entry went in as one version of this CONTRIBUTION.
    Contribution(ContributionUid),
    /// The identity map already recorded every entry's source as consumed, or
    /// as committed by one contribution whose binding it then finished, so
    /// nothing was committed and each entry names the composition its first
    /// delivery produced.
    AlreadyConsumed,
}

/// What happened to one Bundle entry.
#[derive(Debug, Clone, PartialEq)]
pub enum EntryOutcome {
    /// The entry mapped and its composition is stored.
    Committed(Committed),
    /// No program ran over the entry.
    Skipped(Skipped),
    /// Another entry's mapping consumed the entry through a `slotContext`.
    Consumed(Consumed),
}

/// What one ingested Bundle produced.
///
/// Every committed entry went into the CDR as one version of one
/// CONTRIBUTION (`ehr-codegen.openapi.yaml`, `contribution_create`), or, for a
/// Bundle whose every source the identity map already recorded, stands where
/// its first delivery put it.
#[derive(Debug, Clone)]
pub struct Ingested {
    /// The EHR every composition lives in.
    ehr_id: EhrId,
    /// How the committed entries reached the CDR.
    commit: Commit,
    /// One outcome per entry, in Bundle order.
    entries: Vec<EntryOutcome>,
    /// What the compositions hold of the Bundle.
    arrived: arrived::Arrived,
    /// What does not fit between the Bundle and the commit of an earlier delivery it
    /// was finished from.
    leftover: finish::Leftover,
}

/// The ingest pipeline over one deployment's programs, store, CDR and
/// settings.
#[derive(Debug)]
pub struct Ingest<'a> {
    /// The compiled programs.
    programs: Arc<Programs>,
    /// The identity map.
    store: &'a dyn Store,
    /// The source keys the in-flight deliveries into that map hold.
    claims: &'a Claims,
    /// The CDR client every call of this ingest goes through.
    client: CdrClient,
    /// What the deployment configured.
    settings: &'a Settings,
    /// The terminology server every `conceptmap` code translates through.
    translator: &'a Translator,
    /// Where a `reference` mapping reads a resource the request does not
    /// carry.
    references: &'a dyn ReferenceSource,
    /// The usage report's window every engine refusal is counted in.
    usage: Option<&'a Window>,
    /// The traffic record each unit a facade write maps or refuses is counted
    /// in; `None` for a face that counts its own messages.
    traffic: Option<&'a crate::traffic::Traffic>,
    /// The failures queue a write the mapping refuses enters; `None` for a
    /// face that keeps its own.
    failures: Option<&'a crate::failures::queue::Queue>,
    /// The demographics endpoint every party reference resolves through.
    demographics: &'a dyn Demographics,
    /// Who every CONTRIBUTION of this ingest names as its committer: the
    /// party its client authenticates as.
    committer: Committer,
    /// The system the content originated in, when it is named apart from
    /// the bridge.
    originating: Option<String>,
    /// The content of the source kept as it was written with the composition of
    /// an entry, by the entry's position.
    original_contents: BTreeMap<usize, OriginalContent>,
    /// The identifiers of the item in the originating system, in place of the
    /// source item's, when the face names them.
    originating_items: Option<Vec<ItemId>>,
    /// The identifiers of the item in the bridge, the feeder system.
    feeder_items: Vec<ItemId>,
    /// The health care facility every composition names, when the face named
    /// one.
    facility: Option<Party>,
    /// Whether [`Self::facility`] is who registers the write, which nobody sent
    /// as the place of care, so an update never replaces a standing one with it.
    registered: bool,
    /// The composer every composition names, when the face named one.
    composer: Option<Composer>,
    /// What the face named for what each Bundle entry becomes alone, by its
    /// `fullUrl`.
    attributions: BTreeMap<String, Attribution>,
    /// Whom the identity source is asked for on behalf of.
    on_behalf: ihe_atna::user::OnBehalfOf,
    /// Whether each change is made under a number of the person whose record it is in.
    changes_its_own: bool,
    /// What everything this would store is refused with.
    unsure: Option<Refused>,
    /// The positions of the Bundle entries a conditional create already
    /// answered, which the Bundle path neither maps nor commits.
    matched: BTreeSet<usize>,
    /// The Bundle entries that update a resource the identity map binds, by
    /// position; every other mapped entry creates.
    updates: BTreeMap<usize, Update>,
    /// What each of those updates does to the results of its composition, when
    /// a message makes it.
    corrections: BTreeMap<usize, nodes::Correction>,
    /// The compositions the Bundle's CONTRIBUTION withdraws.
    withdrawals: Vec<HierObjectId>,
    /// Whether the face finishes a message from the commit of an earlier delivery.
    finishes: bool,
    /// What the face holds for a Bundle in every replica while it is committed.
    hold: Option<&'a dyn claim::Hold>,
    /// The version each withdrawn composition has to stand at, of those whose
    /// caller names one.
    withdrawn_at: Vec<String>,
    /// Why the withdrawn compositions are deleted, which their last version says.
    withdrawn_for: Option<&'static str>,
    /// The EHR the withdrawn compositions are in.
    withdrawn_from: Option<EhrId>,
    /// The EHRs an earlier delivery of a part of it was stored in, none for a first one.
    stored_in: Vec<EhrId>,
}

/// The translator of an ingest built with none: no server, so a
/// `conceptmap` refuses.
static NO_TRANSLATOR: Translator = Translator::new(None);

impl<'a> Ingest<'a> {
    /// Returns an ingest over `programs`, `store`, `client` and `settings`.
    ///
    /// `claims` is the one set of in-flight source keys every ingest into
    /// `store` shares, so two deliveries of one source cannot both commit.
    #[must_use]
    pub fn new(
        programs: Arc<Programs>,
        store: &'a dyn Store,
        claims: &'a Claims,
        client: CdrClient,
        settings: &'a Settings,
    ) -> Self {
        let committer = Committer::of(&client);
        Self {
            programs,
            store,
            claims,
            client,
            settings,
            translator: &NO_TRANSLATOR,
            references: &NoReferenceSource,
            usage: None,
            traffic: None,
            failures: None,
            demographics: &NoDemographics,
            committer,
            originating: None,
            original_contents: BTreeMap::new(),
            originating_items: None,
            feeder_items: Vec::new(),
            facility: None,
            registered: false,
            composer: None,
            attributions: BTreeMap::new(),
            on_behalf: ihe_atna::user::OnBehalfOf::System,
            changes_its_own: false,
            unsure: None,
            matched: BTreeSet::new(),
            updates: BTreeMap::new(),
            corrections: BTreeMap::new(),
            withdrawals: Vec::new(),
            finishes: false,
            hold: None,
            withdrawn_at: Vec::new(),
            withdrawn_for: None,
            withdrawn_from: None,
            stored_in: Vec::new(),
        }
    }

    /// Returns this ingest making each change under a number of the person whose record it
    /// is in, so one of a composition that belongs to two persons waits for nobody
    /// ([`Ingest::changeable`]).
    #[must_use]
    pub const fn changing_its_own(mut self) -> Self {
        self.changes_its_own = true;
        self
    }

    /// Returns this ingest passing over the Bundle entries at `matched`,
    /// whose `request.ifNoneExist` found one resource, so neither is mapped
    /// nor committed (<https://hl7.org/fhir/R4/http.html#ccreate>).
    ///
    /// Every entry stays readable by its `fullUrl`, so another entry's
    /// subject reference to a matched entry still resolves.
    #[must_use]
    pub fn with_matched(mut self, matched: BTreeSet<usize>) -> Self {
        self.matched = matched;
        self
    }

    /// Returns this ingest committing the Bundle entries at the positions
    /// `updates` names as updates of the resources it names, each a later
    /// version of that resource's composition inside the Bundle's
    /// CONTRIBUTION (<https://hl7.org/fhir/R4/http.html#transaction>,
    /// §3.1.0.11).
    #[must_use]
    pub fn with_updates(mut self, updates: BTreeMap<usize, Update>) -> Self {
        self.updates = updates;
        self
    }

    /// Returns this ingest also passing over the entries `settled` names, which
    /// the record holds already.
    #[must_use]
    pub fn with_settled(mut self, settled: BTreeSet<usize>) -> Self {
        self.matched.extend(settled);
        self
    }

    /// Returns this ingest also passing over the entries `settled` names, which
    /// the record holds already, and changing the results `corrected` names in
    /// the compositions they stand in.
    #[must_use]
    pub fn with_results(
        mut self,
        settled: BTreeSet<usize>,
        corrected: BTreeMap<usize, (Update, nodes::Correction)>,
    ) -> Self {
        self = self.with_settled(settled);
        for (position, (update, correction)) in corrected {
            self.updates.insert(position, update);
            self.corrections.insert(position, correction);
        }
        self
    }

    /// Returns this ingest keeping `contents` as they were written, each in the
    /// `FEEDER_AUDIT` of the composition its Bundle entry becomes.
    #[must_use]
    pub fn with_original_contents(mut self, contents: BTreeMap<usize, OriginalContent>) -> Self {
        self.original_contents = contents;
        self
    }

    /// Returns this ingest naming `originating` as the system every composition originated in
    /// (`originating_system_audit.system_id`), with the bridge as the feeder system.
    ///
    /// The default names none, so the bridge is the originating system.
    #[must_use]
    pub fn with_originating_system(mut self, originating: Option<String>) -> Self {
        self.originating = originating;
        self
    }

    /// Returns this ingest naming `originating` as the identifiers of the item
    /// in the originating system (`originating_system_item_ids`) and `feeder`
    /// as its identifiers in the bridge (`feeder_system_item_ids`), as a face
    /// that received a message names its placer and filler numbers and its
    /// control id.
    #[must_use]
    pub fn with_item_ids(mut self, originating: Vec<ItemId>, feeder: Vec<ItemId>) -> Self {
        self.originating_items = Some(originating);
        self.feeder_items = feeder;
        self
    }

    /// Returns this ingest naming `provider`, the healthcare provider that
    /// registers the write, as the health care facility of every new composition
    /// no mapping gave one. An update keeps the facility that stands.
    #[must_use]
    pub fn with_registrar(mut self, provider: Option<Party>) -> Self {
        self.facility = provider;
        self.registered = true;
        self
    }

    /// Returns this ingest naming `composer` as the composer of every
    /// composition no mapping gave one.
    #[must_use]
    pub fn with_composer(mut self, composer: Composer) -> Self {
        self.composer = Some(composer);
        self
    }

    /// Returns this ingest naming, in the place of what it names for all, what
    /// `attributions` holds for a Bundle entry by its `fullUrl`.
    #[must_use]
    pub fn with_attributions(mut self, attributions: BTreeMap<String, Attribution>) -> Self {
        self.attributions = attributions;
        self
    }

    /// Returns this ingest counting every unit its programs refuse to map in
    /// `usage`, the window the server's usage report takes.
    #[must_use]
    pub const fn with_usage(mut self, usage: &'a Window) -> Self {
        self.usage = Some(usage);
        self
    }

    /// Returns this ingest counting each unit it maps or refuses in `traffic`
    /// as the FHIR facade's.
    #[must_use]
    pub const fn with_traffic(mut self, traffic: &'a crate::traffic::Traffic) -> Self {
        self.traffic = Some(traffic);
        self
    }

    /// Returns this ingest keeping each write the mapping refuses in the
    /// failures `queue` as the FHIR facade's.
    #[must_use]
    pub const fn with_failures(mut self, queue: &'a crate::failures::queue::Queue) -> Self {
        self.failures = Some(queue);
        self
    }

    /// Returns this ingest counting nothing and keeping no refusal in a queue.
    #[must_use]
    pub const fn uncounted(mut self) -> Self {
        self.usage = None;
        self.traffic = None;
        self.failures = None;
        self
    }

    /// Returns this ingest translating every `conceptmap` code through
    /// `translator`.
    #[must_use]
    pub const fn with_translator(mut self, translator: &'a Translator) -> Self {
        self.translator = translator;
        self
    }

    /// Returns this ingest with `references` as the source a `reference`
    /// mapping reads a resource the request does not carry from.
    #[must_use]
    pub fn with_references(mut self, references: &'a dyn ReferenceSource) -> Self {
        self.references = references;
        self
    }

    /// Returns this ingest resolving every party reference through
    /// `demographics`.
    ///
    /// The default resolves none, so a party reference refuses the unit.
    #[must_use]
    pub fn with_demographics(mut self, demographics: &'a dyn Demographics) -> Self {
        self.demographics = demographics;
        self
    }

    /// Returns the CDR client this ingest calls through.
    #[must_use]
    pub const fn client(&self) -> &CdrClient {
        &self.client
    }
}

#[cfg(test)]
mod tests {
    use super::{Provenance, Refused};
    use crate::facade::outcome::{Issue, IssueType};
    use crate::facade::status;
    use crate::identity::message::{MessageKey, MessageSender};
    use fhir_types::codec::Value;
    use fhirconnect::engine::origin::{MessageControlId, MessageType, SourceItem};
    use http::StatusCode;

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn each_resource_names_the_resource_it_maps() {
        let document = Value::from_serde_json(serde_json::json!({
            "resourceType": "Observation",
            "id": "obs-1"
        }));
        let source = Provenance::EachResource
            .source_for(&document)
            .expect("a resource names its type");
        assert_eq!("Observation", source.resource_type());
        assert_eq!(Some("obs-1"), source.id());
    }

    #[test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn a_given_item_is_named_whatever_the_resource() {
        let document = Value::from_serde_json(serde_json::json!({
            "resourceType": "Observation",
            "id": "obs-1"
        }));
        let item = SourceItem::message(
            MessageControlId::new("MSG-0001").expect("a non-empty control id"),
            MessageType::new("ORU^R01").expect("a non-empty message type"),
        );
        let sender = MessageSender {
            application: "LAB",
            facility: "NORTHLAB",
            device: None,
        };
        let key = MessageKey::new("ORU^R01", sender, "MSG-0001", &[1]).expect("a legal key");
        assert_eq!(
            Some(item.clone()),
            Provenance::Message { item, key }.source_for(&document)
        );
    }

    #[test]
    fn a_status_table_answer_keeps_its_entity_tag_and_its_issue() {
        let answer = status::Answer::new(status::PRECONDITION_FAILED, String::from("stale"))
            .with_entity_tag("2");
        let refused = Refused::of_answer(&answer);
        assert_eq!(StatusCode::PRECONDITION_FAILED, refused.status());
        assert_eq!(Some("2"), refused.entity_tag());
        assert_eq!(None, refused.challenge());
        assert_eq!(1, refused.issues().len());
    }

    #[test]
    fn a_refusal_keeps_its_issues_in_order() {
        let refused = Refused::of(
            StatusCode::UNPROCESSABLE_ENTITY,
            vec![
                Issue::error(IssueType::NotSupported),
                Issue::error(IssueType::Required),
            ],
        );
        let codes: Vec<IssueType> = refused.issues().iter().map(Issue::code).collect();
        assert_eq!(vec![IssueType::NotSupported, IssueType::Required], codes);
    }
}
