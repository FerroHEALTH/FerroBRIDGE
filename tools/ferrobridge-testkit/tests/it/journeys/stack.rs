// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The stack a journey runs against, each part on loopback: a `wiremock`
//! CDR, the test OpenID Provider, a running bridge over a synthetic mapping
//! tree with its FHIR facade, operations lane, HL7 v2 face and operator API,
//! and a running console that draws every page and calls that bridge.
//!
//! The bridge runs `ferrobridge serve`'s own run path,
//! `ferrobridge_server::boot::serve_settings`. Its mapping tree holds one
//! provisioned context and model over the testkit's diagnosis template and a
//! few of the v2-to-FHIR guide's maps for the HL7 v2 face; the console saves
//! into the state store.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;
use std::time::Duration;

use ferrobridge_server::boot::serve_settings;
use ferrobridge_server::change_feed::{ChangedVersion, Domain, Event, Position, ReaderName, Seq};
use ferrobridge_server::config::Process;
use ferrobridge_server::retry::Backoff;
use ferrobridge_testkit::oidc::Provider;
use tokio::net::TcpListener;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The console's client id at the provider.
const CLIENT_ID: &str = "ferrobridge-console";

/// The scope of the operator's access token: the operator API, and every
/// FHIR interaction the playground and the capability read call.
const SCOPE: &str = "openid __ferrobridge.operator system/*.cruds";

/// The profile the provisioned context claims.
pub(crate) const PROFILE: &str =
    "http://example.org/fhir/StructureDefinition/ferrobridge-journey-diagnose";

/// The name of the provisioned context.
pub(crate) const CONTEXT: &str = "ferrobridge_journey_diagnose.context";

/// The wire path of the provisioned model mapping.
pub(crate) const MODEL_PATH: &str = "fhirconnect/ferrobridge_journey_diagnose.yml";

/// The provisioned context mapping over the testkit's diagnosis template.
pub(crate) const CONTEXT_FILE: &str = r#"grammar: FHIRConnect/v1.0.0
type: context
metadata:
  name: ferrobridge_journey_diagnose.context
  version: 1.0.0
spec:
  system: FHIR
  version: R4
context:
  profile:
    url: "http://example.org/fhir/StructureDefinition/ferrobridge-journey-diagnose"
  template:
    id: "ferrobridge.diagnose.v1"
  archetypes:
    - "ferrobridge_journey_diagnose"
  start: "ferrobridge_journey_diagnose"
"#;

/// The provisioned model mapping: the problem name and the subject.
const MODEL_FILE: &str = r#"grammar: FHIRConnect/v1.0.0
type: model
metadata:
  name: ferrobridge_journey_diagnose
  version: 1.0.0
spec:
  system: FHIR
  version: R4
  openEhrConfig:
    archetype: openEHR-EHR-EVALUATION.problem_diagnosis.v1
  fhirConfig:
    structureDefinition: http://hl7.org/fhir/StructureDefinition/Condition

mappings:
  - name: "problemDiagnose"
    with:
      fhir: "$resource.code"
      openehr: "$archetype/data[at0001]/items[at0002]"
      type: "CODEABLECONCEPT"

  - name: "subject"
    unidirectional: "openehr->fhir"
    with:
      fhir: "$resource.subject"
    manual:
      - name: "subjectReference"
        fhir:
          - path: "reference"
            value: "Patient/synthetic-subject-0001"
"#;

/// Which lanes the bridge runs.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Lanes {
    /// Every lane: the facade, the operations and the operator API.
    All,
    /// Every lane but the operations, which `[operations] enabled = false`
    /// turns off.
    WithoutOperations,
    /// Every lane, and the events lane following the CDR's outbox feed to a
    /// broker nothing listens on, so its consumer stalls with a cause.
    WithEvents,
    /// Every lane, and the OMOP ETL over a PostgreSQL started for the stack
    /// whose run history holds two synthetic runs ([`RUN_ID`] refused one
    /// record).
    WithEtl,
}

