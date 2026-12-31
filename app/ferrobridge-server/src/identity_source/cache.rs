// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The replica's cache of the pseudonyms the identity source answered.
//!
//! An answer changes when the identity source merges, unmerges, links or
//! deletes a patient: after a merge the subsumed patient's identifiers
//! resolve to the survivor's pseudonym, and after an unmerge each resolves
//! to its own person again (`PIXm` 3.1.0 §2:3.83.4.2.2.5). The cache
//! therefore serves only while the identity source's PMIR feed reaches this
//! deployment: the subscription's holder ([`super::subscription`]) reads its
//! status and announces it on [`PSEUDONYMS`], and every ITI-93 message the
//! receiver ([`super::feed`]) takes forgets the identifiers it names on every
//! replica, and with them each person into whom another was merged: an undone
//! merge need not name the identifiers that person was found by. While the subscription is not `active`, its status is stale, or
//! the replica's `LISTEN` session is down, every lookup asks the source, and
//! nothing cached before such a gap is served after it. An
//! entry is keyed by the HMAC of the source identifier under the state
//! store's lookup key, so no identifier value is held, and lives at most
//! `max_age` whatever the feed says. No specification governs the cache: our
//! own design.
//!
//! An entry also notes that the identity source confirmed who has the number
//! (`super::holder`), as a digest of what was stated of them. It is part of the
//! entry, so whatever drops the pseudonym drops it too. Beside it stands whom the identity
//! source named as the holder, so a pseudonym of the one who had the number before is told
//! from one of whoever has it now, also when no announcement came.

use core::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::ExposeSecret as _;
use sqlx::postgres::PgPool;

use crate::identity::cache::Bounded;
use crate::identity::person::Person;
use crate::store::listen::{Dropping, Listened, PSEUDONYMS, Subscriber};
use crate::store::seal::LookupKey;

/// The digest purpose of a source identifier.
const SOURCE: &str = "pseudonym.source";

/// The digest purpose of what is stated of a patient.
const STATED: &str = "holder.stated";

/// The digest purpose of whom the identity source names for a number.
const HOLDER: &str = "holder.named";

/// The payload prefix that forgets one source identifier.
const FORGET: &str = "forget:";

/// The payload that forgets every person into whom another was merged.
const MERGED: &str = "merged";

/// The payload that forgets every pseudonym.
const CLEAR: &str = "clear";

/// The payload prefix that announces the subscription's status.
const STATUS: &str = "status:";

/// The status code of a subscription the feed is sent to.
pub(super) const ACTIVE: &str = "active";

/// What the cache is configured to hold.
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    /// The most pseudonyms it keeps.
    pub entries: usize,
    /// The longest one pseudonym is kept.
    pub max_age: Duration,
    /// How often the subscription's holder announces its status; an
    /// announcement older than two of these is stale.
    pub status_every: Duration,
}

/// What is kept of one source identifier.
#[derive(Clone)]
struct Kept {
    /// When it was put.
    put: Instant,
    /// When the identity source was asked for it.
    asked: Instant,
    /// The person it names.
    person: Person,
    /// The digest of what was stated of the patient whom the identity source confirmed as the
    /// one who has the number, the last one alone.
    confirmed: Option<Vec<u8>>,
    /// Whom the identity source named as the holder of the number when it was asked no later than
    /// for the person, `None` while it was not.
    holder: Option<Holder>,
}

/// Whom the identity source named as the holder of a number.
#[derive(Clone)]
struct Holder {
    /// The digest of them.
    named: Vec<u8>,
    /// When that was noted, with both answers in.
    noted: Instant,
    /// Whether the identity source named the same person when it was asked after that.
    is_same_again: bool,
}

impl Kept {
    /// Returns `person`, for whom the identity source was asked at `asked`.
    fn new(person: Person, asked: Instant) -> Self {
        Self {
            put: Instant::now(),
            asked,
            person,
            confirmed: None,
            holder: None,
        }
    }
}

/// Where the cache stood when the identity source was asked something.
#[derive(Debug, Clone, Copy)]
pub(super) struct Since {
    /// The changes counted until then.
    pub(super) changes: u64,
    /// When that was.
    at: Instant,
}

/// The entries and the subscription's gate, which the `LISTEN` session's
/// notifications reach.
struct Shared {
    /// Each source identifier's digest to what is kept of it.
    entries: Bounded<Vec<u8>, Kept>,
    /// As `entries`, those of the persons into whom another was merged.
    merged: Bounded<Vec<u8>, Kept>,
    /// Until when the last `active` announcement holds; `None` while the
    /// subscription is not active or no announcement came.
    active_until: Mutex<Option<Instant>>,
    /// How long one `active` announcement holds.
    announcement: Duration,
    /// The pool the subscription's row is read from after a reconnect.
    pool: PgPool,
    /// How many times an entry was forgotten or the cache emptied, so an
    /// answer asked for before a change is never cached after it.
    changes: AtomicU64,
}

