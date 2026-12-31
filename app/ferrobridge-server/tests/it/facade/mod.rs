// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR facade on the wire, through the library run path.
//!
//! Every case drives the shipped router over a `wiremock` CDR, so the stack
//! under test is the stack the binary serves: the middleware, the media-type
//! guard, the program selection, the engine, the identity map and the status
//! table.

mod another_person;
mod app_state;
mod attestation;
pub(crate) mod auth;
pub(crate) mod batch;
mod bound;
mod budget;
mod capability;
mod conditional;
mod conditional_update;
mod consent;
mod created;
mod credentials;
mod demographic;
mod document;
mod drafts;
mod ehr_status;
mod examples;
mod held;
mod laboratory_report;
mod launch_task;
mod linked;
mod losses;
mod meaning;
mod merged_person;
mod mhd;
mod names;
pub(crate) mod outbound;
mod outbound_crash;
mod outbound_kept;
mod party;
mod party_batch;
mod patient_ehr;
mod person;
mod professional;
mod read;
mod reconcile;
mod references;
mod registered;
mod replaced;
mod replay;
mod search;
pub(crate) mod shl;
pub(crate) mod stub;
mod sub_context;
pub(crate) mod summary;
mod summary_designation;
mod terminology;
pub(crate) mod tofhir;
mod transaction;
mod transaction_request;
mod validate;
mod vread;
mod wire;
mod write;

use crate::support;
use axum::Router;
use axum::body::Body;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::Settings;
use ferrobridge_server::facade::programs;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::identity::store::Store;
use ferrobridge_server::operations::lane::OperationsLane;
use ferrobridge_server::state::AppState;
use ferrobridge_server::terminology::Translator;
use ferrohealth_health::registry::Registry;
use fhirconnect::operations::programs::ProgramSet;
use http::Request;
use http::Response;
use http::StatusCode;
use http::header;
use std::error::Error;
use std::sync::Arc;
use tower::ServiceExt as _;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use stub::mount_create;
use stub::mount_ehr;

/// The fixture directory this suite loads its mapping set from.
pub(crate) const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/repeated");

/// The fixture directory whose model holds a mapping that runs out of openEHR
/// only, so an inbound run declares a loss on a FHIR element.
const ONE_WAY_FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/one_way");

/// The fixture directory whose context maps the diagnoses the synthetic
/// sectioned template holds inside a `SECTION`.
pub(crate) const SECTIONED_FIXTURES: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/sectioned");

/// The fixture directory whose context maps the diagnoses the synthetic
/// two-section template carries at two nodes.
pub(crate) const TWO_SECTIONS_FIXTURES: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/two_sections");

/// The profile the fixture context claims.
const PROFILE: &str = "http://example.org/fhir/StructureDefinition/ferrobridge-facade-diagnosis";

/// The EHR every case writes into.
pub(crate) const EHR_ID: &str = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f11";

/// The version container the first commit produces.
const CONTAINER: &str = "8849182c-82ad-4088-a07f-48ead4180515";

/// The version the first commit produces.
const VERSION_ONE: &str = "8849182c-82ad-4088-a07f-48ead4180515::ferrobridge.test::1";

/// The version a second commit produces.
const VERSION_TWO: &str = "8849182c-82ad-4088-a07f-48ead4180515::ferrobridge.test::2";

/// The contribution the stub CDR answers a transaction with.
const CONTRIBUTION: &str = "7b0a4c2e-0000-4000-8000-00000000000c";

/// The FHIR service base the facade answers under.
const BASE_URL: &str = "http://ferrobridge.invalid/fhir";

/// The `$validate` path of the fixture type.
const VALIDATE: &str = "/fhir/Condition/$validate";

/// Everything one case drives.
pub(crate) struct Harness {
    /// The stub CDR, kept alive for the case's lifetime.
    cdr: MockServer,
    /// The identity map, so a case can assert what was recorded.
    store: Arc<MemoryStore>,
    /// The facade the router is built over.
    pub(crate) facade: Arc<Facade>,
}

