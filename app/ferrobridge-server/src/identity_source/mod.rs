// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identity source every EHR subject comes from.
//!
//! The bridge keeps no patient identity of its own. It asks the identity
//! source (a `PIXm` Manager such as `FerroPIX`) for the patient's pseudonym in
//! one domain over ITI-83 by `POST`, so the source identifier never sits in a
//! URL (`PIXm` 3.1.0 §2:3.83.4.1.2.2,
//! <https://profiles.ihe.net/ITI/PIXm/3.1.0/ITI-83.html>), and every EHR's
//! `EHR_STATUS.subject.external_ref` names that pseudonym. The inbound engine
//! also feeds it as a Patient Identity Source over ITI-104 (`PIXm` 3.1.0
//! §2:3.104). The answers may be cached ([`cache`]) while the identity
//! source's PMIR feed ([`feed`]) reaches the deployment through its
//! subscription ([`subscription`]).

pub mod cache;
pub mod day;
pub mod demographics;
pub mod domains;
pub mod feed;
pub mod holder;
pub mod index;
pub mod merged;
pub mod subscription;
mod surely;

use std::sync::Arc;
use std::time::Duration;

use fhir_types::r4::patient::Patient;
use http::StatusCode;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pdqm::PdqmClient;
use ihe_iti::pixm::PixmClient;
use ihe_iti::pixm::error::{InvalidInput, PixmError, Undecided};
use ihe_iti::pixm::identifier::{
    CrossReference, CrossReferences, SourceIdentifier, TargetIdentifier, TargetSystem,
};
use ihe_iti::pixm::source::error::SourceError as FeedError;
use ihe_iti::pixm::source::{PixmSourceClient, Receipt};
use secrecy::{ExposeSecret, SecretString};

use crate::identity::PersonId;
use crate::identity::person::Person;
use cache::PseudonymCache;
use domains::Domains;

/// The identity source, resolved from `[identity_source]`.
#[derive(Clone)]
pub struct IdentitySource {
    /// The `PIXm` Consumer bound to the identity source.
    pixm: PixmClient,
    /// The Patient Identity Source bound to the identity source.
    feed: PixmSourceClient,
    /// The Patient Demographics Consumer bound to the identity source.
    pdqm: PdqmClient,
    /// Whether a read of a patient asks if they were merged.
    asks_about_merges: bool,
    /// Whether it offers ITI-78, as the configuration says.
    offers_patient_search: bool,
    /// The domain the pseudonym is asked in.
    pseudonym_domain: TargetSystem,
    /// The domains a caller of the FHIR facade may name a patient in.
    source_domains: Arc<Domains>,
    /// How long one exchange may take.
    timeout: Duration,
    /// The cache of the answers, once the lanes start it.
    cache: Option<PseudonymCache>,
    /// What `[identity_source.cache]` configures, when it is present.
    cache_settings: Option<CacheSettings>,
}

/// What `[identity_source.cache]` resolves to.
#[derive(Clone)]
pub struct CacheSettings {
    /// What the cache holds.
    pub bounds: cache::Bounds,
    /// The deployment's subscription to the identity source's feed.
    pub subscription: subscription::Subscription,
    /// The endpoint the acknowledgements name: the channel endpoint.
    pub feed_url: String,
    /// The client ids of the access tokens the receiver admits.
    pub feed_clients: Vec<String>,
    /// The identity source's base, the Registry each ITI-93 message comes
    /// from.
    pub registry: url::Url,
    /// What records each received ITI-93 message under `[audit]`.
    pub recorder: Option<Arc<dyn ihe_atna::balp::AuditRecorder>>,
}

/// The started cache: what the lanes run and the router mounts.
#[derive(Debug, Clone)]
pub struct Running {
    /// The cache every replica's lookups read.
    pub cache: PseudonymCache,
    /// The subscription's holder, run under its lane lease.
    pub holder: subscription::Holder,
    /// What the cache was started from, which the receiver reads.
    pub settings: CacheSettings,
}

