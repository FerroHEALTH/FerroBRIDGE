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
use ferrobridge_operator_api::etl::{
    Compositions, Deletions, Refusal, Run, RunKind, RunSummary, Runs, SweepMode,
};
use ferrobridge_operator_api::health::{Build, Info, Lane};
use ferrobridge_operator_api::overview::{
    Attention, AttentionKind, AttentionState, Connections, Counts, Hour, Mappings, Overview,
};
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

/// The overview of a busy day, after the canvas: records per hour for FHIR
/// and OMOP, and five things that need the operator.
fn overview() -> Overview {
    let fhir = [
        310, 280, 250, 240, 260, 300, 420, 610, 780, 820, 760, 700, 690, 730, 760, 720, 680, 640,
        560, 480, 430, 400, 380, 360,
    ];
    let omop = [
        120, 90, 80, 70, 80, 100, 180, 260, 300, 320, 290, 260, 250, 270, 300, 280, 250, 230, 210,
        180, 160, 150, 140, 130,
    ];
    let hours = fhir
        .iter()
        .zip(omop)
        .enumerate()
        .map(|(hour, (fhir, omop))| Hour {
            start: format!(
                "2026-12-{}T{:02}:00:00Z",
                if hour + 14 < 24 { 17 } else { 18 },
                (hour + 14) % 24
            ),
            fhir: *fhir,
            omop,
        })
        .collect();
    let counts = |mapped, refused| Counts {
        mapped,
        refused,
        delivered: mapped,
    };
    let item = |kind, state, subject: &str, count, since: &str, resource: &str| Attention {
        kind,
        state,
        subject: subject.to_owned(),
        count,
        since: Some(since.to_owned()),
        resource: resource.to_owned(),
    };
    Overview {
        at: String::from("2026-12-18T14:00:00Z"),
        today: counts(18_406, 7),
        yesterday: Some(counts(17_348, 10)),
        lanes: Vec::new(),
        hours,
        mappings: Mappings {
            fhirconnect: 31,
            omocl: 11,
            errors: 1,
            warnings: 2,
        },
        connections: Connections {
            up: 3,
            total: 4,
            checked: String::from("2026-12-18T13:59:20Z"),
        },
        attention: vec![
            item(
                AttentionKind::Connection,
                AttentionState::Degraded,
                "cdm",
                1,
                "2026-12-18T12:10:00Z",
                "/operator/readiness",
            ),
            item(
                AttentionKind::Mapping,
                AttentionState::Errors,
                "fhirconnect/body-temperature.yml",
                1,
                "2026-12-18T12:00:00Z",
                "/operator/mappings/fhirconnect/body-temperature.yml",
            ),
            item(
                AttentionKind::Mapping,
                AttentionState::Warnings,
                "fhirconnect/lab-result.yml",
                2,
                "2026-12-18T09:00:00Z",
                "/operator/mappings/fhirconnect/lab-result.yml",
            ),
            item(
                AttentionKind::ChangeFeed,
                AttentionState::Parked,
                "analytics",
                1,
                "2026-12-17T14:00:00Z",
                "/operator/events",
            ),
            item(
                AttentionKind::Run,
                AttentionState::Refusals,
                RUNS[0].0,
                3,
                "2026-12-18T02:14:06Z",
                &format!("/operator/etl/runs/{}", RUNS[0].0),
            ),
        ],
    }
}

/// The runs of the list, newest first: id, kind, start, finish, read,
/// rows written and refused, after the canvas.
const RUNS: [(&str, RunKind, &str, &str, u64, u64, u64); 8] = [
    (
        "5b0c2e94-6d5e-4f3a-9a51-2f0f7c1d8e11",
        RunKind::Compositions,
        "2026-12-18T02:00:00Z",
        "2026-12-18T02:14:06Z",
        5812,
        5526,
        3,
    ),
    (
        "a3d9714c-2b8e-4c07-8f6d-0e5a9b1c4d22",
        RunKind::Compositions,
        "2026-12-17T02:00:00Z",
        "2026-12-17T02:13:12Z",
        5740,
        5480,
        2,
    ),
    (
        "c71e0b5a-9f24-4d8c-a3b1-6e2f8d0c5e33",
        RunKind::Fhir,
        "2026-12-16T15:30:00Z",
        "2026-12-16T15:32:40Z",
        1210,
        1198,
        0,
    ),
    (
        "e4f8a2d6-1c3b-4e9a-b5d7-8f0a2c4e6b44",
        RunKind::Compositions,
        "2026-12-16T02:00:00Z",
        "2026-12-16T02:14:30Z",
        5902,
        5600,
        0,
    ),
    (
        "0d6b3f9e-7a1c-4b5d-9e8f-2a4c6e8b0d55",
        RunKind::Compositions,
        "2026-12-15T02:00:00Z",
        "2026-12-15T02:15:02Z",
        6011,
        5700,
        3,
    ),
    (
        "9a2c4e6b-8d0f-4a1b-8c3d-5e7f9a1b3c66",
        RunKind::Compositions,
        "2026-12-14T02:00:00Z",
        "2026-12-14T02:02:10Z",
        310,
        296,
        0,
    ),
    (
        "3e5a7c9d-1b2f-4d4e-a6b8-0c2e4a6c8e77",
        RunKind::Compositions,
        "2026-12-13T02:00:00Z",
        "2026-12-13T02:13:40Z",
        5488,
        5150,
        0,
    ),
    (
        "7c9e1a3b-5d6f-4f8a-b0c2-4e6a8c0e2a88",
        RunKind::Compositions,
        "2026-12-12T02:00:00Z",
        "2026-12-12T02:14:20Z",
        5690,
        5390,
        1,
    ),
];