impl Harness {
    /// Returns the application under test.
    fn app(&self) -> Router {
        app_over(&self.facade)
    }

    /// Returns the application under test with the FHIRconnect operations
    /// lane served beside the facade.
    fn app_with_operations(&self) -> Router {
        let lane = OperationsLane::new(ProgramSet::new(), "Device/ferrobridge-test");
        let state = AppState::with_health(Registry::default())
            .with_facade(Arc::clone(&self.facade))
            .serving_operations(lane);
        ferrobridge_server::router(Arc::new(state), &server_settings())
    }

    /// Returns the canonical composition the synthetic Condition maps to.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn composition(&self) -> serde_json::Value {
        self.composition_of(&condition())
    }

    /// Returns that composition with its diagnosis valued as a `DV_QUANTITY`
    /// in [`REFUSED_UNITS`], which the outbound mapping cannot carry and so
    /// refuses.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn refused_composition(&self) -> serde_json::Value {
        let mut composition = self.composition();
        replace_value(
            &mut composition,
            "at0002",
            &serde_json::json!({ "_type": "DV_QUANTITY", "magnitude": 1.0, "units": REFUSED_UNITS }),
        );
        composition
    }

    /// Returns the canonical composition `resource` maps to.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn composition_of(&self, resource: &serde_json::Value) -> serde_json::Value {
        self.composition_under("ferrobridge_facade.context", resource)
    }

    /// Returns the composition the program of `context` maps `resource` to.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn composition_under(&self, context: &str, resource: &serde_json::Value) -> serde_json::Value {
        let loaded = self
            .facade
            .programs()
            .by_context(context)
            .cloned()
            .expect("the fixture context compiled");
        let document: fhir_types::codec::Value = serde_json::from_value(resource.clone())
            .expect("the synthetic Condition reads as a lexical document");
        let built = ferrobridge_server::facade::engine::inbound(
            loaded.program(),
            loaded.index(),
            &document,
            "2026-09-15T09:00:00Z",
            &settings(),
            &fhirconnect::engine::terminology::NoTerminology,
            &fhirconnect::engine::demographics::IssuerDemographics::new(BASE_URL)
                .expect("the test base issues identities"),
        )
        .expect("the synthetic Condition maps");
        built.into_value().into_value()
    }

    /// Returns the body of the last request the CDR received on `path`.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    async fn sent(&self, method: &str, path_prefix: &str) -> Option<serde_json::Value> {
        self.cdr
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .rev()
            .find(|request| {
                request.method.as_str() == method && request.url.path().starts_with(path_prefix)
            })
            .and_then(|request| serde_json::from_slice(&request.body).ok())
    }

    /// Returns how many requests the CDR received on `path`.
    async fn received(&self, method: &str, path_prefix: &str) -> usize {
        self.cdr
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|request| {
                request.method.as_str() == method && request.url.path().starts_with(path_prefix)
            })
            .count()
    }
}

/// Returns the server settings this suite drives the middleware with.
///
/// The body ceiling is wider than the shared one because a transaction Bundle
/// carries more than one resource.
fn server_settings() -> ferrohealth_server::section::ServerSection {
    ferrohealth_server::section::ServerSection {
        body_limit: ferrohealth_config::units::ByteSize::from_bytes(1024 * 1024),
        ..support::settings()
    }
}

/// Returns the in-memory store as the trait object the facade holds.
pub(crate) fn handle(store: &Arc<MemoryStore>) -> Arc<dyn Store> {
    let held: Arc<MemoryStore> = Arc::clone(store);
    held
}

/// Returns the CDR client one case calls through.
pub(crate) fn client(cdr: &MockServer) -> CdrClient {
    let base = format!("{}/", cdr.uri()).parse().expect("a legal base URL");
    CdrClient::new(&CdrConfig::new(base)).expect("the client builds")
}

