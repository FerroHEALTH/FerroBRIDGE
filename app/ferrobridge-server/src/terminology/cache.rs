// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The terminology server's answers, kept across requests under
//! `[terminology.cache]`.
//!
//! Every answer comes from the server: an entry is a successful answer the
//! server sent, kept no longer than the freshness its caching headers state
//! (RFC 9111 §4.2.1) and never longer than `max_ttl`, which is also the
//! lifetime of an answer that states none (§4.2.2). A refusal, a failed call
//! and an answer the server marked `no-store`, `no-cache` or `private` are
//! never kept. The cache holds at most `max_entries` answers and drops the
//! least recently used one to make room. No specification governs the bounds
//! or the eviction: our own design.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ferrobridge_term::freshness::Freshness;
use ferrobridge_term::request::Translation;
use ferrohealth_usage_report::window::Window;
use fhir_types::r4::operations::code_system_lookup::CodeSystemLookupResponse;
use fhir_types::r4::operations::concept_map_translate::ConceptMapTranslateResponse;

use crate::terminology::fetch::Lookup;

/// The bounds of the cache, from `[terminology.cache]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most answers the cache holds.
    pub max_entries: usize,
    /// The longest an answer is kept; zero turns the cache off.
    pub max_ttl: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 10_000,
            max_ttl: Duration::from_secs(300),
        }
    }
}

/// A `$lookup` answer: the details, `None` for a code the server does not
/// know.
#[derive(Debug, Clone)]
pub(super) struct Display(pub(super) Option<CodeSystemLookupResponse>);

/// The address of a code system a name was asked for, `None` for a name with
/// none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Address(pub(super) Option<String>);

/// One question the cache keys an answer by.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Question {
    /// A `$translate`, keyed by the whole question.
    Translate(Translation),
    /// A `$lookup`, keyed by the system, the code and the version.
    Lookup(Lookup),
    /// The address of a code system, keyed by its name.
    System(String),
    /// The names of a code system, keyed by its address.
    Names(String),
}

/// One answer the cache holds.
#[derive(Debug, Clone)]
enum Held {
    /// A `$translate` answer.
    Translate(Box<ConceptMapTranslateResponse>),
    /// A `$lookup` answer.
    Lookup(Box<Display>),
    /// The address of a code system, `None` for a name with none.
    System(Address),
    /// The names registered for a code system.
    Names(Vec<String>),
}

/// One entry: the answer, when it stops being fresh, and when it was last
/// used.
#[derive(Debug)]
struct Entry {
    held: Held,
    expires: Instant,
    used: u64,
}

/// The entries, with their use order.
#[derive(Debug, Default)]
struct Entries {
    by_question: BTreeMap<Question, Entry>,
    by_use: BTreeMap<u64, Question>,
    tick: u64,
}

impl Entries {
    /// Returns the next use tick.
    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.saturating_add(1);
        self.tick
    }

    /// Removes the entry for `question`.
    fn remove(&mut self, question: &Question) {
        if let Some(entry) = self.by_question.remove(question) {
            self.by_use.remove(&entry.used);
        }
    }
}

/// The answers of the terminology server, shared by every request.
#[derive(Debug)]
pub struct Cache {
    limits: Limits,
    entries: Mutex<Entries>,
    hits: AtomicU64,
    misses: AtomicU64,
    usage: Option<Arc<Window>>,
}

impl Cache {
    /// Returns a cache within `limits` that counts its hits and misses in
    /// `usage`, `None` when `limits` turn it off.
    #[must_use]
    pub fn new(limits: Limits, usage: Option<Arc<Window>>) -> Option<Self> {
        (limits.max_entries > 0 && !limits.max_ttl.is_zero()).then(|| Self {
            limits,
            entries: Mutex::new(Entries::default()),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            usage,
        })
    }

    /// Returns how many questions the cache answered.
    #[must_use]
    pub fn hits(&self) -> u64 {
        self.hits.load(Ordering::Relaxed)
    }

    /// Returns how many questions the cache held no fresh answer for.
    #[must_use]
    pub fn misses(&self) -> u64 {
        self.misses.load(Ordering::Relaxed)
    }

    /// Returns the fresh `$translate` answer held for `translation`.
    pub(super) fn translation(
        &self,
        translation: &Translation,
        now: Instant,
    ) -> Option<ConceptMapTranslateResponse> {
        match self.get(&Question::Translate(translation.clone()), now)? {
            Held::Translate(response) => Some(*response),
            Held::Lookup(_) | Held::System(_) | Held::Names(_) => None,
        }
    }

    /// Returns the fresh `$lookup` answer held for `lookup`.
    pub(super) fn lookup(&self, lookup: &Lookup, now: Instant) -> Option<Display> {
        match self.get(&Question::Lookup(lookup.clone()), now)? {
            Held::Lookup(display) => Some(*display),
            Held::Translate(_) | Held::System(_) | Held::Names(_) => None,
        }
    }

