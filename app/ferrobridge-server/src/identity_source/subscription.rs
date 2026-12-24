// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The deployment's one PMIR subscription to the identity source's feed.
//!
//! One replica holds the `pmir-subscription` lane lease. Every period it
//! adopts the subscription whose location the `pmir_subscription` row
//! records, or creates one (PMIR 1.6.0 ITI-94, §2:3.94.4.1), reads its
//! status (§2:3.94.4.3), records the location and the status in that row
//! under its lease, and announces the status on
//! [`crate::store::listen::PSEUDONYMS`], so every replica's pseudonym cache
//! serves only while the feed is `active`. A status it could not read is
//! announced as `unreachable`, which closes every cache. No specification
//! governs which replica subscribes: our own design.

use std::sync::Arc;
use std::time::Duration;

use http::StatusCode;
use ihe_iti::pmir::PmirSubscriber;
use ihe_iti::pmir::error::SubscribeError;
use ihe_iti::pmir::subscription::{Subscribed, SubscriptionRequest};
use sqlx::postgres::PgPool;

use super::cache::PseudonymCache;
use crate::store::lease::{Kept, Lane, Lease, LeaseError, Term, spawn_led};

/// The lane whose lease the subscription's holder takes.
pub const LANE: &str = "pmir-subscription";

/// The status announced when the identity source could not be asked.
const UNREACHABLE: &str = "unreachable";

/// Returns whether the subscription's row says `active` and was written
/// within `within`.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(super) async fn recorded_active(pool: &PgPool, within: Duration) -> Result<bool, sqlx::Error> {
    // NOTE: no specification governs this: our own design; a period past i64
    // milliseconds is read as the longest the statement binds.
    let within = i64::try_from(within.as_millis()).unwrap_or(i64::MAX);
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pmir_subscription WHERE status = $1 \
         AND checked_at > clock_timestamp() - $2 * interval '1 millisecond')",
    )
    .bind(super::cache::ACTIVE)
    .bind(within)
    .fetch_one(pool)
    .await
}

/// Why a period could not read the subscription's status.
#[derive(Debug, thiserror::Error)]
enum Unread {
    /// The identity source did not answer the exchange.
    #[error("the identity source did not answer the subscription exchange")]
    Subscribe(#[from] SubscribeError),
    /// The recorded location could not be read.
    #[error("the subscription's recorded location could not be read")]
    Store(#[from] sqlx::Error),
}

/// The subscription a holder knows of between its periods.
#[derive(Debug, Default)]
struct Known {
    /// Where it is, once adopted or created.
    subscribed: Option<Subscribed>,
    /// Whether the `pmir_subscription` row records its location.
    recorded: bool,
}

/// The holder of the subscription, run by whichever replica holds its lease.
#[derive(Clone)]
pub struct Holder {
    /// The ITI-94 client of the identity source.
    subscriber: PmirSubscriber,
    /// The subscription this deployment asks for.
    request: SubscriptionRequest,
    /// The cache its status is announced to.
    cache: PseudonymCache,
    /// The lease on [`LANE`].
    lease: Lease,
    /// The pool the row is written through.
    pool: PgPool,
    /// How often the status is read.
    every: Duration,
    /// How long one exchange with the identity source may take.
    timeout: Duration,
}

impl std::fmt::Debug for Holder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Holder")
            .field("lane", &LANE)
            .field("every", &self.every)
            .finish_non_exhaustive()
    }
}

/// What one holder's period needs beside the lease.
#[derive(Clone)]
pub struct Subscription {
    /// The ITI-94 client of the identity source.
    pub subscriber: PmirSubscriber,
    /// The subscription this deployment asks for.
    pub request: SubscriptionRequest,
    /// How often the status is read.
    pub every: Duration,
    /// How long one exchange may take.
    pub timeout: Duration,
}