/// Returns the facade settings every case runs with.
pub(crate) fn settings() -> Settings {
    Settings {
        base_url: String::from(BASE_URL),
        ehr_policy: Policy::Existing,
        subject: support::subject_link("http://example.org/fhir"),
        system_id: String::from("ferrobridge.test"),
        language: String::from("en"),
        territory: String::from("GB"),
        ehr_status_system: None,
        custodian: custodian(),
    }
}

/// Returns a harness whose CDR serves the fixture template.
pub(crate) async fn harness() -> Harness {
    harness_with(settings()).await
}

/// Returns a harness whose facade runs with `facade_settings`.
async fn harness_with(facade_settings: Settings) -> Harness {
    harness_over(FIXTURES, facade_settings).await
}

/// Returns a harness whose facade answers search as the declarations in
/// [`FIXTURES`] state, with the page sizes of `limits`.
async fn search_harness(limits: ferrobridge_server::facade::search::Limits) -> Harness {
    harness_built(FIXTURES, settings(), Some(limits)).await
}

/// Returns a harness whose facade runs the mapping set under `fixtures` with
/// `facade_settings`.
async fn harness_over(fixtures: &str, facade_settings: Settings) -> Harness {
    harness_built(fixtures, facade_settings, None).await
}

/// Returns a harness whose facade keeps what the identity source says in `cache`.
async fn harness_remembering(
    cache: ferrobridge_server::identity_source::cache::PseudonymCache,
) -> Harness {
    let store = Arc::new(MemoryStore::default());
    let translator = Translator::default();
    let built = facade_serving(
        FIXTURES,
        (settings(), Some(cache)),
        None,
        handle(&store),
        translator,
    );
    let (cdr, facade) = built.await;
    Harness { cdr, store, facade }
}

/// Returns a harness whose facade runs the mapping set under `fixtures` with
/// `facade_settings`, answering search as the declarations under `fixtures`
/// state when `search` carries its page sizes.
async fn harness_built(
    fixtures: &str,
    facade_settings: Settings,
    search: Option<ferrobridge_server::facade::search::Limits>,
) -> Harness {
    let store = Arc::new(MemoryStore::default());
    let (cdr, facade) = facade_over(
        fixtures,
        facade_settings,
        search,
        handle(&store),
        Translator::default(),
    )
    .await;
    Harness { cdr, store, facade }
}

/// Returns a harness over the mapping set under `fixtures` that answers
/// search with `limits` and translates every `conceptmap` code through
/// `translator`.
async fn harness_translating(
    fixtures: &str,
    limits: ferrobridge_server::facade::search::Limits,
    translator: Translator,
) -> Harness {
    let store = Arc::new(MemoryStore::default());
    let (cdr, facade) = facade_over(
        fixtures,
        settings(),
        Some(limits),
        handle(&store),
        translator,
    )
    .await;
    Harness { cdr, store, facade }
}

/// Returns the stub CDR and a facade over it whose identity map is `store`,
/// running the mapping set under `fixtures` as [`harness_built`] does.
async fn facade_over(
    fixtures: &str,
    facade_settings: Settings,
    search: Option<ferrobridge_server::facade::search::Limits>,
    store: Arc<dyn Store>,
    translator: Translator,
) -> (MockServer, Arc<Facade>) {
    let served = (facade_settings, None);
    facade_serving(fixtures, served, search, store, translator).await
}