impl Running {
    /// Starts the cache `settings` configures over `store`, whose sealing
    /// keys digest every source identifier.
    ///
    /// # Errors
    /// Returns [`StartError::Unsealed`] when the store has no `[state.seal]`,
    /// and [`StartError::Lease`] when the lane's lease cannot be named.
    pub fn start(
        settings: &CacheSettings,
        store: &crate::store::Store,
    ) -> Result<Self, StartError> {
        let lookup = store.seal().ok_or(StartError::Unsealed)?.lookup().clone();
        let cache = PseudonymCache::new(settings.bounds, lookup, store.pool().clone());
        let holder =
            subscription::Holder::new(settings.subscription.clone(), cache.clone(), store)?;
        Ok(Self {
            cache,
            holder,
            settings: settings.clone(),
        })
    }
}

/// Why the cache could not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StartError {
    /// The state store has no `[state.seal]`, so no source identifier can be
    /// digested.
    #[error(
        "[identity_source.cache] needs [state.seal]: every source identifier is held as its digest"
    )]
    Unsealed,
    /// The lane's lease cannot be named.
    #[error("the PMIR subscription's lane lease cannot be named")]
    Lease(#[from] crate::store::lease::LeaseError),
}

impl std::fmt::Debug for CacheSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CacheSettings")
            .field("bounds", &self.bounds)
            .field("subscription", &self.subscription)
            .field("feed_clients", &self.feed_clients)
            .field("audited", &self.recorder.is_some())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for IdentitySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentitySource")
            .field("endpoint", &self.pixm.endpoint().as_str())
            .field("feed", &self.feed.endpoint().as_str())
            .field("demographics", &self.pdqm.endpoint().as_str())
            .field("asks_about_merges", &self.asks_about_merges)
            .field("offers_patient_search", &self.offers_patient_search)
            .field("pseudonym_domain", &self.pseudonym_domain.as_str())
            .field("source_domains", &self.source_domains)
            .field("timeout", &self.timeout)
            .field("cache", &self.cache.is_some())
            .field("cache_settings", &self.cache_settings)
            .finish()
    }
}

/// Returns the pseudonym `identifier` is in `domain`.
fn named(domain: &str, identifier: &TargetIdentifier) -> Result<PersonId, PseudonymError> {
    PersonId::new(domain, identifier.value().expose_secret()).map_err(PseudonymError::Subject)
}

/// Returns every pseudonym `found` holds in `domain`.
fn held(found: &CrossReferences, domain: &str) -> Result<Vec<PersonId>, PseudonymError> {
    found
        .in_domain(domain)
        .map(|identifier| named(domain, identifier))
        .collect()
}

/// Why a Patient names no identifier the identity source may be asked about.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SourceError {
    /// An identifier carries a value and no system.
    #[error("an identifier carries no system, so the identity source cannot be asked about it")]
    NoSystem,
    /// No identifier is in an accepted domain.
    #[error(
        "the patient carries no identifier in an accepted domain; {setting} accepts {}",
        listed(accepted)
    )]
    NotAccepted {
        /// The setting that names the accepted domains.
        setting: &'static str,
        /// The accepted domains, in order.
        accepted: Vec<String>,
    },
    /// The identifier cannot be a source identifier.
    #[error("the identifier cannot be a PIXm source identifier")]
    Invalid(#[source] InvalidInput),
}

/// Returns `accepted` as a refusal names it.
fn listed(accepted: &[String]) -> String {
    if accepted.is_empty() {
        return String::from("none");
    }
    accepted.join(", ")
}