/// The base64 of the synthetic lookup key of the stack's state store.
const LOOKUP_KEY: &str = "QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI=";

/// The base64 of the synthetic sealing key of the stack's state store.
const SEAL_KEY: &str = "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=";

/// The run the history of a [`Lanes::WithEtl`] stack holds with one refused
/// record.
pub(crate) const RUN_ID: &str = "0b6c5a3e-1d3f-4c7e-9a43-000000000001";

/// The composition query of a [`Lanes::WithEtl`] stack's `[etl]`.
const COMPOSITIONS: &str = "SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, \
    c AS composition, c/context/start_time/value AS started FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
    ORDER BY c/context/start_time/value, v/uid/value";

/// Initialises the CDM of a [`Lanes::WithEtl`] stack in `postgres`, creates
/// its bridge schema and records two synthetic runs in its history.
async fn etl_database(
    postgres: &ferrobridge_testkit::containers::Postgres,
) -> Result<(), Box<dyn Error>> {
    use ferrobridge_operator_api::etl::RunKind;
    use ferrobridge_server::etl::history;
    use ferrobridge_server::etl::report::{RefusalEntry, RunReport};

    let mut writer = omop_cdm::writer::CdmWriter::connect(
        postgres.url(),
        omop_cdm::ddl::SchemaName::new("cdm")?,
        omop_cdm::ddl::SchemaName::new("ferrobridge")?,
        omop_cdm::writer::input::PersonPolicy::CreateOnFirstSight,
    )
    .await?;
    writer.init().await?;
    let mut refused = RunReport::new(RUN_ID);
    refused.compositions.read = 3;
    refused.compositions.committed = 2;
    refused.compositions.refused = 1;
    refused.rows.insert(String::from("measurement"), 6);
    refused.rows.insert(String::from("person"), 2);
    refused.rows.insert(String::from("specimen"), 1);
    refused.refusals.push(RefusalEntry {
        composition: Some(String::from("8849182c-82ad-4088-a07f-48ead4180515")),
        version: Some(String::from(
            "8849182c-82ad-4088-a07f-48ead4180515::ferrobridge.journey::1",
        )),
        mapping: None,
        table: None,
        column: None,
        element: None,
        reason: String::from("the composition names a template the CDR does not hold"),
    });
    refused.deletions.checked = 1;
    refused
        .deletions
        .removed
        .push(String::from("7d44b88c-4199-4bad-97dc-d78268e01398"));
    refused
        .deletions
        .rows
        .insert(String::from("measurement"), 3);
    let mut clean = RunReport::new("0b6c5a3e-1d3f-4c7e-9a43-000000000002");
    clean.compositions.read = 2;
    clean.compositions.skipped = 2;
    for (report, kind, started, finished) in [
        (
            &refused,
            RunKind::Compositions,
            "2026-11-03T09:00:00Z",
            "2026-11-03T09:01:30Z",
        ),
        (
            &clean,
            RunKind::Compositions,
            "2026-11-03T10:00:00Z",
            "2026-11-03T10:00:04Z",
        ),
    ] {
        let run = history::document(report, kind, started.parse()?, finished.parse()?);
        history::record(&writer, &run).await?;
    }
    Ok(())
}

/// The running stack.
#[derive(Debug)]
pub(crate) struct Stack {
    /// The CDR, kept so it outlives the bridge.
    _cdr: MockServer,
    /// The mapping tree and the templates.
    _tree: tempfile::TempDir,
    /// The test OpenID Provider.
    provider: Provider,
    /// The console's base URL.
    console: String,
    /// The bridge's base URL.
    bridge_url: String,
    /// The name of the console's session cookie.
    cookie: String,
    /// The operator's access token, which never reaches the browser.
    access_token: String,
    /// The bridge's own thread and the sender that stops it.
    bridge: Running,
    /// The PostgreSQL of the bridge's state store, and of the CDM of a
    /// [`Lanes::WithEtl`] stack, kept so it outlives the bridge.
    _postgres: ferrobridge_testkit::containers::Postgres,
}

