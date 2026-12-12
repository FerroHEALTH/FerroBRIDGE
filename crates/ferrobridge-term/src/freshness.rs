// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How long the server says an answer stays fresh, read from its HTTP
//! caching headers as a shared cache reads them (RFC 9111).
//!
//! A caller that keeps answers across the requests of several users is a
//! shared cache (RFC 9111 §1), so `s-maxage` comes before `max-age` and a
//! `private` answer is never kept. Only a `2xx` answer is fresh at all: no
//! specification makes a terminology refusal reusable, so none is kept (our
//! own design).

use std::time::Duration;

/// How long one answer may be reused, as its server stated it.
///
/// A [`Freshness`] that is not [`Freshness::storable`] must not be kept. A
/// storable one with no [`Freshness::lifetime`] carries no explicit
/// expiration, so a cache assigns its own heuristic one (RFC 9111 §4.2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Freshness {
    /// Whether the answer may be kept at all.
    storable: bool,
    /// The freshness left at receipt, when the server stated one.
    lifetime: Option<Duration>,
}

impl Freshness {
    /// Returns a freshness that forbids keeping the answer.
    #[must_use]
    pub const fn not_storable() -> Self {
        Self {
            storable: false,
            lifetime: None,
        }
    }

    /// Returns whether the answer may be kept.
    #[must_use]
    pub const fn storable(&self) -> bool {
        self.storable
    }

    /// Returns how long the answer stays fresh from its receipt, `None` when
    /// the server stated no expiration.
    ///
    /// The lifetime is the stated one (RFC 9111 §4.2.1) less the `Age` the
    /// answer arrived with (§4.2.3), and is zero for an answer already stale.
    #[must_use]
    pub const fn lifetime(&self) -> Option<Duration> {
        self.lifetime
    }

    /// Reads the freshness of an answer with `status` and `headers`, as a
    /// shared cache reads it: storable only for a `2xx` with no `no-store`,
    /// `no-cache` or `private`, its lifetime from `s-maxage`, `max-age` or
    /// `Expires` less `Date`, less its `Age`.
    #[cfg(feature = "client")]
    #[must_use]
    pub fn read(status: http::StatusCode, headers: &http::HeaderMap) -> Self {
        if !status.is_success() {
            return Self::not_storable();
        }
        let directives = Directives::of(headers);
        // NOTE: RFC 9111 §5.2.2.5 (no-store), §5.2.2.4 (no-cache, kept only when
        // revalidated, which this client never does) and §5.2.2.7 (private).
        if directives.no_store || directives.no_cache || directives.private {
            return Self::not_storable();
        }
        let stated = directives
            .s_maxage
            .or(directives.max_age)
            .or_else(|| expires(headers));
        // NOTE: RFC 9111 §5.1, an Age that is not a non-negative integer leaves
        // the current age unknown, so the answer is treated as stale.
        let lifetime = stated.map(|stated| match headers.get(http::header::AGE) {
            None => stated,
            Some(age) => age
                .to_str()
                .ok()
                .and_then(|text| parse_delta(text.trim()))
                .map_or(Duration::ZERO, |age| stated.saturating_sub(age)),
        });
        Self {
            storable: true,
            lifetime,
        }
    }
}

/// An answer with the freshness its server stated for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Fresh<T> {
    /// The answer.
    pub value: T,
    /// How long it stays fresh.
    pub freshness: Freshness,
}

/// The `Cache-Control` directives a shared cache reads (RFC 9111 §5.2.2).
#[cfg(feature = "client")]
#[derive(Debug, Default)]
struct Directives {
    no_store: bool,
    no_cache: bool,
    private: bool,
    max_age: Option<Duration>,
    s_maxage: Option<Duration>,
}

#[cfg(feature = "client")]
impl Directives {
    /// Reads every `Cache-Control` field line of `headers` as one list
    /// (RFC 9110 §5.3).
    fn of(headers: &http::HeaderMap) -> Self {
        let mut directives = Self::default();
        let mut seen_max_age = false;
        let mut seen_s_maxage = false;
        for value in headers.get_all(http::header::CACHE_CONTROL) {
            // NOTE: RFC 9110 §5.5, a field value that is not visible ASCII
            // carries no directive this cache can read, so it is skipped.
            let Ok(text) = value.to_str() else {
                continue;
            };
            for item in text.split(',') {
                let (name, argument) = match item.split_once('=') {
                    Some((name, argument)) => (name.trim(), Some(argument.trim())),
                    None => (item.trim(), None),
                };
                match name.to_ascii_lowercase().as_str() {
                    "no-store" => directives.no_store = true,
                    "no-cache" => directives.no_cache = true,
                    "private" => directives.private = true,
                    "max-age" => {
                        directives.max_age = Some(seconds(argument, seen_max_age));
                        seen_max_age = true;
                    }
                    "s-maxage" => {
                        directives.s_maxage = Some(seconds(argument, seen_s_maxage));
                        seen_s_maxage = true;
                    }
                    _ => {}
                }
            }
        }
        directives
    }
}

