// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How the CDR client is pointed at one CDR: its base URL, its budget, and its
//! credentials, as `[cdr]` resolves them.
//!
//! No specification governs the timeout, the retry budget or the two
//! credential modes: our own design. ITS-REST 1.1.0 declares `security: []` on
//! every document and leaves authentication to the deployment.

use std::time::Duration;

use ferrohealth_smart::client::ClientCredentials;
use openehr_its::rest::client::RetryPolicy;
use secrecy::SecretString;
use url::Url;

/// How the bridge authenticates to the CDR.
#[derive(Debug, Clone)]
pub enum CdrCredentials {
    /// RFC 7617 basic authentication, presented on every call.
    Basic {
        /// The user name, which is not a secret.
        user: String,
        /// The password.
        password: SecretString,
    },
    /// A token the bridge obtains with the OAuth 2.0 client credentials grant
    /// (RFC 6749 §4.4) and renews before it expires.
    OAuth(Box<ClientCredentials>),
}

/// The longest one call to the CDR may take, `[cdr.endpoint] timeout`.
///
/// What a message holds of a document or a patient is given up five minutes after its
/// commit began, so a commit has to be over by then, a renewed credential included.
pub const LONGEST_CALL: Duration = Duration::from_mins(2);

/// Everything one [`CdrClient`](crate::cdr::CdrClient) needs about one CDR.
///
/// `base_url` is the openEHR REST API root, the path under which `/ehr`,
/// `/query` and `/definition` live; the ITS-REST 1.1.0 server template is
/// `https://{baseUrl}/v1`, so a deployment URL normally ends in `/v1`.
#[derive(Debug, Clone)]
pub struct CdrConfig {
    /// The openEHR REST API root.
    pub base_url: Url,
    /// How long one request may take, connection included.
    pub timeout: Duration,
    /// The retry budget for idempotent calls.
    pub retry: RetryPolicy,
    /// The credentials, when the deployment needs them. Every secret is a
    /// `SecretString`, so neither a `Debug` rendering of the settings nor a log
    /// line can carry it.
    pub credentials: Option<CdrCredentials>,
    /// Whether the client reaches the ITS-REST 1.1.0 Demographic API, which
    /// the release marks `x-status: DEVELOPMENT`.
    pub demographic: bool,
    /// How long opening the connection may take; `None`, only `timeout`
    /// bounds it.
    pub connect_timeout: Option<Duration>,
    /// The TLS the engine speaks, built from `[cdr.endpoint.tls]`, with the
    /// clearing that keeps the CDR cleared for revocation while it lives;
    /// `None`, the engine's own default.
    pub tls: Option<ferrohealth_smart::client::PresentedTls>,
    /// The onward lane a facade request reaches the CDR under its caller
    /// through, when `[cdr.endpoint.credentials.onward]` declares one.
    pub onward: Option<crate::cdr::onward::CdrOnward>,
    /// The issuer the CDR names a Basic user under in the committer
    /// placeholder a CONTRIBUTION states, from `[cdr] committer_issuer`.
    pub committer_issuer: Option<String>,
}

impl CdrConfig {
    /// Returns a configuration for the CDR whose REST API root is `base_url`.
    ///
    /// The timeout is 30 seconds, the retry budget is the runtime's default,
    /// no credentials are set, and the Demographic API is not reached.
    #[must_use]
    pub fn new(base_url: Url) -> Self {
        Self {
            base_url,
            timeout: Duration::from_secs(30),
            retry: RetryPolicy::default(),
            credentials: None,
            demographic: false,
            onward: None,
            committer_issuer: None,
            connect_timeout: None,
            tls: None,
        }
    }

    /// Returns this configuration bounding the opening of the connection by
    /// `connect_timeout`.
    #[must_use]
    pub const fn with_connect_timeout(mut self, connect_timeout: Option<Duration>) -> Self {
        self.connect_timeout = connect_timeout;
        self
    }

    /// Returns this configuration speaking the TLS `tls` describes.
    #[must_use]
    pub fn with_tls(mut self, tls: ferrohealth_smart::client::PresentedTls) -> Self {
        self.tls = Some(tls);
        self
    }

    /// Returns this configuration with `timeout` as its per-request budget.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Returns this configuration with `retry` as its retry budget.
    #[must_use]
    pub const fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Returns this configuration reaching the Demographic API when
    /// `demographic` is set.
    #[must_use]
    pub const fn with_demographic(mut self, demographic: bool) -> Self {
        self.demographic = demographic;
        self
    }

    /// Returns this configuration presenting `user` and `password` with RFC
    /// 7617 basic authentication on every call.
    #[must_use]
    pub fn with_basic(
        mut self,
        user: impl Into<String>,
        password: impl Into<SecretString>,
    ) -> Self {
        self.credentials = Some(CdrCredentials::Basic {
            user: user.into(),
            password: password.into(),
        });
        self
    }

    /// Returns this configuration naming a Basic user under `issuer` in the
    /// committer placeholder a CONTRIBUTION states.
    #[must_use]
    pub fn with_committer_issuer(mut self, issuer: Option<String>) -> Self {
        self.committer_issuer = issuer;
        self
    }

    /// Returns this configuration reaching the CDR under each facade caller
    /// through `onward`.
    #[must_use]
    pub fn with_onward(mut self, onward: crate::cdr::onward::CdrOnward) -> Self {
        self.onward = Some(onward);
        self
    }

    /// Returns this configuration obtaining its token with the client
    /// credentials grant `oauth` describes.
    #[must_use]
    pub fn with_oauth(mut self, oauth: ClientCredentials) -> Self {
        self.credentials = Some(CdrCredentials::OAuth(Box::new(oauth)));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::CdrConfig;
    use std::time::Duration;

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "a fixture id is non-key randomness, a random version 4 UUID"
    )]
    fn a_basic_password_is_not_in_the_debug_rendering() {
        let password = uuid::Uuid::new_v4().simple().to_string();
        let config = CdrConfig::new("http://cdr.invalid/v1".parse().expect("a valid URL"))
            .with_basic("bridge", password.as_str());
        let rendered = format!("{config:?}");
        assert!(!rendered.contains(&password));
        assert!(rendered.contains("bridge"));
        let credentials = config
            .credentials
            .as_ref()
            .expect("the credentials are set");
        assert!(!format!("{credentials:?}").contains(&password));
    }

    #[test]
    fn the_default_timeout_is_thirty_seconds() {
        let config = CdrConfig::new("http://cdr.invalid/v1".parse().expect("a valid URL"));
        assert_eq!(Duration::from_secs(30), config.timeout);
        assert_eq!(3, config.retry.max_attempts);
    }
}