fn runs() -> Runs {
    Runs {
        runs: RUNS
            .iter()
            .map(
                |&(id, kind, started, finished, read, rows, refused)| RunSummary {
                    id: id.to_owned(),
                    kind,
                    started: started.to_owned(),
                    finished: finished.to_owned(),
                    compositions: Compositions {
                        read,
                        committed: rows.min(read),
                        skipped: read - rows.min(read) - refused,
                        refused,
                    },
                    rows,
                    refusals: refused,
                    removed: 0,
                    retries: None,
                },
            )
            .collect(),
    }
}

/// The newest run whole, with its three refused records.
fn run() -> Run {
    let (id, kind, started, finished, read, _, refused) = RUNS[0];
    let refusal =
        |reason: &str, composition: &str, mapping: &str, column: &str, element: &str| Refusal {
            composition: Some(composition.to_owned()),
            mapping: Some(mapping.to_owned()),
            table: Some(String::from(if column == "condition_concept_id" {
                "condition_occurrence"
            } else {
                "measurement"
            })),
            column: Some(column.to_owned()),
            element: Some(element.to_owned()),
            reason: reason.to_owned(),
        };
    let tables = |rows: [(&str, u64); 6]| {
        rows.into_iter()
            .map(|(table, count)| (table.to_owned(), count))
            .filter(|(_, count)| *count > 0)
            .collect::<BTreeMap<String, u64>>()
    };
    Run {
        id: id.to_owned(),
        kind,
        started: started.to_owned(),
        finished: finished.to_owned(),
        compositions: Compositions {
            read,
            committed: 5526,
            skipped: 283,
            refused,
        },
        rows: tables([
            ("measurement", 3584),
            ("observation", 812),
            ("condition_occurrence", 604),
            ("drug_exposure", 390),
            ("visit_occurrence", 118),
            ("person", 18),
        ]),
        concept_zero: 41,
        refusals: vec![
            refusal(
                "a required column has no value",
                "8c1f02aa-0000-4000-8000-000000000001::bridge.acme.example::3",
                "body-temperature.omocl",
                "unit_concept_id",
                "at0004/units",
            ),
            refusal(
                "a required column has no value",
                "e07b9100-0000-4000-8000-000000000002::bridge.acme.example::1",
                "body-temperature.omocl",
                "unit_concept_id",
                "at0004/units",
            ),
            refusal(
                "the concept is not in the vocabulary",
                "41d2c3c8-0000-4000-8000-000000000003::bridge.acme.example::2",
                "diagnosis.omocl",
                "condition_concept_id",
                "at0002",
            ),
        ],
        deletions: Deletions {
            mode: SweepMode::Swept,
            checked: 1204,
            extant: 1198,
            extant_unqueried: Vec::new(),
            removed: Vec::new(),
            kept: (1..=4)
                .map(|n| format!("6f2a{n:04}-0000-4000-8000-000000000000"))
                .collect(),
            unknown: (1..=2)
                .map(|n| format!("9b4c{n:04}-0000-4000-8000-000000000000"))
                .collect(),
            rows: tables([
                ("measurement", 0),
                ("observation", 2),
                ("condition_occurrence", 1),
                ("drug_exposure", 1),
                ("visit_occurrence", 0),
                ("person", 0),
            ]),
        },
        retries: None,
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
            ResponseTemplate::new(200).set_body_raw(
                r#"{"failures":[{"id":41,"lane":"omop-etl","record":"composition 3","mapping":"omocl/body-temperature.yml","reason_code":"mapping-refused","reason":"no concept for the unit","first_seen":"2026-12-18T11:20:00Z","last_seen":"2026-12-18T13:42:00Z","tries":2,"state":"needs-mapping-change"}],"total":7,"counts":{"open":7,"resolved":12,"dismissed":3}}"#,
                "application/json",
            ),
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