    /// Returns the answer held for the code system name `name`.
    pub(super) fn system_named(&self, name: &str, now: Instant) -> Option<Address> {
        match self.get(&Question::System(name.to_owned()), now)? {
            Held::System(address) => Some(address),
            Held::Translate(_) | Held::Lookup(_) | Held::Names(_) => None,
        }
    }

    /// Returns the names held for the code system of the address `uri`.
    pub(super) fn names_of(&self, uri: &str, now: Instant) -> Option<Vec<String>> {
        match self.get(&Question::Names(uri.to_owned()), now)? {
            Held::Names(names) => Some(names),
            Held::Translate(_) | Held::Lookup(_) | Held::System(_) => None,
        }
    }

    /// Keeps the `$translate` answer `response` the server sent with
    /// `freshness`.
    pub(super) fn put_translation(
        &self,
        translation: &Translation,
        response: &ConceptMapTranslateResponse,
        freshness: Freshness,
        now: Instant,
    ) {
        self.put(
            Question::Translate(translation.clone()),
            Held::Translate(Box::new(response.clone())),
            freshness,
            now,
        );
    }

    /// Keeps the `$lookup` answer `response` the server sent with
    /// `freshness`.
    pub(super) fn put_lookup(
        &self,
        lookup: &Lookup,
        response: Option<&CodeSystemLookupResponse>,
        freshness: Freshness,
        now: Instant,
    ) {
        self.put(
            Question::Lookup(lookup.clone()),
            Held::Lookup(Box::new(Display(response.cloned()))),
            freshness,
            now,
        );
    }

    /// Keeps `address`, the address the server registers for the code system
    /// name `name`, for `max_ttl`: a search answer read whole states no
    /// lifetime of its own.
    pub(super) fn put_system(&self, name: &str, address: Option<&str>, now: Instant) {
        self.put(
            Question::System(name.to_owned()),
            Held::System(Address(address.map(str::to_owned))),
            Freshness::read(http::StatusCode::OK, &http::HeaderMap::new()),
            now,
        );
    }

    /// Keeps `names`, the names the server registers for the code system of the
    /// address `uri`, as long as [`Cache::put_system`] keeps an address.
    pub(super) fn put_names(&self, uri: &str, names: &[String], now: Instant) {
        self.put(
            Question::Names(uri.to_owned()),
            Held::Names(names.to_vec()),
            Freshness::read(http::StatusCode::OK, &http::HeaderMap::new()),
            now,
        );
    }

    /// Returns the fresh answer held for `question`, counting a hit or a
    /// miss, and drops a stale one.
    fn get(&self, question: &Question, now: Instant) -> Option<Held> {
        // NOTE: no specification governs this: our own design; every entry is
        // written whole, so the map a panicking thread left behind is sound.
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let tick = entries.next_tick();
        let found = match entries.by_question.get_mut(question) {
            Some(entry) if now < entry.expires => {
                let previous = entry.used;
                entry.used = tick;
                Some((previous, entry.held.clone()))
            }
            Some(_) => {
                entries.remove(question);
                None
            }
            None => None,
        };
        let held = found.map(|(previous, held)| {
            entries.by_use.remove(&previous);
            entries.by_use.insert(tick, question.clone());
            held
        });
        drop(entries);
        if held.is_some() {
            self.hits.fetch_add(1, Ordering::Relaxed);
            if let Some(usage) = &self.usage {
                crate::usage_report::record_terminology_cache_hit(usage);
            }
        } else {
            self.misses.fetch_add(1, Ordering::Relaxed);
            if let Some(usage) = &self.usage {
                crate::usage_report::record_terminology_cache_miss(usage);
            }
        }
        held
    }

    /// Keeps `held` for `question` until its freshness or `max_ttl` ends,
    /// whichever is first, making room by dropping the least recently used
    /// entry.
    fn put(&self, question: Question, held: Held, freshness: Freshness, now: Instant) {
        if !freshness.storable() {
            return;
        }
        let lifetime = freshness.lifetime().map_or(self.limits.max_ttl, |stated| {
            stated.min(self.limits.max_ttl)
        });
        if lifetime.is_zero() {
            return;
        }
        let Some(expires) = now.checked_add(lifetime) else {
            return;
        };
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.remove(&question);
        while entries.by_question.len() >= self.limits.max_entries {
            let Some((_, oldest)) = entries.by_use.pop_first() else {
                break;
            };
            entries.by_question.remove(&oldest);
        }
        let used = entries.next_tick();
        entries.by_use.insert(used, question.clone());
        entries.by_question.insert(
            question,
            Entry {
                held,
                expires,
                used,
            },
        );
    }