impl std::fmt::Debug for Subscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subscription")
            .field("every", &self.every)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl Holder {
    /// Returns the holder of `subscription`, announcing to `cache`, leasing
    /// [`LANE`] from `store` for three periods at a time.
    ///
    /// # Errors
    /// Returns [`LeaseError::Lane`] only for an empty lane name, which
    /// [`LANE`] is not.
    pub fn new(
        subscription: Subscription,
        cache: PseudonymCache,
        store: &crate::store::Store,
    ) -> Result<Self, LeaseError> {
        let lease = store.lease(Lane::new(LANE)?, subscription.every.saturating_mul(3));
        Ok(Self {
            subscriber: subscription.subscriber,
            request: subscription.request,
            cache,
            lease,
            pool: store.pool().clone(),
            every: subscription.every,
            timeout: subscription.timeout,
        })
    }

    /// Runs the holder on its own task every period until `stop` reads
    /// `true`, then gives the lease up.
    #[must_use]
    pub fn spawn(self, stop: &tokio::sync::watch::Receiver<bool>) -> tokio::task::JoinHandle<()> {
        let known = Arc::new(tokio::sync::Mutex::new(Known::default()));
        let lease = self.lease.clone();
        let every = self.every;
        spawn_led(lease, every, LANE, stop, move |term| {
            let holder = self.clone();
            let known = Arc::clone(&known);
            async move {
                let mut known = known.lock().await;
                holder.period(&term, &mut known).await
            }
        })
    }

    /// Reads, records and announces the subscription's status under `term`.
    async fn period(&self, term: &Term, known: &mut Known) -> Kept {
        let status = match self.status(known).await {
            Ok(status) => status,
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the PMIR subscription's status could not be read; every pseudonym cache asks the identity source");
                UNREACHABLE
            }
        };
        match self.record(term, known.subscribed.as_ref(), status).await {
            Ok(()) => known.recorded = true,
            // NOTE: PMIR 1.6.0 §2:3.94 defines no search, so a subscription no replica records
            // is never found again; it is deleted (§2:3.94.4.4) and the lane's holder announces.
            Err(LeaseError::Stale { .. }) => {
                self.withdraw(known).await;
                return Kept::Lost;
            }
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the PMIR subscription's status could not be recorded");
            }
        }
        if let Err(error) = self.cache.announce(status).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "the PMIR subscription's status could not be announced");
        }
        Kept::Held
    }

    /// Deletes the subscription `known` locates when its location was never
    /// recorded, and forgets it either way.
    async fn withdraw(&self, known: &mut Known) {
        let Known {
            subscribed,
            recorded,
        } = std::mem::take(known);
        if let (Some(subscribed), false) = (subscribed, recorded)
            && let Err(error) = self.subscriber.unsubscribe(&subscribed, self.timeout).await
        {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a PMIR subscription no replica records could not be deleted; the identity source keeps feeding it");
        }
    }

    /// Returns the status of the subscription `known` locates, adopting or
    /// creating one first when none is known.
    async fn status(&self, known: &mut Known) -> Result<&'static str, Unread> {
        let subscribed = if let Some(subscribed) = known.subscribed.take() {
            subscribed
        } else {
            let (subscribed, recorded) = self.adopt_or_create().await?;
            known.recorded = recorded;
            subscribed
        };
        match self.subscriber.status(&subscribed, self.timeout).await {
            Ok(status) => {
                known.subscribed = Some(subscribed);
                Ok(status.as_str())
            }
            // NOTE: PMIR 1.6.0 §2:3.94.4.3 and FHIR R4 http.html read: a 404 or 410 is a
            // subscription the Registry no longer holds, so the next period creates one.
            Err(SubscribeError::Rejected { status, .. })
                if status == StatusCode::NOT_FOUND || status == StatusCode::GONE =>
            {
                known.recorded = false;
                Ok(UNREACHABLE)
            }
            Err(error) => {
                known.subscribed = Some(subscribed);
                Err(error.into())
            }
        }
    }

    /// Returns the subscription whose location the row records, or a new
    /// one, with whether its location is recorded.
    async fn adopt_or_create(&self) -> Result<(Subscribed, bool), Unread> {
        // NOTE: PMIR 1.6.0 §2:3.94 defines no search, so the subscriber keeps the location
        // of what it created; a location not under the identity source's base is created anew.
        let recorded: Option<String> =
            sqlx::query_scalar("SELECT location FROM pmir_subscription WHERE location IS NOT NULL")
                .fetch_optional(&self.pool)
                .await?;
        if let Some(subscribed) =
            recorded.and_then(|location| Subscribed::at(self.subscriber.endpoint(), &location).ok())
        {
            return Ok((subscribed, true));
        }
        let created = self
            .subscriber
            .subscribe(&self.request, self.timeout)
            .await?;
        Ok((created, false))
    }

    /// Records `status` of the subscription at `location` under `term`.
    async fn record(
        &self,
        term: &Term,
        location: Option<&Subscribed>,
        status: &str,
    ) -> Result<(), LeaseError> {
        let mut transaction = self.pool.begin().await?;
        term.fence(&mut transaction).await?;
        sqlx::query(
            "INSERT INTO pmir_subscription (singleton, location, status, checked_at, generation) \
             VALUES (true, $1, $2, clock_timestamp(), $3) ON CONFLICT (singleton) DO UPDATE SET \
             location = EXCLUDED.location, status = EXCLUDED.status, \
             checked_at = EXCLUDED.checked_at, generation = EXCLUDED.generation",
        )
        .bind(location.map(|subscribed| subscribed.location().as_str()))
        .bind(status)
        .bind(term.generation().get())
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::{Holder, Kept, Known, LANE};
    use crate::identity_source::cache::{Bounds, PseudonymCache};
    use crate::store::lease::{Lane, Term};
    use crate::store::seal::{LookupKey, SealingKey};

    /// The base64 of 32 bytes of `A`, made for the tests.
    const KEY: &str = "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=";

    #[tokio::test]
    async fn a_subscription_created_under_a_lost_lease_is_deleted() {
        if !ferrobridge_testkit::containers::e2e_enabled() {
            return;
        }
        let postgres = ferrobridge_testkit::containers::postgres()
            .await
            .expect("a PostgreSQL");
        let store = crate::store::Store::open(&crate::store::Settings {
            connection: omop_cdm::connection::CdmConnection::new(postgres.url(), None)
                .expect("a connection"),
            max_connections: 4,
            acquire_timeout: Duration::from_secs(5),
            identity_copy_entries: 0,
            seal: None,
            numbers: None,
        })
        .await
        .expect("a migrated store");
        let registry = MockServer::start().await;
        let location = format!("{}/fhir/Subscription/s1", registry.uri());
        Mock::given(method("POST"))
            .and(path("/fhir/Subscription"))
            .respond_with(ResponseTemplate::new(201).insert_header("location", location.as_str()))
            .expect(1)
            .mount(&registry)
            .await;
        Mock::given(method("GET"))
            .and(path("/fhir/Subscription/s1"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&registry)
            .await;
        Mock::given(method("DELETE"))
            .and(path("/fhir/Subscription/s1"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&registry)
            .await;
        let text = format!(
            "[identity_source]\npseudonym_domain = \"urn:oid:2.999.9\"\nsource_domains = [\"urn:oid:2.999.1\"]\n\n\
             [identity_source.endpoint]\nurl = \"{}/fhir\"\n\n\
             [identity_source.cache]\nfeed_url = \"https://bridge.example.org/pmir/feed\"\nfeed_clients = [\"ferropix\"]\n\n\
             [state]\nurl = \"postgres://bridge@127.0.0.1:1/state?sslmode=disable\"\n",
            registry.uri()
        );
        let settings = crate::config::Config::from_sources(Some(&text), &BTreeMap::new())
            .expect("a configuration")
            .resolve(crate::config::Process::Job)
            .expect("resolved settings");
        let subscription = settings
            .identity_source
            .and_then(|identity| identity.cache_settings().cloned())
            .expect("the cache is configured")
            .subscription;
        let cache = PseudonymCache::new(
            Bounds {
                entries: 4,
                max_age: Duration::from_secs(60),
                status_every: Duration::from_secs(30),
            },
            LookupKey::new(&SealingKey::from_base64(KEY).expect("a 32-byte key")),
            store.pool().clone(),
        );
        let holder = Holder::new(subscription, cache, &store).expect("a holder");
        let generation = holder
            .lease
            .claim()
            .await
            .expect("a claim")
            .expect("the lane is free");
        let term = Term::new(holder.lease.clone(), generation);
        holder.lease.release(generation).await.expect("a release");
        let other = store.lease(Lane::new(LANE).expect("a lane"), Duration::from_secs(90));
        assert!(
            other.claim().await.expect("a claim").is_some(),
            "another replica takes the lane"
        );

        let mut known = Known::default();
        assert_eq!(Kept::Lost, holder.period(&term, &mut known).await);
        assert!(
            known.subscribed.is_none(),
            "the holder forgets what it withdrew"
        );
        registry.verify().await;
    }
}