/// A bridge serving on a thread of its own, and the way to stop it.
#[derive(Debug)]
struct Running {
    /// Sending on it starts the bridge's drain.
    stop: tokio::sync::oneshot::Sender<()>,
    /// The bridge's thread, which ends once the drain has.
    thread: std::thread::JoinHandle<anyhow::Result<()>>,
}

impl Stack {
    /// Starts the CDR, the provider, the bridge with every lane, and the
    /// console.
    pub(crate) async fn start() -> Result<Self, Box<dyn Error>> {
        Self::start_with(Lanes::All).await
    }

    /// Starts the stack with the bridge running `lanes`.
    pub(crate) async fn start_with(lanes: Lanes) -> Result<Self, Box<dyn Error>> {
        Self::start_on(lanes, 0).await
    }

    /// Starts the stack for a capture, with the bridge running `lanes` on
    /// the loopback port `port`, so every page that names the bridge's
    /// address draws the same one each run and a capture rewrites only the
    /// images that changed.
    pub(crate) async fn capture(lanes: Lanes, port: u16) -> Result<Self, Box<dyn Error>> {
        Self::start_on(lanes, port).await
    }

    /// Starts the stack with the bridge running `lanes` on the loopback port
    /// `port`, `0` for one the system chooses.
    async fn start_on(lanes: Lanes, port: u16) -> Result<Self, Box<dyn Error>> {
        // NOTE: no specification governs this: our own design; a capture's CDR and
        // provider sit beside its bridge's port, since the pages draw their addresses.
        let cdr = cdr(neighbour(port, 10)?).await?;
        let tree = tree(port)?;
        let provider = match neighbour(port, 20)? {
            0 => Provider::start().await?,
            fixed => Provider::start_on(listen(fixed)?).await?,
        };
        provider.publish_metadata().await;
        let postgres = ferrobridge_testkit::containers::postgres().await?;
        let cdm = match lanes {
            Lanes::WithEtl => {
                etl_database(&postgres).await?;
                Some(postgres.url())
            }
            Lanes::All | Lanes::WithoutOperations | Lanes::WithEvents => None,
        };
        let (bridge, running) = bridge(
            tree.path(),
            &cdr,
            &provider,
            (lanes, cdm, postgres.url()),
            port,
        )
        .await?;

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let console = format!("http://{}", listener.local_addr()?);
        let access_token = provider.access_token(&format!("{bridge}/fhir"), SCOPE)?;
        provider.approve(CLIENT_ID, &access_token).await;
        let text = format!(
            "[bridge]\nbase_url = \"{bridge}/\"\n\n\
             [session]\nsecure_cookie = false\n\n\
             [oidc]\nissuer = \"{issuer}\"\nauthorization_endpoint = \"{authorization}\"\n\
             token_endpoint = \"{token}\"\njwks_uri = \"{jwks}\"\nclient_id = \"{CLIENT_ID}\"\n\
             redirect_uri = \"{console}/auth/callback\"\n\
             end_session_endpoint = \"{end_session}\"\npost_logout_redirect_uri = \"{console}/\"\n",
            issuer = provider.issuer(),
            authorization = provider.authorization_endpoint(),
            token = provider.token_endpoint(),
            jwks = provider.jwks_uri(),
            end_session = provider.end_session_endpoint(),
        );
        let settings =
            ferrobridge_console::config::Config::from_sources(Some(&text), &BTreeMap::new())?
                .resolve()?;
        let state = ferrobridge_console::server::ConsoleState::new(settings).await?;
        let cookie = state.session_cookie();
        let lifecycle = state.lifecycle().clone();
        tokio::spawn(ferrobridge_console::server::serve(
            listener,
            ferrobridge_console::server::router(state),
            lifecycle,
            std::future::pending(),
        ));
        Ok(Self {
            _cdr: cdr,
            _tree: tree,
            provider,
            console,
            bridge_url: bridge,
            cookie,
            access_token,
            bridge: running,
            _postgres: postgres,
        })
    }