/// Returns what [`facade_over`] does, over an identity source that answers through the cache when
/// there is one.
async fn facade_serving(
    fixtures: &str,
    (facade_settings, cache): (
        Settings,
        Option<ferrobridge_server::identity_source::cache::PseudonymCache>,
    ),
    search: Option<ferrobridge_server::facade::search::Limits>,
    store: Arc<dyn Store>,
    translator: Translator,
) -> (MockServer, Arc<Facade>) {
    let cdr = MockServer::start().await;
    let mut facade_settings = support::served_identity(&cdr, facade_settings).await;
    if let Some(cache) = cache {
        let identity = facade_settings.subject.identity().clone().with_cache(cache);
        facade_settings.subject =
            ferrobridge_server::identity::subject::SubjectLink::new(Arc::new(identity));
    }
    // No case holds a draft unless it says so, at a higher priority.
    stub::mount_drafts(&cdr, &[], 2).await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(
            "/definition/template/adl1.4/ferrobridge.diagnose.v1",
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/xml")
                .set_body_string(ferrobridge_testkit::fixtures::DIAGNOSE_OPT),
        )
        .mount(&cdr)
        .await;
    for (id, opt) in [
        (
            ferrobridge_testkit::fixtures::DIAGNOSES_TEMPLATE_ID,
            ferrobridge_testkit::fixtures::DIAGNOSES_OPT,
        ),
        (
            ferrobridge_testkit::fixtures::DIAGNOSE_SECTIONED_TEMPLATE_ID,
            ferrobridge_testkit::fixtures::DIAGNOSE_SECTIONED_OPT,
        ),
        (
            ferrobridge_testkit::fixtures::DIAGNOSE_TWO_SECTIONS_TEMPLATE_ID,
            ferrobridge_testkit::fixtures::DIAGNOSE_TWO_SECTIONS_OPT,
        ),
        (
            "ferrobridge_laborbericht.v1.0.0",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/eehrxf/mappings/laboratory/ferrobridge_laborbericht.opt"
            )),
        ),
        (
            "ferrobridge_laboratory_report.v1.1.0",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/eehrxf/templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt"
            )),
        ),
    ] {
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!("/definition/template/adl1.4/{id}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("Content-Type", "application/xml")
                    .set_body_string(opt),
            )
            .mount(&cdr)
            .await;
    }
    let set = programs::read_set(std::path::Path::new(fixtures)).expect("the mapping set loads");
    let templates = programs::fetch_templates(std::slice::from_ref(&set), &client(&cdr), None)
        .await
        .expect("the template fetch answers");
    let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)
        .expect("the mapping set compiles");
    crate::conform::checked(&cdr, &compiled).await;
    let mut built =
        Facade::new(compiled, store, client(&cdr), facade_settings).with_translator(translator);
    if let Some(limits) = search {
        let catalog = ferrobridge_server::facade::search::load(
            std::path::Path::new(fixtures),
            &built.programs(),
        )
        .expect("the search declarations load");
        built = built.with_search(catalog, limits);
    }
    (cdr, Arc::new(built))
}

/// Returns the application under test over `facade`.
fn app_over(facade: &Arc<Facade>) -> Router {
    let state = AppState::with_health(Registry::default()).with_facade(Arc::clone(facade));
    ferrobridge_server::router(Arc::new(state), &server_settings())
}

/// Returns the canonical JSON of an EHR whose `ehr_id` is [`EHR_ID`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn ehr_body() -> String {
    serde_json::json!({
        "_type": "EHR",
        "system_id": { "_type": "HIER_OBJECT_ID", "value": "ferrobridge.test" },
        "ehr_id": { "_type": "HIER_OBJECT_ID", "value": EHR_ID },
        "ehr_status": {
            "_type": "OBJECT_REF",
            "namespace": "local",
            "type": "EHR_STATUS",
            "id": { "_type": "HIER_OBJECT_ID", "value": "0a1b2c3d-0000-4000-8000-00000000000a" }
        },
        "ehr_access": {
            "_type": "OBJECT_REF",
            "namespace": "local",
            "type": "EHR_ACCESS",
            "id": { "_type": "HIER_OBJECT_ID", "value": "0a1b2c3d-0000-4000-8000-00000000000b" }
        },
        "time_created": { "_type": "DV_DATE_TIME", "value": "2026-09-15T09:00:00Z" }
    })
    .to_string()
}