impl Shared {
    /// Returns the gate, whatever a panicking holder left: it is one value.
    fn gate(&self) -> std::sync::MutexGuard<'_, Option<Instant>> {
        self.active_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds the gate open for one announcement when `status` is `active`,
    /// and closes it otherwise; every entry is dropped unless the gate was
    /// open and stays open, since a feed message may have been missed while
    /// it was closed.
    fn announced(&self, status: &str) {
        let until = (status == ACTIVE)
            .then(|| Instant::now().checked_add(self.announcement))
            .flatten();
        let held = {
            let mut gate = self.gate();
            let held = until.is_some() && gate.is_some_and(|open| Instant::now() < open);
            *gate = until;
            held
        };
        if !held {
            self.clear();
        }
    }

    /// Whether an `active` announcement still holds.
    fn active(&self) -> bool {
        self.gate().is_some_and(|until| Instant::now() < until)
    }

    /// Counts one change.
    fn changed(&self) {
        self.changes.fetch_add(1, Ordering::AcqRel);
    }

    /// Drops every entry.
    fn clear(&self) {
        self.changed();
        self.entries.clear();
        self.merged.clear();
    }

    /// Drops the entry of every person into whom another was merged.
    fn drop_merged(&self) {
        self.changed();
        self.merged.clear();
    }

    /// Drops the entry of `digest`.
    fn drop_digest(&self, digest: &[u8]) {
        self.changed();
        let digest = digest.to_vec();
        self.entries.remove(&digest);
        self.merged.remove(&digest);
    }

    /// Forgets the source identifier whose digest `payload` encodes.
    fn forget(&self, payload: &str) {
        // NOTE: no specification governs this: our own design; a payload this
        // version cannot read empties the cache, the safe reading of a change.
        match URL_SAFE_NO_PAD.decode(payload) {
            Ok(digest) => self.drop_digest(&digest),
            Err(_unreadable) => self.clear(),
        }
    }
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared")
            .field("entries", &self.entries.len())
            .field("active", &self.active())
            .finish_non_exhaustive()
    }
}

impl Subscriber for Shared {
    fn notified<'a>(&'a self, payload: &'a str) -> Dropping<'a> {
        Box::pin(async move {
            if let Some(digest) = payload.strip_prefix(FORGET) {
                self.forget(digest);
            } else if let Some(status) = payload.strip_prefix(STATUS) {
                self.announced(status);
            } else if payload == MERGED {
                self.drop_merged();
            } else {
                // NOTE: no specification governs this: our own design; `clear`, and any payload
                // this version cannot read, empties the cache.
                self.clear();
            }
        })
    }

    fn reset(&self) -> Dropping<'_> {
        Box::pin(async move {
            self.clear();
            *self.gate() = None;
            match super::subscription::recorded_active(&self.pool, self.announcement).await {
                Ok(true) => self.announced(ACTIVE),
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    error = %ferrohealth_server::run::chain(&error),
                    "the PMIR subscription's status could not be read; the pseudonym cache waits for the next announcement"
                ),
            }
        })
    }
}

/// The cache of one replica.
#[derive(Clone)]
pub struct PseudonymCache {
    /// The entries and the gate.
    shared: Arc<Shared>,
    /// The listener on [`PSEUDONYMS`].
    listened: Arc<Listened>,
    /// The key a source identifier is digested under.
    lookup: LookupKey,
    /// The key what is stated of a patient is digested under, drawn at the start; without one
    /// nobody is remembered as confirmed.
    stated: Option<LookupKey>,
    /// The longest one pseudonym is kept.
    max_age: Duration,
}

impl fmt::Debug for PseudonymCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PseudonymCache")
            .field("shared", &self.shared)
            .field("max_age", &self.max_age)
            .finish_non_exhaustive()
    }
}

