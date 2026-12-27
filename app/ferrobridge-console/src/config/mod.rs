// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console's own file: `[server]`, the proxies in front of the console,
//! `[site]`, what the frame names, `[bridge]`, the FerroBRIDGE server it is a
//! client of, and `ferrohealth-session`'s `[oidc]` and `[session]`.
//!
//! The file is the one `FERROBRIDGE_CONSOLE_CONFIG` names, with
//! `FERROBRIDGE_CONSOLE__<SECTION>__<KEY>` overrides and the `_file` rule for
//! every secret (`ferrohealth-config`). What Laravel for Rust owns (the
//! listener, `APP_KEY`, `APP_URL`, the log) is read from its own `APP_*`,
//! `SERVER_*` and `LOG_*` variables. No specification governs the shape:
//! our own design.
//!
//! ```toml
//! [server]
//! trusted_proxies = ["10.0.0.5"]
//!
//! [site]
//! organisation = "Acme Hospital"
//! profile_url = "https://smart.example.org/profile"
//! products = [{ id = "ferroterm", name = "FerroTERM", url = "https://term.example.org/" }]
//!
//! [bridge]
//! base_url = "https://bridge.example.org/"
//! timeout = "30s"
//! min_version = "1.3"
//!
//! [oidc]
//! issuer = "https://idp.example.org/realms/console"
//! client_id = "ferrobridge-console"
//! client_secret_file = "/run/secrets/oidc-client"
//! redirect_uri = "https://console.example.org/auth/callback"
//!
//! [session]
//! store = "memory"
//! idle_timeout = "30min"
//! absolute_timeout = "12h"
//! ```

pub mod error;

use std::collections::BTreeMap;
use std::time::Duration;

use ferrohealth_config::loader::Loader;
use ferrohealth_config::tls::TlsVersion;
use ferrohealth_config::units::Duration as Span;
use ferrohealth_server::client_address::TrustedProxy;
use ferrohealth_session::config::client::OidcSettings;
use ferrohealth_session::config::oidc::OidcSection;
use ferrohealth_session::config::session::{SessionSection, SessionSettings};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::config::error::Error;

/// The prefix of the console's variables: `FERROBRIDGE_CONSOLE_CONFIG` names
/// the file and `FERROBRIDGE_CONSOLE__` overrides a key.
pub const PREFIX: &str = "FERROBRIDGE_CONSOLE";

/// The console's file as written.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// `[server]`: the proxies in front of the console.
    pub server: Server,
    /// `[site]`: the organisation, the operator's profile and the products
    /// the site runs beside FerroBRIDGE.
    pub site: Site,
    /// `[bridge]`: the FerroBRIDGE server the console is a client of.
    pub bridge: Bridge,
    /// `[oidc]`: the OpenID Provider operators sign in at; without it the
    /// console offers no sign-in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oidc: Option<OidcSection>,
    /// `[session]`: the store and the lifetimes of an operator's session.
    pub session: SessionSection,
}

/// `[server]`, what the console knows of the proxy that ends its TLS.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// The proxies whose `X-Forwarded-For` and `X-Forwarded-Proto` headers are
    /// believed, each an address or a CIDR block. Empty, the headers of every
    /// request are ignored. No other forwarded header is read.
    pub trusted_proxies: Vec<TrustedProxy>,
}

/// `[site]`, which every page's frame shows. It holds no secret and no
/// identity, so it reaches the browser as written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Site {
    /// The organisation's name, under the product in the sidebar.
    pub organisation: String,
    /// The operator's profile page at FerroSMART, the user menu's Profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_url: Option<String>,
    /// The other products of the family the site runs, for the switcher.
    pub products: Vec<Sibling>,
}

/// A product of the family beside the bridge.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sibling {
    /// Its id, such as `ferroterm`.
    pub id: String,
    /// Its name, such as `FerroTERM`.
    pub name: String,
    /// Its console's address.
    pub url: String,
}

/// `[bridge]` as written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bridge {
    /// The root of the bridge's HTTP surface, under which it serves
    /// `/health`, `/fhir` and `/operator`.
    pub base_url: String,
    /// How long one call to the bridge may take.
    pub timeout: Span,
    /// The oldest TLS version a call to an `https` bridge speaks: `"1.3"`
    /// unless lowered to `"1.2"` for a bridge behind a proxy that cannot
    /// speak TLS 1.3.
    pub min_version: TlsVersion,
}

impl Default for Bridge {
    fn default() -> Self {
        Self {
            base_url: String::from("http://127.0.0.1:8080/"),
            timeout: Span::from_secs(30),
            min_version: TlsVersion::Tls13,
        }
    }
}

/// The checked settings the console runs on.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The proxies in front of the console.
    pub server: Server,
    /// What the frame names.
    pub site: Site,
    /// The FerroBRIDGE server.
    pub bridge: BridgeSettings,
    /// The session's store and lifetimes.
    pub session: SessionSettings,
    /// The provider, when one is configured.
    pub oidc: Option<OidcSettings>,
}

/// `[bridge]` checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeSettings {
    /// The bridge's root, ending in `/`.
    pub base: Url,
    /// How long one call may take.
    pub timeout: Duration,
    /// The oldest TLS version a call speaks.
    pub min_version: TlsVersion,
}