/// Sends `request` through `app` and reads the status and the body.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn call(
    app: Router,
    request: Request<Body>,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    let response = raw(app, request).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    let body = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        // A body this suite cannot read as JSON is a failure worth seeing, so
        // it reaches the assertion as text rather than as a parse error.
        serde_json::from_slice(&bytes).unwrap_or_else(|_unparsed| {
            serde_json::Value::String(String::from_utf8_lossy(&bytes).into_owned())
        })
    };
    Ok((status, body))
}

/// Sends `request` through `app` and returns the whole response.
async fn raw(app: Router, request: Request<Body>) -> Result<Response<Body>, Box<dyn Error>> {
    Ok(app.oneshot(request).await?)
}

/// Returns the synthetic Condition, with [`PROFILE`] claimed.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn condition() -> serde_json::Value {
    let mut resource: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION_PLAIN)
            .expect("the synthetic Condition reads");
    resource["meta"] = serde_json::json!({ "profile": [PROFILE] });
    resource
}

/// Returns a `POST [base]/Condition` carrying `body`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn post_condition(body: &serde_json::Value) -> Request<Body> {
    Request::post("/fhir/Condition")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(body.to_string()))
        .expect("a legal request")
}

/// Returns the first issue of an `OperationOutcome` body.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn first_issue(body: &serde_json::Value) -> &serde_json::Value {
    assert_eq!(
        Some("OperationOutcome"),
        body["resourceType"].as_str(),
        "the facade answered {body} where an OperationOutcome belongs"
    );
    &body["issue"][0]
}

/// Creates the fixture Condition and returns the logical id it was given.
async fn create_one(harness: &Harness) -> Result<String, Box<dyn Error>> {
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let (status, body) = call(harness.app(), post_condition(&condition())).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    Ok(body["id"]
        .as_str()
        .expect("the created resource carries an id")
        .to_owned())
}

/// Sends a `GET` of `path` and returns the status, the `ETag` and the body.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn get_tagged(
    harness: &Harness,
    path: &str,
) -> Result<(StatusCode, Option<String>, serde_json::Value), Box<dyn Error>> {
    let response = raw(harness.app(), Request::get(path).body(Body::empty())?).await?;
    let status = response.status();
    let tag = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    let body = serde_json::from_slice(&bytes)?;
    Ok((status, tag, body))
}

/// Returns the synthetic Condition with its code text changed, content the
/// fixture program maps.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn revised_condition() -> serde_json::Value {
    let mut resource = condition();
    resource["code"]["text"] = serde_json::json!("Synthetic problem one, revised");
    resource
}

/// Returns `resource` naming the logical id `id`, as the body of an update of
/// `id` must (<https://hl7.org/fhir/R4/http.html#update>).
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn named(mut resource: serde_json::Value, id: &str) -> serde_json::Value {
    resource["id"] = serde_json::json!(id);
    resource
}

/// Returns the synthetic Condition at the sender's `meta.versionId`
/// `version`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn condition_at(version: &str) -> serde_json::Value {
    let mut resource = condition();
    resource["meta"]["versionId"] = serde_json::json!(version);
    resource
}

/// Posts `body` as a create and returns the status, the `Location` header and
/// the body.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn post_located(
    harness: &Harness,
    body: &serde_json::Value,
) -> Result<(StatusCode, Option<String>, serde_json::Value), Box<dyn Error>> {
    let response = raw(harness.app(), post_condition(body)).await?;
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    let body = serde_json::from_slice(&bytes)?;
    Ok((status, location, body))
}

/// Returns how many composition writes of each kind the CDR received: the
/// creates, the updates of [`CONTAINER`] and the contributions.
async fn writes(harness: &Harness) -> (usize, usize, usize) {
    (
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/composition"))
            .await,
        harness
            .received("PUT", &format!("/ehr/{EHR_ID}/composition/{CONTAINER}"))
            .await,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await,
    )
}