/// Why no pseudonym was had.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PseudonymError {
    /// The identity source knows no patient by the source identifier
    /// (§2:3.83.4.2.2.2).
    #[error("the identity source knows no patient by the identifier in {system}")]
    NotFound {
        /// The source identifier's domain.
        system: String,
    },
    /// The identity source does not know the domain the patient is named in
    /// (§2:3.83.4.2.2.3).
    #[error("the identity source does not know the domain {system}")]
    DomainUnknown {
        /// The source identifier's domain.
        system: String,
    },
    /// The identity source knows the patient and holds no single identifier
    /// for them in the pseudonym domain.
    #[error("the identity source holds {count} identifiers for the patient in {domain}, never one")]
    NotOne {
        /// The pseudonym domain.
        domain: String,
        /// How many it holds.
        count: usize,
    },
    /// The identity source holds several identifiers for the patient in the
    /// pseudonym domain, and does not say which one is current.
    #[error(
        "the identity source does not say which identifier of the patient in {domain} is current"
    )]
    Undecided {
        /// The pseudonym domain.
        domain: String,
        /// How it leaves it open.
        #[source]
        source: Undecided,
    },
    /// The identity source names other pseudonyms of the patient beside the one they
    /// were named by, and marks none as old.
    #[error(
        "the identity source names other identifiers of the patient in {domain} beside this one and does not say which is current, so sending this again changes nothing: the patient index has to mark the older ones with the use `old`, or say itself who survived the merge"
    )]
    Unmarked {
        /// The pseudonym domain.
        domain: String,
    },
    /// The exchange did not end in a cross-reference.
    #[error("the identity source did not answer the pseudonym query")]
    Upstream(#[source] Box<PixmError>),
    /// The pseudonym cannot be a source identifier.
    #[error("the identity source cannot be asked about the pseudonym")]
    Unaskable(#[source] InvalidInput),
    /// The pseudonym cannot be an EHR subject.
    #[error("the pseudonym cannot be an EHR subject")]
    Subject(#[source] crate::identity::IdError),
}

impl PseudonymError {
    /// Returns whether a repeat may succeed: no answer, or an answer of
    /// `429` or `5xx`.
    #[must_use]
    pub fn transient(&self) -> bool {
        match self {
            Self::Upstream(error) => match error.as_ref() {
                PixmError::Timeout | PixmError::Transport(_) => true,
                PixmError::Rejected { status, .. } => {
                    status.is_server_error() || *status == StatusCode::TOO_MANY_REQUESTS
                }
                _ => false,
            },
            Self::NotFound { .. }
            | Self::DomainUnknown { .. }
            | Self::NotOne { .. }
            | Self::Undecided { .. }
            | Self::Unmarked { .. }
            | Self::Unaskable(_)
            | Self::Subject(_) => false,
        }
    }

    /// Returns the status the identity source answered, when it answered one
    /// ITI-83 gives no meaning to.
    #[must_use]
    pub fn upstream_status(&self) -> Option<StatusCode> {
        match self {
            Self::Upstream(error) => match error.as_ref() {
                PixmError::Rejected { status, .. } => Some(*status),
                _ => None,
            },
            _ => None,
        }
    }
}

impl IdentitySource {
    /// Returns the identity source `pixm`, `feed` and `pdqm` reach, asked by
    /// `POST` for the pseudonym in `pseudonym_domain`, fed, and asked for a
    /// patient's demographics, each within `timeout`.
    #[must_use]
    pub fn new(
        (pixm, feed, pdqm): (PixmClient, PixmSourceClient, PdqmClient),
        pseudonym_domain: TargetSystem,
        source_domains: Domains,
        timeout: Duration,
    ) -> Self {
        Self {
            pixm: pixm.invoked_by(ihe_iti::pixm::Invocation::Post),
            feed,
            pdqm,
            asks_about_merges: false,
            offers_patient_search: true,
            pseudonym_domain,
            source_domains: Arc::new(source_domains),
            timeout,
            cache: None,
            cache_settings: None,
        }
    }

    /// Returns this identity source asked, when `asked` says so, whether the
    /// patient of a read was merged.
    #[must_use]
    pub fn naming_merges(self, asked: bool) -> Self {
        Self {
            asks_about_merges: asked,
            ..self
        }
    }

    /// Returns this identity source as one that offers ITI-78 when `offers` says so. The patient of
    /// a message is compared with nobody when one that does not is asked who has a number.
    #[must_use]
    pub fn offering_patient_search(self, offers: bool) -> Self {
        Self {
            offers_patient_search: offers,
            ..self
        }
    }

    /// Returns the base ITI-78 is asked at.
    #[must_use]
    pub fn patient_search_base(&self) -> &str {
        self.pdqm.endpoint().as_str()
    }

    /// Whether the identity source offers ITI-78, as the configuration says.
    #[must_use]
    pub const fn offers_patient_search(&self) -> bool {
        self.offers_patient_search
    }

    /// Returns this identity source configured to cache its answers as
    /// `settings` says, `None` caching none.
    #[must_use]
    pub fn with_cache_settings(self, settings: Option<CacheSettings>) -> Self {
        Self {
            cache_settings: settings,
            ..self
        }
    }

    /// Returns what `[identity_source.cache]` configures, when it is present.
    #[must_use]
    pub const fn cache_settings(&self) -> Option<&CacheSettings> {
        self.cache_settings.as_ref()
    }

    /// Returns this identity source answering through `cache`.
    #[must_use]
    pub fn with_cache(self, cache: PseudonymCache) -> Self {
        Self {
            cache: Some(cache),
            ..self
        }
    }

    /// Returns this identity source recording every ITI-83 exchange through
    /// `recorder` as the `PIXm` Query Consumer audit profile fixes it, every
    /// ITI-104 exchange as the Feed Source profile does (`PIXm` 3.1.0
    /// §2:3.83.5.1.1, §2:3.104.5.1.1), every ITI-78 search as the Patient
    /// Demographics Consumer's does (`PDQm` 3.2.0 §2:3.78.5.1), every ITI-94 exchange of the
    /// cache's subscription as the Subscriber's profiles do (PMIR 1.6.0
    /// §2:3.94.5.1), and every ITI-93 message the cache's receiver takes as
    /// the Consumer's feed profile does (§2:3.93.5.1).
    #[must_use]
    pub fn audited(self, recorder: Arc<dyn ihe_atna::balp::AuditRecorder>) -> Self {
        let cache_settings = self.cache_settings.map(|settings| CacheSettings {
            subscription: subscription::Subscription {
                subscriber: settings
                    .subscription
                    .subscriber
                    .audited(Arc::clone(&recorder)),
                ..settings.subscription
            },
            recorder: Some(Arc::clone(&recorder)),
            ..settings
        });
        Self {
            pixm: self.pixm.audited(Arc::clone(&recorder)),
            feed: self.feed.audited(Arc::clone(&recorder)),
            pdqm: self.pdqm.audited(recorder),
            cache_settings,
            ..self
        }
    }

    /// Feeds `patient` as the patient `local` names in its source's domain
    /// (ITI-104 Add or Revise Patient, §2:3.104.4.1), and returns what it answered, which
    /// holds its warnings.
    ///
    /// # Errors
    /// Returns the [`FeedError`] of a message not admitted or not applied.
    pub async fn feed(
        &self,
        local: &SourceIdentifier,
        patient: &Patient,
    ) -> Result<Receipt, FeedError> {
        let fed = self
            .feed
            .feed(local, patient, &OnBehalfOf::System, self.timeout)
            .await;
        // Also after a failure, since the identity source can have applied it.
        self.forget_number(local).await;
        fed.map(|fed| fed.receipt().clone())
    }

    /// Tells the identity source the patient `subsumed` names was merged into
    /// the one `survivor` names, sending `patient`, the subsumed patient
    /// (ITI-104 Resolve Duplicate Patient, §2:3.104.4.2), and returns what it answered.
    ///
    /// # Errors
    /// Returns the [`FeedError`] of a message not admitted or not applied.
    pub async fn merge(
        &self,
        (subsumed, survivor): (&SourceIdentifier, &SourceIdentifier),
        patient: &Patient,
    ) -> Result<Receipt, FeedError> {
        let fed = self
            .feed
            .resolve_duplicate(
                subsumed,
                survivor,
                patient,
                &OnBehalfOf::System,
                self.timeout,
            )
            .await;
        if let Some(cache) = &self.cache {
            // NOTE: no specification governs this: our own design; an answer kept under either
            // pseudonym is found by no number, so the merge empties the cache, as its own ITI-93
            // announcement does, and after a failure too, since it can have been applied.
            if let Err(error) = cache.forget_all().await {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a merge was forgotten on this replica and could not be announced to the others");
            }
        }
        fed.map(|fed| fed.receipt().clone())
    }

    /// Forgets every answer the replicas keep, for a patient whose record was erased:
    /// an answer is found by a number, and the record names none.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the other replicas cannot be told.
    pub async fn forget_answers(&self) -> Result<(), sqlx::Error> {
        match &self.cache {
            Some(cache) => cache.forget_all().await,
            None => Ok(()),
        }
    }

    /// Whether the bridge asks this identity source if a patient was merged.
    #[must_use]
    pub const fn asks_about_merges(&self) -> bool {
        self.asks_about_merges
    }

    /// Returns the domain every EHR subject is a pseudonym in.
    #[must_use]
    pub fn pseudonym_domain(&self) -> &str {
        self.pseudonym_domain.as_str()
    }

    /// Returns the domains a caller of the FHIR facade may name a patient in.
    #[must_use]
    pub const fn source_domains(&self) -> &Arc<Domains> {
        &self.source_domains
    }

    /// Asks the identity source for the pseudonym of the patient `source`
    /// names, on behalf of `on_behalf`, and returns the person of that EHR subject.
    ///
    /// # Errors
    /// Returns [`PseudonymError::NotFound`] when the identity source knows no
    /// such patient, [`PseudonymError::DomainUnknown`] when it does not know
    /// the domain, [`PseudonymError::NotOne`] when it holds no single
    /// pseudonym, [`PseudonymError::Upstream`] when the exchange failed, and
    /// [`PseudonymError::Subject`] when the pseudonym cannot be a subject.
    pub async fn pseudonym(
        &self,
        source: &SourceIdentifier,
        on_behalf: &OnBehalfOf,
    ) -> Result<Person, PseudonymError> {
        if let Some(found) = self.cache.as_ref().and_then(|cache| cache.get(source)) {
            return Ok(found);
        }
        // NOTE: PIXm 3.1.0 §2:3.83.4.1.2.2 leaves open whether a question about a named domain makes
        // an identifier in it; FerroPIX does, so whoever writes a record names the domain.
        let named = std::slice::from_ref(&self.pseudonym_domain);
        self.asked(source, named, on_behalf)
            .await?
            .ok_or_else(|| PseudonymError::NotOne {
                domain: self.pseudonym_domain().to_owned(),
                count: 0,
            })
    }

    /// Asks the identity source which pseudonym the patient `source` names
    /// has already, `None` for a patient who has none.
    ///
    /// The question names no domain (`targetSystem` is optional, `PIXm` 3.1.0
    /// §2:3.83.4.1.2.2), so an identity source that makes a pseudonym for
    /// whoever asks in its domain makes none for a lookup. What the answer
    /// holds of the other domains is dropped.
    ///
    /// # Errors
    /// Returns the errors of [`IdentitySource::pseudonym`], and
    /// [`PseudonymError::Undecided`] when it does not say which of several is
    /// current.
    pub async fn recorded(
        &self,
        source: &SourceIdentifier,
        on_behalf: &OnBehalfOf,
    ) -> Result<Option<Person>, PseudonymError> {
        if let Some(found) = self.cache.as_ref().and_then(|cache| cache.get(source)) {
            return Ok(Some(found));
        }
        self.asked(source, &[], on_behalf).await
    }

    /// Asks the identity source which other pseudonyms the person of
    /// `pseudonym` has.
    ///
    /// It is an ITI-83 query with the pseudonym as `sourceIdentifier` and its
    /// own domain as `targetSystem`, so it leads to no number and no other
    /// domain. The answer never repeats the identifier it was asked with
    /// (`PIXm` 3.1.0 §2:3.83.4.2.2.1), and holds no other for a person of whom
    /// it knows no merge. One it states as current, alone among the others not
    /// `old`, is taken for it, and `pseudonym` otherwise (our own design): a
    /// read covers all of them either way. A `targetId` is not read.
    ///
    /// An identity source that knows nobody by the pseudonym (§2:3.83.4.2.2.2,
    /// §2:3.83.4.2.2.5) answers a person who is [`Person::unknown`].
    ///
    /// # Errors
    /// Returns [`PseudonymError::Unaskable`] for a pseudonym that cannot be
    /// asked about, [`PseudonymError::Upstream`] when the identity source refuses
    /// the question or does not answer, and [`PseudonymError::Subject`] when one
    /// cannot be a subject.
    pub async fn person_of(
        &self,
        pseudonym: &PersonId,
        on_behalf: &OnBehalfOf,
    ) -> Result<Person, PseudonymError> {
        let source = self.source_of(pseudonym)?;
        if let Some(found) = self.cache.as_ref().and_then(|cache| cache.get(&source)) {
            return Ok(found);
        }
        self.others_of(pseudonym, &source, on_behalf).await
    }

    /// Returns `pseudonym` as the identifier the identity source is asked with.
    fn source_of(&self, pseudonym: &PersonId) -> Result<SourceIdentifier, PseudonymError> {
        let domain = self.pseudonym_domain.as_str();
        SourceIdentifier::new(domain, SecretString::from(pseudonym.id()))
            .map_err(PseudonymError::Unaskable)
    }

    /// Asks the identity source for the person of `pseudonym`, which `source` names,
    /// whatever the cache holds, and keeps the answer there.
    async fn others_of(
        &self,
        pseudonym: &PersonId,
        source: &SourceIdentifier,
        on_behalf: &OnBehalfOf,
    ) -> Result<Person, PseudonymError> {
        let domain = self.pseudonym_domain.as_str();
        let since = self.cache.as_ref().map(PseudonymCache::since);
        let targets = std::slice::from_ref(&self.pseudonym_domain);
        let answer = self
            .pixm
            .cross_reference(source, targets, on_behalf, self.timeout)
            .await
            .map_err(|error| PseudonymError::Upstream(Box::new(error)))?;
        let CrossReference::Matched(found) = answer else {
            return Ok(Person::unknown(pseudonym.clone()));
        };
        let current = match found.current_in(domain) {
            Ok(Some(other)) => named(domain, other)?,
            // NOTE: a read needs no current one, so an answer that leaves it open is no failure.
            Ok(None) | Err(_) => pseudonym.clone(),
        };
        let others = found
            .in_domain(domain)
            .map(|other| named(domain, other))
            .chain(std::iter::once(Ok(pseudonym.clone())))
            .collect::<Result<Vec<PersonId>, PseudonymError>>()?;
        let person = Person::new(current, others);
        if let (Some(cache), Some(since)) = (&self.cache, since) {
            cache.put(since, source, &person);
        }
        Ok(person)
    }

    /// Asks the identity source which pseudonym the person of `pseudonym` is written
    /// under now: their own, or after a merge the survivor's.
    ///
    /// A merge is asked about from the other side too: the current pseudonym is the
    /// one whose others are all `old`. A read covers every record of the person and
    /// needs no such answer, and a write that guesses lands in the record of the
    /// wrong one (no specification says how the current one is told: our own
    /// design). The cache is not read, since it may be as old as `max_age` when the
    /// feed of the identity source is late.
    ///
    /// # Errors
    /// Returns the errors of [`IdentitySource::person_of`],
    /// [`PseudonymError::NotFound`] when the identity source knows nobody by the
    /// pseudonym, which it says of a patient who was deleted, and
    /// [`PseudonymError::Unmarked`] when it names others and marks none as old.
    pub async fn written_under(
        &self,
        pseudonym: &PersonId,
        on_behalf: &OnBehalfOf,
    ) -> Result<Person, PseudonymError> {
        let source = self.source_of(pseudonym)?;
        let person = self.others_of(pseudonym, &source, on_behalf).await?;
        let domain = self.pseudonym_domain.as_str();
        if !person.is_known() {
            return Err(PseudonymError::NotFound {
                system: domain.to_owned(),
            });
        }
        if person.merged().is_empty() {
            return Ok(person);
        }
        let current = self.source_of(person.current())?;
        let targets = std::slice::from_ref(&self.pseudonym_domain);
        let answer = self
            .pixm
            .cross_reference(&current, targets, on_behalf, self.timeout)
            .await
            .map_err(|error| PseudonymError::Upstream(Box::new(error)))?;
        let is_current = matches!(
            answer,
            CrossReference::Matched(ref found)
                if matches!(found.current_in(domain), Err(Undecided::OnlyOld { .. }))
        );
        if is_current {
            Ok(person)
        } else {
            Err(PseudonymError::Unmarked {
                domain: domain.to_owned(),
            })
        }
    }

    /// Whether the identity source answers a question about a pseudonym in its
    /// own domain, asked with one that is made up for it: an answer that nobody
    /// has it is one.
    ///
    /// # Errors
    /// Returns the [`PseudonymError::Upstream`] of an identity source that did
    /// not answer, which says nothing of it.
    #[expect(
        clippy::disallowed_methods,
        reason = "the pseudonym is made up at random so that it names nobody, and is no key"
    )]
    pub async fn answers_about_pseudonyms(&self) -> Result<bool, PseudonymError> {
        let made_up = PersonId::new(
            self.pseudonym_domain.as_str(),
            &uuid::Uuid::new_v4().to_string(),
        )
        .map_err(PseudonymError::Subject)?;
        match self.person_of(&made_up, &OnBehalfOf::System).await {
            Ok(_answered) => Ok(true),
            Err(error) if error.transient() => Err(error),
            Err(_refused) => Ok(false),
        }
    }

    /// Asks the identity source over ITI-83 for the identifiers `source` has
    /// in `targets`, or in every domain when it is empty, and returns the
    /// person the pseudonyms among them name, whom the cache then holds.
    async fn asked(
        &self,
        source: &SourceIdentifier,
        targets: &[TargetSystem],
        on_behalf: &OnBehalfOf,
    ) -> Result<Option<Person>, PseudonymError> {
        let since = self.cache.as_ref().map(PseudonymCache::since);
        let answer = self
            .pixm
            .cross_reference(source, targets, on_behalf, self.timeout)
            .await
            .map_err(|error| match error {
                PixmError::SourceDomainNotRecognized => PseudonymError::DomainUnknown {
                    system: source.system().to_owned(),
                },
                error => PseudonymError::Upstream(Box::new(error)),
            })?;
        let CrossReference::Matched(found) = answer else {
            return Err(PseudonymError::NotFound {
                system: source.system().to_owned(),
            });
        };
        let domain = self.pseudonym_domain.as_str();
        // NOTE: no specification says how the current pseudonym is told from those of the persons
        // merged into this one (PIXm 3.1.0 §2:3.83.4.2.2.1 asks for all): `use` `old` marks the latter.
        let pseudonym = match found.current_in(domain) {
            Ok(Some(pseudonym)) => pseudonym,
            Ok(None) => return Ok(None),
            // NOTE: no specification governs this: our own design; a survivor without a pseudonym
            // is read under those of the persons merged into them, until a write asks for one.
            Err(Undecided::OnlyOld { .. }) if targets.is_empty() => {
                return Ok(Person::before_a_pseudonym(held(&found, domain)?));
            }
            Err(source) => {
                return Err(PseudonymError::Undecided {
                    domain: domain.to_owned(),
                    source,
                });
            }
        };
        let person = Person::new(named(domain, pseudonym)?, held(&found, domain)?);
        if let (Some(cache), Some(since)) = (&self.cache, since) {
            cache.put(since, source, &person);
        }
        Ok(Some(person))
    }
}