impl Config {
    /// Reads the file `FERROBRIDGE_CONSOLE_CONFIG` names and the process
    /// environment; without the variable only the defaults and the
    /// environment stand.
    ///
    /// # Errors
    /// Returns [`Error::Load`] with every refusal of the loader.
    pub fn load() -> Result<Self, Error> {
        Ok(Loader::new(PREFIX)?.load::<Self>(None)?.into_parts().0)
    }

    /// Reads `text` as the file and `environment` over it, for a test that
    /// states both.
    ///
    /// # Errors
    /// Returns [`Error::Load`] with every refusal of the loader.
    pub fn from_sources(
        text: Option<&str>,
        environment: &BTreeMap<String, String>,
    ) -> Result<Self, Error> {
        Ok(Loader::new(PREFIX)?
            .load_sources::<Self>(text, None, environment)?
            .into_parts()
            .0)
    }

    /// Checks every section into the settings the console runs on.
    ///
    /// # Errors
    /// Returns [`Error::Url`] or [`Error::UrlShape`] for a `bridge.base_url`
    /// that is not an http or https root, [`Error::Zero`] for a zero
    /// timeout, and [`Error::Session`] for a refused `[oidc]` or
    /// `[session]`.
    pub fn resolve(&self) -> Result<Settings, Error> {
        let base = base_url("bridge.base_url", &self.bridge.base_url)?;
        let timeout = match self.bridge.timeout.as_millis() {
            0 => {
                return Err(Error::Zero {
                    key: "bridge.timeout",
                });
            }
            millis => Duration::from_millis(millis),
        };
        if let Some(profile) = &self.site.profile_url {
            base_url("site.profile_url", profile)?;
        }
        for sibling in &self.site.products {
            base_url("site.products.url", &sibling.url)?;
        }
        let oidc = self
            .oidc
            .as_ref()
            .map(|oidc| {
                oidc.check_with_tls(&ferrohealth_smart::config::ServerTls)
                    .map_err(Error::from)
            })
            .transpose()?;
        Ok(Settings {
            server: self.server.clone(),
            site: self.site.clone(),
            bridge: BridgeSettings {
                base,
                timeout,
                min_version: self.bridge.min_version,
            },
            session: self.session.check()?,
            oidc,
        })
    }
}

fn base_url(key: &'static str, text: &str) -> Result<Url, Error> {
    let mut url = Url::parse(text).map_err(|source| Error::Url { key, source })?;
    let shape = |reason| Error::UrlShape { key, reason };
    if !matches!(url.scheme(), "http" | "https") {
        return Err(shape("must be an http or https URL"));
    }
    if url.host().is_none() {
        return Err(shape("must name a host"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(shape("must not carry userinfo"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(shape("must not carry a query or a fragment"));
    }
    // NOTE: RFC 3986 §5.2.3: a reference merges with the base path up to its
    // last `/`, so the base ends in one or its last segment would be dropped.
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(text: &str) -> Result<Settings, Error> {
        Config::from_sources(Some(text), &BTreeMap::new())?.resolve()
    }

    #[test]
    fn the_base_url_gains_its_closing_slash() {
        let settings = resolved("[bridge]\nbase_url = \"https://bridge.example.org/api\"\n")
            .expect("the file is valid");
        assert_eq!(
            "https://bridge.example.org/api/",
            settings.bridge.base.as_str()
        );
    }

    #[test]
    fn a_base_url_with_userinfo_is_refused() {
        let refused = resolved("[bridge]\nbase_url = \"https://a:b@bridge.example.org/\"\n");
        assert!(
            matches!(
                refused,
                Err(Error::UrlShape {
                    key: "bridge.base_url",
                    ..
                })
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn a_zero_timeout_is_refused() {
        let refused = resolved("[bridge]\ntimeout = \"0s\"\n");
        assert!(
            matches!(
                refused,
                Err(Error::Zero {
                    key: "bridge.timeout"
                })
            ),
            "{refused:?}"
        );
    }

    #[test]
    fn tls_1_2_is_taken_and_tls_1_1_is_refused() {
        let settings = resolved("[bridge]\nmin_version = \"1.2\"\n").expect("TLS 1.2 is a minimum");
        assert_eq!(TlsVersion::Tls12, settings.bridge.min_version);
        let refused =
            Config::from_sources(Some("[bridge]\nmin_version = \"1.1\"\n"), &BTreeMap::new());
        assert!(matches!(refused, Err(Error::Load(_))), "{refused:?}");
    }

    #[test]
    fn no_proxy_is_trusted_by_default_and_a_variable_names_them() {
        let settings = resolved("").expect("the defaults are valid");
        assert_eq!(Server::default(), settings.server);
        let environment = BTreeMap::from([(
            String::from("FERROBRIDGE_CONSOLE__SERVER__TRUSTED_PROXIES"),
            String::from("127.0.0.1, 10.0.0.0/8"),
        )]);
        let named = Config::from_sources(None, &environment).expect("two proxies");
        let named: Vec<String> = named
            .server
            .trusted_proxies
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(2, named.len(), "{named:?}");
    }

    #[test]
    fn an_unknown_key_is_refused() {
        let refused = Config::from_sources(Some("[bridge]\nbase = \"x\"\n"), &BTreeMap::new());
        assert!(matches!(refused, Err(Error::Load(_))), "{refused:?}");
    }
}
