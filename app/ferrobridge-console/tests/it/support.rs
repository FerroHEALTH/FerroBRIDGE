// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console a test drives: signed in at the testkit's OpenID Provider and
//! calling a `wiremock` bridge.

use std::collections::BTreeMap;
use std::error::Error;

use app::bridge::Bridge;
use app::config::Config;
use app::sign_in::sign_in;
use ferrobridge_operator_api::problem::{ABOUT_BLANK, BASE, MEDIA_TYPE};
use ferrobridge_testkit::oidc::{IdTokenClaims, Provider, TokenAnswer};
use ferrohealth_session::clock::Clock;
use laravel::Application;
use laravel::testing::{MakesHttpRequests as _, TestResponse};
use url::Url;
use wiremock::{MockServer, ResponseTemplate};

/// The form of an authorization code grant (RFC 6749 §4.1.3).
const CODE_GRANT: &str = "grant_type=authorization_code";

/// The console's client id at the test provider.
pub(crate) const CLIENT_ID: &str = "ferrobridge-console";

/// The synthetic access token every test operator signs in with.
pub(crate) const ACCESS: &str = "synthetic-operator-access-token";

/// The synthetic refresh token a test operator's sign-in leaves.
pub(crate) const REFRESH: &str = "synthetic-operator-refresh-token";

/// The session cookie of the console, `Secure` off on loopback.
pub(crate) const SESSION_COOKIE: &str = "ferrobridge_console_session";

/// A console signed in at a test provider, over a `wiremock` server.
pub(crate) struct Console {
    /// The app.
    pub(crate) app: Application,
    /// The provider.
    pub(crate) provider: Provider,
    /// The bridge.
    pub(crate) bridge: MockServer,
}

impl Console {
    /// A console whose provider and server are fresh.
    pub(crate) async fn start() -> Result<Self, Box<dyn Error>> {
        Self::start_with("").await
    }

    /// The console of [`Console::start`], its file closing with `tail`.
    pub(crate) async fn start_with(tail: &str) -> Result<Self, Box<dyn Error>> {
        let provider = Provider::start().await?;
        let bridge = MockServer::start().await;
        let text = format!(
            "[bridge]\nbase_url = \"{server}\"\n\n\
             [session]\nsecure_cookie = false\n\n\
             [oidc]\nissuer = \"{issuer}\"\n\
             authorization_endpoint = \"{authorization}\"\n\
             token_endpoint = \"{token}\"\n\
             jwks_uri = \"{jwks}\"\n\
             end_session_endpoint = \"{end}\"\n\
             client_id = \"{CLIENT_ID}\"\n\
             redirect_uri = \"http://127.0.0.1:3000/auth/callback\"\n\
             post_logout_redirect_uri = \"http://127.0.0.1:3000/signed-out\"\n\n{tail}",
            server = bridge.uri(),
            issuer = provider.issuer(),
            authorization = provider.authorization_endpoint(),
            token = provider.token_endpoint(),
            jwks = provider.jwks_uri(),
            end = provider.end_session_endpoint(),
        );
        let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve()?;
        let sign_in = sign_in(&settings, Clock::system()).await?;
        let app = app::testing::configure(
            settings.server,
            settings.site,
            sign_in,
            Bridge::new(&settings.bridge)?,
        )
        .create();
        Ok(Self {
            app,
            provider,
            bridge,
        })
    }

    /// Signs an operator in and returns the session cookie's value, with every
    /// answer of the flow for a test that inspects them.
    pub(crate) async fn sign_in(&self) -> Result<(String, Vec<TestResponse>), Box<dyn Error>> {
        let begun = self.app.get("/login?return=%2F").await;
        let location = Url::parse(begun.header("location").ok_or("a redirect")?)?;
        let query: BTreeMap<String, String> = location.query_pairs().into_owned().collect();
        let nonce = query.get("nonce").ok_or("a nonce")?;
        let state = query.get("state").ok_or("a state")?;
        let claims = IdTokenClaims::new(&self.provider.issuer(), CLIENT_ID, nonce);
        let answer = TokenAnswer {
            id_token: Some(self.provider.id_token(&claims)?),
            refresh_token: Some(REFRESH.to_owned()),
            ..TokenAnswer::bearer(ACCESS)
        };
        self.provider.answer_grant(CODE_GRANT, &answer).await?;
        let back = self
            .app
            .get(format!("/auth/callback?code=synthetic-code&state={state}"))
            .with_cookies_from(&begun)
            .await;
        let session = back.cookie(SESSION_COOKIE).ok_or("a session cookie")?;
        Ok((session, vec![begun, back]))
    }
}

/// Everything `response` carries: its status, every header and its body.
pub(crate) fn carried(response: &TestResponse) -> String {
    let headers: Vec<String> = response
        .headers()
        .iter()
        .map(|(name, value)| format!("{name}: {}", String::from_utf8_lossy(value.as_bytes())))
        .collect();
    format!(
        "{}\n{}\n{}",
        response.status(),
        headers.join("\n"),
        response.text()
    )
}

/// The book's page of problem types, one row for each with its status.
const PROBLEMS: &str = include_str!("../../../../website/book/src/operate/problems.md");

/// The refusal the bridge answers with `status` and the problem type `slug`, or
/// `about:blank` for a status that says all there is to say.
///
/// # Panics
/// Panics for a pair the book's page does not name, so no test leans on a
/// refusal the bridge never sends.
pub(crate) fn refusal(status: u16, slug: &str) -> ResponseTemplate {
    let kind = if slug == ABOUT_BLANK {
        slug.to_owned()
    } else {
        let row = format!("| [`{slug}`](#{slug}) | `{status}` |");
        assert!(
            PROBLEMS.contains(&row),
            "the bridge answers no {status} {slug}"
        );
        format!("{BASE}{slug}")
    };
    ResponseTemplate::new(status).set_body_raw(
        format!(r#"{{"type":"{kind}","title":"Refused","status":{status}}}"#),
        MEDIA_TYPE,
    )
}