impl PseudonymCache {
    /// Returns an empty cache within `bounds`, keyed under `lookup`, whose
    /// subscription row and notifications go through `pool`; it serves
    /// nothing until its listener connects and the subscription is
    /// announced `active`.
    #[must_use]
    pub fn new(bounds: Bounds, lookup: LookupKey, pool: PgPool) -> Self {
        let shared = Arc::new(Shared {
            entries: Bounded::new(bounds.entries),
            merged: Bounded::new(bounds.entries),
            active_until: Mutex::new(None),
            announcement: bounds.status_every.saturating_mul(2),
            pool,
            changes: AtomicU64::new(0),
        });
        let subscriber: Arc<dyn Subscriber> = Arc::<Shared>::clone(&shared);
        let listened = Arc::new(Listened::with_subscriber(PSEUDONYMS.name(), subscriber));
        Self {
            shared,
            listened,
            lookup,
            // NOTE: no specification governs this: our own design; without a key the identity
            // source is asked about each message, as without a cache.
            stated: LookupKey::drawn().ok(),
            max_age: bounds.max_age,
        }
    }

    /// Returns the pool of the state store it announces through.
    pub(super) fn pool(&self) -> &PgPool {
        &self.shared.pool
    }

    /// Returns the listener state the replica's `LISTEN` session carries.
    #[must_use]
    pub fn listened(&self) -> Arc<Listened> {
        Arc::clone(&self.listened)
    }

    /// Whether the cache may answer: its listener is connected and the
    /// subscription's last announcement said `active` and still holds.
    #[must_use]
    pub fn serving(&self) -> bool {
        self.listened.is_listening() && self.shared.active()
    }

    /// Returns the digest `source` is keyed by.
    fn key(&self, source: &SourceIdentifier) -> Vec<u8> {
        self.digest(source.system(), source.value().expose_secret())
    }

    /// Returns the digest of the identifier `value` in `system`.
    fn digest(&self, system: &str, value: &str) -> Vec<u8> {
        self.lookup
            .digest(SOURCE, &format!("{system}\u{1f}{value}"))
    }

    /// Returns the person cached for `source`, while the cache serves
    /// and the entry is younger than `max_age`.
    #[must_use]
    pub fn get(&self, source: &SourceIdentifier) -> Option<Person> {
        self.kept(source).map(|kept| kept.person)
    }

    /// Returns what is kept of `source`, while the cache serves and the
    /// entry is younger than `max_age`.
    fn kept(&self, source: &SourceIdentifier) -> Option<Kept> {
        if !self.serving() {
            return None;
        }
        let key = self.key(source);
        let kept = self
            .shared
            .entries
            .get(&key)
            .or_else(|| self.shared.merged.get(&key))?;
        if kept.put.elapsed() < self.max_age {
            return Some(kept);
        }
        self.shared.entries.remove(&key);
        self.shared.merged.remove(&key);
        None
    }

    /// Returns what to hand `put`, `confirm` and `is_of` once the
    /// identity source has answered, read before it is asked.
    pub(super) fn since(&self) -> Since {
        Since {
            changes: self.changes(),
            at: Instant::now(),
        }
    }

    /// Returns how many times something kept was forgotten.
    #[must_use]
    pub fn changes(&self) -> u64 {
        self.shared.changes.load(Ordering::Acquire)
    }

    /// Caches `person` as the one `source` names, asked for at `since`, while the cache
    /// serves and nothing changed after that.
    pub(super) fn put(&self, since: Since, source: &SourceIdentifier, person: &Person) {
        if self.serving() {
            let entries = if person.merged().is_empty() {
                &self.shared.entries
            } else {
                &self.shared.merged
            };
            let kept = Kept::new(person.clone(), since.at);
            entries.put_if(self.key(source), kept, || self.changes() == since.changes);
        }
    }

    /// Whether the identity source confirmed that the patient of whom `stated` is said has the
    /// number `source`, while its pseudonym is kept.
    pub(super) fn is_confirmed(&self, source: &SourceIdentifier, stated: &str) -> bool {
        let confirmed = self.kept(source).and_then(|kept| kept.confirmed);
        confirmed.is_some() && confirmed == self.digest_of(stated)
    }

    /// Notes that the patient of whom `stated` is said has the number `source`, when its
    /// pseudonym is kept and nothing changed after `since`. Of a person into whom
    /// another was merged nothing is noted.
    ///
    /// The number can pass to somebody else between the two answers of one message, so nothing is
    /// noted until both were asked for again after they were in, and were the same.
    pub(super) fn confirm(&self, since: Since, source: &SourceIdentifier, stated: &str) {
        if !self.serving() {
            return;
        }
        let confirmed = self.digest_of(stated);
        self.shared.entries.amend(&self.key(source), |kept| {
            let is_twice = |holder: &Holder| holder.is_same_again && holder.noted <= since.at;
            if self.changes() == since.changes && kept.holder.as_ref().is_some_and(is_twice) {
                kept.confirmed = confirmed;
            }
        });
    }