/// Returns a conditional create of the synthetic Condition under another
/// sender `id`, so the source lookup meets nothing and the search decides.
fn conditional_create(if_none_exist: &str) -> Result<Request<Body>, Box<dyn Error>> {
    conditional_create_as("a-sender-id-the-map-has-not-seen", if_none_exist)
}

/// Returns the conditional create of [`conditional_create`] under the sender
/// `id` `sender_id`.
fn conditional_create_as(
    sender_id: &str,
    if_none_exist: &str,
) -> Result<Request<Body>, Box<dyn Error>> {
    let mut fresh = condition();
    fresh["id"] = serde_json::json!(sender_id);
    Ok(Request::post("/fhir/Condition")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header("If-None-Exist", if_none_exist)
        .body(Body::from(fresh.to_string()))?)
}

/// Returns a transaction Bundle carrying one `POST` entry per resource.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn transaction_of(resources: &[(&str, serde_json::Value)]) -> serde_json::Value {
    let entries: Vec<serde_json::Value> = resources
        .iter()
        .map(|(full_url, resource)| {
            serde_json::json!({
                "fullUrl": full_url,
                "resource": resource,
                "request": { "method": "POST", "url": "Condition" }
            })
        })
        .collect();
    serde_json::json!({ "resourceType": "Bundle", "type": "transaction", "entry": entries })
}

/// Posts `bundle` to the system endpoint and returns the answer.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn post_transaction(
    harness: &Harness,
    bundle: &serde_json::Value,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    call(
        harness.app(),
        Request::post("/fhir")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(bundle.to_string()))?,
    )
    .await
}

/// Returns the consumed-source key of the synthetic Condition at `version`.
fn condition_source_at(
    version: &str,
) -> Result<ferrobridge_server::identity::record::SourceVersion, Box<dyn Error>> {
    Ok(ferrobridge_server::identity::record::SourceVersion::new(
        "Condition",
        ferrobridge_server::identity::ExternalResourceId::new("ferrobridge-synthetic-condition-1")?,
        Some(String::from(version)),
    ))
}

/// Returns the `diagnostics` of every issue of an `OperationOutcome`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn diagnostics_of(body: &serde_json::Value) -> Vec<&str> {
    body["issue"].as_array().map_or_default(|issues| {
        issues
            .iter()
            .filter_map(|issue| issue["diagnostics"].as_str())
            .collect()
    })
}

/// Asserts that the stub CDR received no write of any kind.
async fn assert_nothing_written(harness: &Harness) {
    for method in ["POST", "PUT", "DELETE"] {
        assert_eq!(
            0,
            harness.received(method, "/ehr").await,
            "the dry run sent a {method} to the CDR"
        );
    }
}

/// Returns the facade settings with `policy` in place of the default one.
fn settings_with(policy: Policy) -> Settings {
    Settings {
        ehr_policy: policy,
        ..settings()
    }
}

/// The unit of the value [`Harness::refused_composition`] writes, distinct
/// enough that a test can assert it never reaches an outcome.
const REFUSED_UNITS: &str = "synthetic-refused-unit";

/// Replaces the `value` of every element whose `archetype_node_id` is
/// `node` inside `composition` with `value`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn replace_value(composition: &mut serde_json::Value, node: &str, value: &serde_json::Value) {
    match composition {
        serde_json::Value::Object(object) => {
            if object
                .get("archetype_node_id")
                .and_then(serde_json::Value::as_str)
                == Some(node)
                && object.contains_key("value")
            {
                object.insert(String::from("value"), value.clone());
            }
            for member in object.values_mut() {
                replace_value(member, node, value);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                replace_value(item, node, value);
            }
        }
        _ => {}
    }
}

/// The synthetic healthcare provider every test facade names as the custodian
/// of the documents it writes.
pub(crate) fn custodian() -> ferrobridge_server::facade::Custodian {
    ferrobridge_server::facade::Custodian {
        name: String::from("Synthetic Hospital"),
        system: String::from("urn:oid:2.999.1.1"),
        value: String::from("synthetic-hospital"),
    }
}