    /// Stops the bridge and waits until its thread has ended, so its port is
    /// free for the next stack that asks for it.
    pub(crate) async fn stop(self) -> Result<(), Box<dyn Error>> {
        let Running { stop, thread } = self.bridge;
        if stop.send(()).is_err() {
            return Err("the bridge had stopped already".into());
        }
        match tokio::task::spawn_blocking(move || thread.join()).await? {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(format!("the bridge ended with an error: {error:#}").into()),
            Err(_panic) => Err("the bridge panicked".into()),
        }
    }

    /// The operator's access token, which the console keeps on its server.
    pub(crate) fn access_token(&self) -> &str {
        &self.access_token
    }

    /// The URL of `path` on the console.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.console)
    }

    /// The test OpenID Provider.
    pub(crate) fn provider(&self) -> &Provider {
        &self.provider
    }

    /// The name of the console's session cookie.
    pub(crate) fn cookie(&self) -> &str {
        &self.cookie
    }

    /// The bytes of the mapping file at the wire path `path`, as the
    /// bridge's operator API serves it, `None` when it holds none.
    pub(crate) async fn mapping_file(&self, path: &str) -> Result<Option<Vec<u8>>, Box<dyn Error>> {
        let answer = reqwest::Client::new()
            .get(format!("{}/operator/mappings/{path}", self.bridge_url))
            .bearer_auth(&self.access_token)
            .send()
            .await?;
        if answer.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(answer.error_for_status()?.bytes().await?.to_vec()))
    }
}

/// The port `offset` above `port` for a capture, `0` when `port` is `0`.
fn neighbour(port: u16, offset: u16) -> Result<u16, Box<dyn Error>> {
    if port == 0 {
        return Ok(0);
    }
    port.checked_add(offset)
        .ok_or_else(|| format!("no port {offset} above {port}").into())
}

/// A listener on the loopback port `port`, `0` for one the system chooses.
fn listen(port: u16) -> Result<std::net::TcpListener, Box<dyn Error>> {
    std::net::TcpListener::bind(("127.0.0.1", port))
        .map_err(|error| format!("nothing can listen on 127.0.0.1:{port}: {error}").into())
}