    /// Whether the pseudonym kept of the number `source`, if one is, belongs to `holder`, whom the
    /// identity source named for it when it was asked at `since`.
    ///
    /// It does when the same holder is noted beside it. When none is, it does if it was asked for
    /// no earlier than the holder, who is noted then. An older one can be of the person before, and
    /// this replica drops it.
    pub(super) fn is_of(&self, since: Since, source: &SourceIdentifier, holder: &str) -> bool {
        let Some(kept) = self.kept(source) else {
            return true;
        };
        let named = self.digest_as(HOLDER, holder);
        if let Some(holder) = kept.holder {
            return Some(holder.named) == named;
        }
        if kept.asked < since.at {
            self.drop_unnamed(source);
            return true;
        }
        let key = self.key(source);
        for entries in [&self.shared.entries, &self.shared.merged] {
            entries.amend(&key, |kept| {
                if kept.holder.is_none() && kept.asked >= since.at {
                    kept.holder = named.clone().map(|named| Holder {
                        named,
                        noted: Instant::now(),
                        is_same_again: false,
                    });
                }
            });
        }
        true
    }

    /// Drops the pseudonym of the number `source` on this replica when nobody is noted as its
    /// holder, so that it is asked for again beside the question who has the number.
    ///
    /// It is no change of the number, so no answer that is under way is lost by it.
    pub(super) fn drop_unnamed(&self, source: &SourceIdentifier) {
        let key = self.key(source);
        for entries in [&self.shared.entries, &self.shared.merged] {
            if entries.get(&key).is_some_and(|kept| kept.holder.is_none()) {
                entries.remove(&key);
            }
        }
    }

    /// Whether the pseudonym of the number `source` is kept with its holder, and was not asked for
    /// again since.
    pub(super) fn is_named_once(&self, source: &SourceIdentifier) -> bool {
        let holder = self.kept(source).and_then(|kept| kept.holder);
        holder.is_some_and(|holder| !holder.is_same_again)
    }

    /// Whether `person`, whom the identity source named for the number `source` when it was asked
    /// again at `since`, is the one kept of it, if one is. What is noted beside them stays.
    pub(super) fn is_same_again(
        &self,
        since: Since,
        source: &SourceIdentifier,
        person: &Person,
    ) -> bool {
        if self.kept(source).is_some_and(|kept| kept.person != *person) {
            return false;
        }
        let key = self.key(source);
        for entries in [&self.shared.entries, &self.shared.merged] {
            entries.amend(&key, |kept| {
                if let Some(holder) = &mut kept.holder {
                    holder.is_same_again |= holder.noted <= since.at;
                }
            });
        }
        true
    }

    /// Drops the pseudonym of the number `source` on this replica. It is no change of the number,
    /// as in [`PseudonymCache::drop_unnamed`].
    pub(super) fn drop_here(&self, source: &SourceIdentifier) {
        let key = self.key(source);
        self.shared.entries.remove(&key);
        self.shared.merged.remove(&key);
    }

    /// Returns the digest of what is `stated` of a patient.
    fn digest_of(&self, stated: &str) -> Option<Vec<u8>> {
        self.digest_as(STATED, stated)
    }

    /// Returns the digest of `text` for `purpose`, under the key drawn at the start.
    fn digest_as(&self, purpose: &str, text: &str) -> Option<Vec<u8>> {
        Some(self.stated.as_ref()?.digest(purpose, text))
    }

    /// Forgets the identifiers each `(system, value)` names, and every person
    /// into whom another was merged, on this replica at once and on every
    /// other through [`PSEUDONYMS`].
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the notification cannot be sent; this
    /// replica has forgotten them already.
    pub async fn forget<'a>(
        &self,
        identifiers: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<(), sqlx::Error> {
        self.shared.drop_merged();
        let payloads: Vec<String> = identifiers
            .into_iter()
            .map(|(system, value)| {
                let digest = self.digest(system, value);
                self.shared.drop_digest(&digest);
                format!("{FORGET}{}", URL_SAFE_NO_PAD.encode(digest))
            })
            .chain(std::iter::once(String::from(MERGED)))
            .collect();
        let mut connection = self.shared.pool.acquire().await?;
        for payload in &payloads {
            PSEUDONYMS.notify(&mut connection, payload).await?;
        }
        Ok(())
    }

    /// Forgets every pseudonym on this replica at once and on every other
    /// through [`PSEUDONYMS`].
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the notification cannot be sent; this
    /// replica has forgotten them already.
    pub async fn forget_all(&self) -> Result<(), sqlx::Error> {
        self.shared.clear();
        let mut connection = self.shared.pool.acquire().await?;
        PSEUDONYMS.notify(&mut connection, CLEAR).await
    }

