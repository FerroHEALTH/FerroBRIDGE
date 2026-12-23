// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console over invented data, for the browser screenshots and the axe
//! checks CI runs (`tests/e2e`): the testkit's OpenID Provider signs every
//! browser in, and a `wiremock` bridge answers each page with a fixture.
//! Every name and address is invented. It listens on [`ORIGIN`].
#![expect(
    clippy::print_stderr,
    reason = "an example reports why it could not start on its standard error"
)]

mod audit;
mod change_feed;
mod connections;
mod failures;
mod hl7v2;
mod mappings;
mod overview;
mod runs;
mod settings;
mod templates;
mod test_pages;

use std::collections::BTreeMap;
use std::process::ExitCode;

use app::bridge::Bridge;
use app::config::Config;
use app::sign_in::sign_in;
use ferrobridge_testkit::oidc::Provider;
use ferrohealth_session::clock::Clock;
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::failures::{DISMISSED, EveryOneDone, OPEN, RESOLVED, failure, operators, tab};
use crate::overview::{info, overview, readiness};
use crate::runs::{RUNS, run, runs};

/// The console's client id at the provider.
const CLIENT_ID: &str = "ferrobridge-console";

/// Where the console listens: CI sets `APP_URL`, `SERVER_HOST` and `SERVER_PORT` to match.
const ORIGIN: &str = "http://127.0.0.1:8000";

type Started = (
    Provider,
    MockServer,
    (
        app::config::Site,
        ferrohealth_session::routes::SignIn<app::sign_in::ConsolePages>,
        Bridge,
    ),
);

/// A stub bridge that answers only what FerroBRIDGE serves.
async fn stub() -> MockServer {
    let bridge = MockServer::start().await;
    ferrobridge_testkit::served::guard(&bridge).await;
    bridge
}

async fn start(origin: &str) -> Result<Started, Box<dyn std::error::Error>> {
    let provider = Provider::start().await?;
    provider
        .approve(CLIENT_ID, "synthetic-operator-access-token")
        .await;
    let bridge = stub().await;
    for (at, answer) in [
        (
            String::from("/health/info"),
            ResponseTemplate::new(200).set_body_json(info()),
        ),
        (
            String::from("/operator/overview"),
            ResponseTemplate::new(200).set_body_json(overview()),
        ),
        (
            String::from("/operator/etl/runs"),
            ResponseTemplate::new(200).set_body_json(runs()),
        ),
        (
            format!("/operator/etl/runs/{}", RUNS[0].0),
            ResponseTemplate::new(200).set_body_json(run()),
        ),
        (
            String::from("/operator/failures"),
            ResponseTemplate::new(200).set_body_json(tab(&OPEN)),
        ),
        (
            format!("/operator/failures/{}", OPEN[0].0),
            ResponseTemplate::new(200).set_body_json(failure()),
        ),
        (
            String::from("/operator/operators"),
            ResponseTemplate::new(200).set_body_json(operators()),
        ),
        (
            String::from("/operator/readiness"),
            ResponseTemplate::new(200).set_body_json(readiness()),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(at.as_str()))
            .respond_with(answer)
            .mount(&bridge)
            .await;
    }
    audit::mount(&bridge).await;
    connections::mount(&bridge).await;
    hl7v2::mount(&bridge).await;
    change_feed::mount(&bridge).await;
    mappings::mount(&bridge).await;
    templates::mount(&bridge).await;
    settings::mount(&bridge).await;
    test_pages::mount(&bridge).await;
    for (state, fixtures) in [("resolved", &RESOLVED[..]), ("dismissed", &DISMISSED[..])] {
        Mock::given(method("GET"))
            .and(path("/operator/failures"))
            .and(query_param("state", state))
            .respond_with(ResponseTemplate::new(200).set_body_json(tab(fixtures)))
            .with_priority(1)
            .mount(&bridge)
            .await;
    }
    for action in ["retry", "dismiss", "assign"] {
        Mock::given(method("POST"))
            .and(path(format!("/operator/failures/{action}")))
            .respond_with(EveryOneDone)
            .mount(&bridge)
            .await;
    }
    Mock::given(method("POST"))
        .and(path_regex(r"^/operator/failures/[0-9]+/notes$"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&bridge)
        .await;
    let text = format!(
        "[site]\norganisation = \"Acme Hospital\"\n\
         products = [{{ id = \"ferroterm\", name = \"FerroTERM\", url = \"https://term.acme.example/\" }}]\n\n\
         [bridge]\nbase_url = \"{server}\"\n\n\
         [session]\nsecure_cookie = false\n\n\
         [oidc]\nissuer = \"{issuer}\"\n\
         authorization_endpoint = \"{authorization}\"\n\
         token_endpoint = \"{token}\"\n\
         jwks_uri = \"{jwks}\"\n\
         end_session_endpoint = \"{end}\"\n\
         client_id = \"{CLIENT_ID}\"\n\
         redirect_uri = \"{origin}/auth/callback\"\n\
         post_logout_redirect_uri = \"{origin}/signed-out\"\n",
        server = bridge.uri(),
        issuer = provider.issuer(),
        authorization = provider.authorization_endpoint(),
        token = provider.token_endpoint(),
        jwks = provider.jwks_uri(),
        end = provider.end_session_endpoint(),
    );
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve()?;
    let sign_in = sign_in(&settings, Clock::system()).await?;
    let parts = (settings.site, sign_in, Bridge::new(&settings.bridge)?);
    Ok((provider, bridge, parts))
}

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("the runtime could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    // The provider and the bridge live on `runtime` for as long as the console runs.
    let (_provider, _bridge, (site, sign_in, bridge)) = match runtime.block_on(start(ORIGIN)) {
        Ok(started) => started,
        Err(error) => {
            eprintln!("the fixtures could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    app::console::install_tls_provider();
    app::console::configure(site, sign_in, bridge).run()
}