/// A CDR that answers the bridge's reachability probe, the template list,
/// with an empty list, and the template fetch of the diagnosis template the
/// facade starts with (openEHR ITS-REST 1.1.0,
/// `definition-codegen.openapi.yaml`), on the loopback port `port`.
async fn cdr(port: u16) -> Result<MockServer, Box<dyn Error>> {
    let cdr = MockServer::builder().listener(listen(port)?).start().await;
    Mock::given(method("GET"))
        .and(path("/definition/template/adl1.4"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(b"[]".to_vec(), "application/json"))
        .mount(&cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/definition/template/adl1.4/{}",
            ferrobridge_testkit::fixtures::DIAGNOSE_TEMPLATE_ID
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/xml")
                .set_body_string(ferrobridge_testkit::fixtures::DIAGNOSE_OPT),
        )
        .mount(&cdr)
        .await;
    Ok(cdr)
}

/// Where a capture keeps its mapping trees: one fixed path outside the
/// checkout, so the pages that draw it look the same from every worktree (no
/// specification governs this: our own design).
const CAPTURE_TREES: &str = "/tmp/ferrobridge-journey-capture";

/// The mapping tree: the provisioned mappings and the template. A capture's
/// tree (`port` not `0`) is
/// [`CAPTURE_TREES`]`/bridge-<port>`, the same path each run and in every
/// checkout, since the configuration and diagnostics pages draw it; every
/// other tree is a fresh temporary directory.
fn tree(port: u16) -> Result<tempfile::TempDir, Box<dyn Error>> {
    let tree = if port == 0 {
        tempfile::tempdir()?
    } else {
        let base = Path::new(CAPTURE_TREES).to_path_buf();
        let name = format!("bridge-{port}");
        std::fs::create_dir_all(&base)?;
        let base = base.canonicalize()?;
        match std::fs::remove_dir_all(base.join(&name)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        tempfile::Builder::new()
            .prefix(&name)
            .rand_bytes(0)
            .tempdir_in(&base)?
    };
    let mappings = tree.path().join("mappings");
    let templates = tree.path().join("templates");
    for directory in [&mappings, &templates] {
        std::fs::create_dir_all(directory)?;
    }
    std::fs::write(
        mappings.join("ferrobridge_journey_diagnose.context.yml"),
        CONTEXT_FILE,
    )?;
    std::fs::write(
        mappings.join("ferrobridge_journey_diagnose.yml"),
        MODEL_FILE,
    )?;
    std::fs::write(
        templates.join("diagnose.opt"),
        ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
    )?;
    Ok(tree)
}

/// Writes the MLLP listener's TLS material under `tree` and returns the
/// `[hl7v2.tls]` table naming it; no key is committed, each is generated here.
fn mllp_tls(tree: &Path) -> Result<String, Box<dyn Error>> {
    let pki = ferrobridge_testkit::mllp_tls::Pki::generate(
        ferrobridge_testkit::mllp_tls::Keys::EcdsaP256,
    )?;
    let [chain, key, ca] =
        ["mllp-chain.pem", "mllp-key.pem", "mllp-ca.pem"].map(|name| tree.join(name));
    std::fs::write(&chain, pki.server_certificate())?;
    std::fs::write(&key, pki.server_key())?;
    std::fs::write(&ca, pki.ca())?;
    let [chain, key, ca] =
        [chain, key, ca].map(|file| toml::Value::String(file.display().to_string()));
    Ok(format!(
        "\n[hl7v2.tls]\ncertificate_file = {chain}\nkey_file = {key}\nclient_ca_file = {ca}\n"
    ))
}

/// Starts the bridge over the tree at `tree` and the CDR `cdr` on the
/// loopback port `port` (`0` for one the system chooses), trusting the
/// operator's token `provider` issues, and returns its base URL.
async fn bridge(
    tree: &Path,
    cdr: &MockServer,
    provider: &Provider,
    (lanes, cdm, state): (Lanes, Option<&str>, &str),
    port: u16,
) -> Result<(String, Running), Box<dyn Error>> {
    let listener = listen(port)?;
    listener.set_nonblocking(true)?;
    let bridge = format!("http://{}", listener.local_addr()?);
    let [mappings, templates] = [tree.join("mappings"), tree.join("templates")]
        .map(|file| toml::Value::String(file.display().to_string()));
    let operations = matches!(lanes, Lanes::All | Lanes::WithEvents | Lanes::WithEtl);
    let mllp_tls = mllp_tls(tree)?;
    let events = match lanes {
        Lanes::WithEvents => events_lane(cdr, state).await?,
        Lanes::All | Lanes::WithoutOperations | Lanes::WithEtl => String::new(),
    };
    let etl = cdm.map_or_else(String::new, |cdm| {
        format!(
            "\n[cdm]\nurl = \"{cdm}\"\n\n\
             [etl]\naql = \"{COMPOSITIONS}\"\ntype_concept_id = 32817\n\
             observation_period_type_concept_id = 32817\n"
        )
    });
    let text = format!(
        "[cdr]\nendpoint.url = \"{cdr}/\"\nendpoint.timeout = \"2s\"\n\n[cdr.endpoint.retry]\nmax_attempts = 1\n\n\
         [mappings]\ndirectory = {mappings}\ntemplates = {templates}\n\n\
         [operations]\nenabled = {operations}\ncomposition_language = \"en\"\ncomposition_territory = \"NL\"\n\n\
         [state]\nurl = \"{state}\"\n\n[state.seal]\nlookup_key = \"{LOOKUP_KEY}\"\n\n\
         [[state.seal.keys]]\nid = \"journey\"\nkey = \"{SEAL_KEY}\"\n\n\
         [identity_source]\npseudonym_domain = \"urn:oid:2.999.9\"\nsource_domains = [\"urn:oid:2.999.1\"]\n\
         endpoint.url = \"{cdr}/identity-source\"\n\n\
         [facade]\nenabled = true\nbase_url = \"{bridge}/fhir\"\n\
         composition_language = \"en\"\ncomposition_territory = \"NL\"\ncustodian.name = \"Synthetic Hospital\"\ncustodian.identifier_system = \"urn:oid:2.999.1.1\"\ncustodian.identifier_value = \"synthetic-hospital\"\n\n\
         [auth.issuer.ferro]\nissuer = \"{issuer}\"\n\n\
         [operator]\nenabled = true\n\n\
         [hl7v2]\nenabled = true\nlisten = \"127.0.0.1:{mllp}\"\n{mllp_tls}\n\
         [usage_report]\nenabled = false\n{events}{etl}",
        cdr = cdr.uri(),
        issuer = provider.issuer(),
        mllp = neighbour(port, 30)?,
    );
    let settings = ferrobridge_server::config::Config::from_sources(Some(&text), &BTreeMap::new())?
        .resolve(Process::Server)?;
    // NOTE: no specification governs this: our own design; the binary drives
    // `serve_settings` on its main thread, so the bridge runs on a runtime of
    // its own thread, as the binary does.
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = std::thread::spawn(move || -> anyhow::Result<()> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        runtime.block_on(serve_settings(
            &settings,
            move || async move { Ok(TcpListener::from_std(listener)?) },
            Backoff {
                initial: Duration::from_millis(20),
                max: Duration::from_millis(50),
            },
            async move {
                // NOTE: no specification governs this: our own design; a dropped
                // sender stops the bridge as a sent stop does.
                let _sent_or_dropped = stopped.await;
            },
        ))
    });
    let thread = ready(&bridge, serving).await?;
    Ok((bridge, Running { stop, thread }))
}

/// Waits until the bridge at `bridge` answers its readiness probe with
/// `200` and hands its thread `serving` back, and fails with the bridge's own
/// error when `serving` ends first.
async fn ready(
    bridge: &str,
    serving: std::thread::JoinHandle<anyhow::Result<()>>,
) -> Result<std::thread::JoinHandle<anyhow::Result<()>>, Box<dyn Error>> {
    let client = reqwest::Client::new();
    let mut last = String::new();
    for _ in 0..100 {
        if serving.is_finished() {
            let ended = match serving.join() {
                Ok(Ok(())) => String::from("it ended without an error"),
                Ok(Err(error)) => format!("{error:#}"),
                Err(_panic) => String::from("it panicked"),
            };
            return Err(format!("the bridge stopped before it was ready: {ended}").into());
        }
        match client
            .get(format!("{bridge}/health/readiness"))
            .send()
            .await
        {
            Ok(answer) if answer.status() == reqwest::StatusCode::OK => return Ok(serving),
            Ok(answer) => last = format!("{}: {}", answer.status(), answer.text().await?),
            Err(error) => last = error.to_string(),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!("the bridge never became ready: {last}").into())
}

/// The reader the events lane follows the CDR's outbox feed under.
const EVENTS_READER: &str = "ferrobridge";

/// The number of the event the events lane finds parked at its start.
pub(crate) const PARKED_ID: u64 = 1;

/// Parks one synthetic event, clinical seq 17, for the events lane in the
/// state store at `state`, then gives the lane up for the bridge. It carries
/// one changed composition, so a retry publishes a message and meets the
/// closed broker, a transient failure that keeps the retry pending on every
/// pass.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn park(state: &str) -> Result<(), Box<dyn Error>> {
    let event = Event {
        position: Position::Outbox {
            domain: Domain::Clinical,
            seq: Seq::new(17),
        },
        erasure: false,
        contribution_id: Some(ferrobridge_server::cdr::ids::ContributionUid::new(
            "0d4a3c52-5b51-4b4b-9e0e-000000000017",
        )?),
        ehr_id: None,
        committed_at: None,
        versions: vec![ChangedVersion {
            vo_id: Some(uuid::Uuid::from_u128(
                0x0d4a_3c52_5b51_4b4b_9e0e_0000_0000_0017,
            )),
            kind: String::from("COMPOSITION"),
            sys_version: Some(1),
            version_tree_id: Some(String::from("1")),
            change_type: String::from("249"),
            template_id: None,
        }],
        envelope: serde_json::Map::new(),
    };
    let store = ferrobridge_server::store::Store::open(&ferrobridge_server::store::Settings {
        connection: omop_cdm::connection::CdmConnection::new(state, None)?,
        max_connections: 1,
        acquire_timeout: Duration::from_secs(5),
        identity_copy_entries: 0,
        seal: None,
    })
    .await?;
    let lease = store.lease(
        ferrobridge_server::store::lease::Lane::new(format!("change-feed:{EVENTS_READER}"))?,
        Duration::from_secs(30),
    );
    let generation = lease.claim().await?.ok_or("the lane is free")?;
    let term = ferrobridge_server::store::lease::Term::new(lease.clone(), generation);
    let parked =
        ferrobridge_server::change_feed::dead_letter::DeadLetters::new(store.pool().clone())
            .park(
                &term,
                &ReaderName::new(EVENTS_READER)?,
                &event,
                "the consumer met a poisoned failure: the event names no template",
                5,
            )
            .await?;
    lease.release(generation).await?;
    if parked == PARKED_ID {
        Ok(())
    } else {
        Err(format!("the event was parked as {parked}").into())
    }
}

/// Mounts the reference CDR's outbox feed on `cdr`, one synthetic event in
/// the clinical outbox, parks one more in the state store at `state`, and
/// returns the `[change_feed]` and `[events]` sections that follow it to a
/// broker nothing listens on.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn events_lane(cdr: &MockServer, state: &str) -> Result<String, Box<dyn Error>> {
    park(state).await?;
    let feed = format!("/ext/admin/outbox/{EVENTS_READER}");
    for (domain, events) in [
        (
            "clinical",
            serde_json::json!([{
                "seq": 43,
                "contribution_id": "0d4a3c52-5b51-4b4b-9e0e-000000000043",
                "ehr_id": "7d44b88c-4199-4bad-97dc-d78268e01398",
                "committed_at": "2026-11-02T10:00:00Z",
                "versions": [{
                    "vo_id": "8849182c-82ad-4088-a07f-48ead4180515",
                    "kind": "COMPOSITION",
                    "sys_version": 3,
                    "version_tree_id": "3",
                    "change_type": "251",
                    "template_id": "ferrobridge.diagnose.v1"
                }]
            }]),
        ),
        ("party", serde_json::json!([])),
    ] {
        Mock::given(method("GET"))
            .and(path(feed.as_str()))
            .and(wiremock::matchers::query_param("domain", domain))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    serde_json::json!({ "reader": EVENTS_READER, "events": events }),
                ),
            )
            .mount(cdr)
            .await;
    }
    let closed = std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    Ok(format!(
        "\n[change_feed]\nenabled = true\nsource = \"ferroehr\"\nurl = \"{uri}/ext\"\n\
         poll_interval = \"200ms\"\nmax_poll_interval = \"1s\"\nbackoff = \"200ms\"\nmax_backoff = \"1s\"\n\n\
         [events]\nenabled = true\nreader = \"{EVENTS_READER}\"\n\
         url = \"amqp://127.0.0.1:{closed}/%2f\"\nexchange = \"ferroehr.events\"\n\
         confirm_timeout = \"500ms\"\n\
         queues = [{{ name = \"ferroehr.events.analytics\", binding = \"COMPOSITION.*.*\" }}]\n",
        uri = cdr.uri(),
    ))
}