/// Returns the `delta-seconds` of a `max-age` or `s-maxage` argument.
///
/// RFC 9111 §4.2.1: a directive that repeats or carries an invalid value makes
/// the answer stale, so either reads as zero seconds.
#[cfg(feature = "client")]
fn seconds(argument: Option<&str>, repeated: bool) -> Duration {
    if repeated {
        return Duration::ZERO;
    }
    let argument = argument.map(|text| text.trim_matches('"'));
    argument.and_then(parse_delta).unwrap_or(Duration::ZERO)
}

/// Returns `text` as `delta-seconds` (RFC 9111 §1.2.2): one or more digits,
/// a value too large for the clock read as the greatest it holds.
#[cfg(feature = "client")]
fn parse_delta(text: &str) -> Option<Duration> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(Duration::from_secs(text.parse::<u64>().unwrap_or(u64::MAX)))
}

/// Returns `Expires` less `Date` (RFC 9111 §4.2.1), `None` when the answer
/// carries no `Expires`.
///
/// An `Expires` that is not an HTTP date is a time in the past (§5.3), and an
/// answer with no `Date` was generated at its receipt (RFC 9110 §6.6.1).
#[cfg(feature = "client")]
fn expires(headers: &http::HeaderMap) -> Option<Duration> {
    let parse = |name: http::HeaderName| {
        headers.get(name).map(|value| {
            value.to_str().ok().and_then(|text| {
                jiff::fmt::rfc2822::DateTimeParser::new()
                    .parse_timestamp(text.trim())
                    .ok()
            })
        })
    };
    let expires = parse(http::header::EXPIRES)?;
    let Some(expires) = expires else {
        return Some(Duration::ZERO);
    };
    let date = parse(http::header::DATE)
        .flatten()
        .unwrap_or_else(jiff::Timestamp::now);
    let lifetime = expires.duration_since(date);
    Some(Duration::try_from(lifetime).unwrap_or(Duration::ZERO))
}

#[cfg(test)]
#[cfg(feature = "client")]
mod tests {
    use super::Freshness;
    use http::{HeaderMap, HeaderValue, StatusCode};
    use std::time::Duration;

    fn of(status: StatusCode, headers: &[(&'static str, &'static str)]) -> Freshness {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.append(*name, HeaderValue::from_static(value));
        }
        Freshness::read(status, &map)
    }

    fn lifetime(headers: &[(&'static str, &'static str)]) -> Option<Duration> {
        let freshness = of(StatusCode::OK, headers);
        assert!(freshness.storable(), "{headers:?} was refused");
        freshness.lifetime()
    }

    #[test]
    fn a_refusal_and_a_forbidding_directive_are_never_kept() {
        assert!(!of(StatusCode::NOT_FOUND, &[("cache-control", "max-age=60")]).storable());
        for directive in [
            "no-store",
            "No-Cache",
            "private",
            "max-age=60, private=\"x\"",
        ] {
            assert!(
                !of(StatusCode::OK, &[("cache-control", directive)]).storable(),
                "{directive} was kept"
            );
        }
    }

    #[test]
    fn s_maxage_comes_before_max_age_and_age_is_taken_off() {
        assert_eq!(
            Some(Duration::from_secs(30)),
            lifetime(&[("cache-control", "max-age=60, s-maxage=30")])
        );
        assert_eq!(
            Some(Duration::from_secs(50)),
            lifetime(&[("cache-control", "max-age=60"), ("age", "10")])
        );
        assert_eq!(
            Some(Duration::ZERO),
            lifetime(&[("cache-control", "max-age=60"), ("age", "90")])
        );
        assert_eq!(
            Some(Duration::ZERO),
            lifetime(&[("cache-control", "max-age=60"), ("age", "soon")])
        );
    }

    #[test]
    fn a_repeated_or_invalid_max_age_is_stale() {
        assert_eq!(
            Some(Duration::ZERO),
            lifetime(&[
                ("cache-control", "max-age=60"),
                ("cache-control", "max-age=90")
            ])
        );
        assert_eq!(
            Some(Duration::ZERO),
            lifetime(&[("cache-control", "max-age=-1")])
        );
        assert_eq!(
            Some(Duration::ZERO),
            lifetime(&[("cache-control", "max-age")])
        );
    }

    #[test]
    fn expires_is_read_against_date() {
        assert_eq!(
            Some(Duration::from_secs(120)),
            lifetime(&[
                ("date", "Tue, 01 Dec 2026 10:00:00 GMT"),
                ("expires", "Tue, 01 Dec 2026 10:02:00 GMT"),
            ])
        );
        assert_eq!(Some(Duration::ZERO), lifetime(&[("expires", "0")]));
        assert_eq!(
            Some(Duration::from_secs(5)),
            lifetime(&[
                ("cache-control", "max-age=5"),
                ("date", "Tue, 01 Dec 2026 10:00:00 GMT"),
                ("expires", "Tue, 01 Dec 2026 10:02:00 GMT"),
            ])
        );
    }

    #[test]
    fn no_stated_expiration_leaves_the_lifetime_to_the_cache() {
        assert_eq!(None, lifetime(&[]));
        assert_eq!(None, lifetime(&[("cache-control", "public")]));
    }
}