    /// Returns how many answers the cache holds.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .by_question
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::{Address, Cache, Limits};
    use crate::terminology::fetch::Lookup;
    use ferrobridge_term::freshness::Freshness;
    use fhir_types::r4::operations::code_system_lookup::CodeSystemLookupResponse;
    use std::time::{Duration, Instant};

    fn lookup(code: &str) -> Lookup {
        Lookup {
            system: String::from("http://example.org/fhir/CodeSystem/synthetic"),
            code: code.to_owned(),
            version: None,
        }
    }

    fn answer() -> CodeSystemLookupResponse {
        CodeSystemLookupResponse::default()
    }

    fn cache(max_entries: usize, max_ttl: u64) -> Cache {
        Cache::new(
            Limits {
                max_entries,
                max_ttl: Duration::from_secs(max_ttl),
            },
            None,
        )
        .expect("the limits turn the cache on")
    }

    #[test]
    fn a_zero_bound_turns_the_cache_off() {
        let off = |max_entries, max_ttl| {
            Cache::new(
                Limits {
                    max_entries,
                    max_ttl: Duration::from_secs(max_ttl),
                },
                None,
            )
            .is_none()
        };
        assert!(off(0, 300) && off(10, 0));
    }

    #[test]
    fn an_answer_not_storable_is_never_kept() {
        let cache = cache(10, 300);
        let now = Instant::now();
        cache.put_lookup(
            &lookup("A"),
            Some(&answer()),
            Freshness::not_storable(),
            now,
        );
        assert_eq!(0, cache.len());
        assert!(cache.lookup(&lookup("A"), now).is_none());
        assert_eq!((0, 1), (cache.hits(), cache.misses()));
    }

    #[test]
    fn max_ttl_bounds_an_answer_with_no_stated_lifetime() {
        let cache = cache(10, 300);
        let now = Instant::now();
        let unstated = Freshness::read(http::StatusCode::OK, &http::HeaderMap::new());
        cache.put_lookup(&lookup("A"), Some(&answer()), unstated, now);
        assert!(
            cache
                .lookup(&lookup("A"), now + Duration::from_secs(299))
                .is_some()
        );
        assert!(
            cache
                .lookup(&lookup("A"), now + Duration::from_secs(300))
                .is_none()
        );
    }

    #[test]
    fn the_least_recently_used_answer_makes_room() {
        let cache = cache(2, 300);
        let now = Instant::now();
        let fresh = stated(60);
        cache.put_lookup(&lookup("A"), Some(&answer()), fresh, now);
        cache.put_lookup(&lookup("B"), Some(&answer()), fresh, now);
        assert!(cache.lookup(&lookup("A"), now).is_some());
        cache.put_lookup(&lookup("C"), Some(&answer()), fresh, now);
        assert_eq!(2, cache.len());
        assert!(
            cache.lookup(&lookup("B"), now).is_none(),
            "B was used least"
        );
        assert!(cache.lookup(&lookup("A"), now).is_some());
        assert!(cache.lookup(&lookup("C"), now).is_some());
    }

    #[test]
    fn an_answer_is_never_served_past_its_stated_freshness_or_max_ttl() {
        let cache = cache(10, 300);
        let now = Instant::now();
        cache.put_lookup(&lookup("A"), Some(&answer()), stated(60), now);
        cache.put_lookup(&lookup("B"), Some(&answer()), stated(3_600), now);
        let at = |seconds| now + Duration::from_secs(seconds);
        assert!(cache.lookup(&lookup("A"), at(59)).is_some());
        assert!(cache.lookup(&lookup("A"), at(60)).is_none());
        assert!(cache.lookup(&lookup("B"), at(299)).is_some());
        assert!(cache.lookup(&lookup("B"), at(300)).is_none());
        assert_eq!((2, 2), (cache.hits(), cache.misses()));
    }

    #[test]
    fn a_name_with_no_address_is_an_answer_of_its_own() {
        let cache = cache(10, 300);
        let now = Instant::now();
        cache.put_system("KNOWN", Some("http://example.org/known"), now);
        cache.put_system("UNKNOWN", None, now);
        assert_eq!(
            Some(Address(Some(String::from("http://example.org/known")))),
            cache.system_named("KNOWN", now)
        );
        assert_eq!(Some(Address(None)), cache.system_named("UNKNOWN", now));
        assert_eq!(None, cache.system_named("NEVER-ASKED", now));
    }

    /// Returns the freshness of a `200` answer carrying `max-age=seconds`.
    fn stated(seconds: u64) -> Freshness {
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::CACHE_CONTROL,
            http::HeaderValue::from_str(&format!("max-age={seconds}")).expect("a header value"),
        );
        Freshness::read(http::StatusCode::OK, &headers)
    }
}
