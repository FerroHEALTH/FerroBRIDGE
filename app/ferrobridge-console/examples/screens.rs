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

use std::collections::BTreeMap;
use std::process::ExitCode;

use app::bridge::Bridge;
use app::config::Config;
use app::sign_in::sign_in;
use ferrobridge_operator_api::health::{Build, Info, Lane};
use ferrobridge_operator_api::operator::{Counts, EngineState, Omocl};
use ferrobridge_testkit::oidc::Provider;
use ferrohealth_health::document::{IndicatorState, Phase, Readiness, State};
use ferrohealth_session::clock::Clock;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The console's client id at the provider.
const CLIENT_ID: &str = "ferrobridge-console";

/// Where the console listens: CI sets `APP_URL`, `SERVER_HOST` and `SERVER_PORT` to match.
const ORIGIN: &str = "http://127.0.0.1:8000";

fn info() -> Info {
    let lane = |name: &str, enabled: bool, listen: Option<&str>| Lane {
        name: name.to_owned(),
        enabled,
        listen: listen.map(str::to_owned),
        up: listen.map(|_| true),
        plain: None,
    };
    Info {
        product: String::from("ferrobridge"),
        version: String::from("0.0.37"),
        build: Build {
            commit: String::from("0123456789abcdef0123456789abcdef01234567"),
            commit_short: String::from("0123456"),
            built_at: String::from("2026-12-18T09:00:00Z"),
            rustc: String::from("1.95.0"),
        },
        pins: Vec::new(),
        lanes: vec![
            lane("facade", true, None),
            lane("hl7v2", true, Some("0.0.0.0:2575")),
            lane("operations", true, None),
            lane("etl", true, None),
            lane("terminology", false, None),
        ],
    }
}

fn state() -> EngineState {
    EngineState {
        contexts: Vec::new(),
        templates: Vec::new(),
        omocl: Omocl {
            files: Vec::new(),
            valid: true,
        },
        counts: Counts {
            fhirconnect_files: 84,
            contexts: 31,
            programs: 31,
            templates: 22,
            omocl_files: 11,
        },
        diagnostics: Vec::new(),
    }
}

fn readiness() -> Readiness {
    let check = |name: &str, state| IndicatorState {
        name: name.to_owned(),
        state,
        detail: None,
    };
    Readiness {
        state: State::Degraded,
        phase: Phase::Serving,
        indicators: vec![
            check("cdm", State::Degraded),
            check("cdr", State::Up),
            check("identity-store", State::Up),
            check("state", State::Up),
        ],
    }
}

type Started = (
    Provider,
    MockServer,
    (
        app::config::Site,
        ferrohealth_session::routes::SignIn<app::sign_in::ConsolePages>,
        Bridge,
    ),
);

async fn start(origin: &str) -> Result<Started, Box<dyn std::error::Error>> {
    let provider = Provider::start().await?;
    provider
        .approve(CLIENT_ID, "synthetic-operator-access-token")
        .await;
    let bridge = MockServer::start().await;
    for (at, answer) in [
        (
            "/health/info",
            ResponseTemplate::new(200).set_body_json(info()),
        ),
        (
            "/operator/state",
            ResponseTemplate::new(200).set_body_json(state()),
        ),
        (
            "/operator/readiness",
            ResponseTemplate::new(200).set_body_json(readiness()),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(answer)
            .mount(&bridge)
            .await;
    }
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