    /// Announces the subscription's `status` to every replica.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the notification cannot be sent.
    pub(super) async fn announce(&self, status: &str) -> Result<(), sqlx::Error> {
        self.shared.announced(status);
        let mut connection = self.shared.pool.acquire().await?;
        PSEUDONYMS
            .notify(&mut connection, &format!("{STATUS}{status}"))
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{ACTIVE, Bounds, Kept, PseudonymCache, Shared};
    use crate::identity::person::Person;
    use crate::store::listen::Subscriber as _;
    use crate::store::seal::{LookupKey, SealingKey};

    /// The base64 of 32 bytes of `A`, made for the tests.
    const KEY: &str = "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=";

    fn cache() -> PseudonymCache {
        let key = SealingKey::from_base64(KEY).expect("a 32-byte key");
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://bridge@127.0.0.1:1/state?sslmode=disable")
            .expect("a lazy pool");
        PseudonymCache::new(
            Bounds {
                entries: 4,
                max_age: Duration::from_secs(60),
                status_every: Duration::from_secs(30),
            },
            LookupKey::new(&key),
            pool,
        )
    }

    fn shared(cache: &PseudonymCache) -> &Shared {
        cache.shared.as_ref()
    }

    #[tokio::test]
    async fn the_gate_opens_only_on_an_active_announcement() {
        let cache = cache();
        assert!(!shared(&cache).active());
        shared(&cache).notified("status:active").await;
        assert!(shared(&cache).active());
        shared(&cache).notified("status:error").await;
        assert!(!shared(&cache).active());
    }

    #[tokio::test]
    async fn a_forget_drops_one_digest_and_an_unreadable_one_empties_the_cache() {
        let cache = cache();
        let person = Person::from(
            crate::identity::PersonId::new("urn:oid:2.999.9", "p-1").expect("a person"),
        );
        let one = cache.digest("urn:oid:2.999.1", "a");
        let two = cache.digest("urn:oid:2.999.1", "b");
        shared(&cache)
            .entries
            .put(one.clone(), Kept::new(person.clone(), Instant::now()));
        shared(&cache)
            .entries
            .put(two.clone(), Kept::new(person, Instant::now()));
        let payload = format!(
            "forget:{}",
            base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &one)
        );
        shared(&cache).notified(&payload).await;
        assert!(shared(&cache).entries.get(&one).is_none());
        assert!(shared(&cache).entries.get(&two).is_some());
        shared(&cache).notified("forget:not base64!").await;
        assert!(shared(&cache).entries.is_empty());
    }

    #[tokio::test]
    async fn an_update_forgets_whoever_another_was_merged_into() {
        let cache = cache();
        let pseudonym =
            |id: &str| crate::identity::PersonId::new("urn:oid:2.999.9", id).expect("a pseudonym");
        let (alone, survivor) = (vec![1], vec![2]);
        shared(&cache).entries.put(
            alone.clone(),
            Kept::new(Person::from(pseudonym("p-1")), Instant::now()),
        );
        shared(&cache).merged.put(
            survivor.clone(),
            Kept::new(
                Person::new(pseudonym("p-2"), [pseudonym("p-3")]),
                Instant::now(),
            ),
        );
        shared(&cache).notified("merged").await;
        assert!(shared(&cache).merged.get(&survivor).is_none());
        assert!(shared(&cache).entries.get(&alone).is_some());
    }

    #[tokio::test]
    async fn only_an_unbroken_run_of_active_announcements_keeps_the_entries() {
        let cache = cache();
        let person = Person::from(
            crate::identity::PersonId::new("urn:oid:2.999.9", "p-1").expect("a person"),
        );
        let one = cache.digest("urn:oid:2.999.1", "a");
        let put = || {
            shared(&cache)
                .entries
                .put(one.clone(), Kept::new(person.clone(), Instant::now()));
        };
        shared(&cache).announced(ACTIVE);
        put();
        shared(&cache).announced(ACTIVE);
        assert!(shared(&cache).entries.get(&one).is_some());
        shared(&cache).announced("unreachable");
        assert!(shared(&cache).entries.is_empty());
        put();
        shared(&cache).announced(ACTIVE);
        assert!(
            shared(&cache).entries.is_empty(),
            "an entry from before the gap is not served after it"
        );
    }

    #[tokio::test]
    async fn nothing_is_served_while_the_listener_is_down() {
        let cache = cache();
        shared(&cache).announced(ACTIVE);
        assert!(!cache.serving());
    }
}
