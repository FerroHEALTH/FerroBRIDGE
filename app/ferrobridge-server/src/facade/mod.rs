// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR R4 REST facade over the openEHR CDR.
//!
//! FerroBRIDGE stores no clinical data of its own: every interaction here maps
//! onto CDR operations through a compiled FHIRconnect program
//! (no specification governs this: our own design). What the facade keeps is identity, in the
//! store of [`crate::identity`], so a re-sent resource updates the composition
//! it already produced and a read resolves a FHIR id back to one entry.
//!
//! Two rules run through every module. A status is a `StatusCode`, mapped from
//! the CDR's own outcome by the one table in [`status`]. Everything the facade
//! authors is an `OperationOutcome`, and an upstream openEHR error body
//! travels inside `issue.diagnostics` rather than reaching the wire raw.
//!
//! A disabled facade mounts no route, so a request answers `404` rather than
//! `403`: capability is not authorisation.

pub mod app_state;
pub mod audit;
pub mod capability;
pub mod commit;
pub mod compartment;
pub mod composer;
pub mod consent;
pub mod context;
pub mod cors;
pub mod document;
mod draft;
pub mod edge;
pub mod emit;
pub mod endpoint;
pub mod engine;
pub mod guard;
pub mod handlers;
pub mod ingest;
pub mod launch_task;
pub mod media;
pub mod mhd;
pub(crate) mod orders;
pub mod outcome;
pub mod owned;
mod part;
pub mod party;
pub mod patients;
pub mod programs;
pub mod references;
pub mod reply;
pub mod request;
pub mod requests;
pub mod search;
pub mod status;
pub mod summary;
pub mod switch;

use std::sync::Arc;

use ferrobridge_fhirpath::eval::limits::Limits;
use fhirconnect::engine::demographics::Demographics;
use fhirconnect::engine::demographics::IssuerDemographics;
use fhirconnect::engine::demographics::NoDemographics;

use axum::Router;
use axum::routing::get;
use axum::routing::post;
use axum::routing::put;

use crate::cdr::CdrClient;
use crate::facade::programs::Programs;
use crate::identity::claims::Claims;
use crate::identity::store::Store;
use crate::mount::BASE_PATH;
use crate::terminology::Translator;
use ferrohealth_usage_report::window::Window;

/// The custodian of the documents the bridge writes: the healthcare
/// provider that holds the records behind the CDR.
///
/// FHIR R4 `Composition.custodian` is the organisation "responsible for
/// ongoing maintenance of and access to the composition/document
/// information", and HL7 Europe EU Health Data API
/// `EehrxfMhdDocumentReference` requires `DocumentReference.custodian`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Custodian {
    /// Its name.
    pub name: String,
    /// Its identifier's system.
    pub system: String,
    /// Its identifier's value.
    pub value: String,
}

impl Custodian {
    /// The `Organization` that names the custodian.
    #[must_use]
    pub fn organization(&self) -> fhir_types::r4::organization::Organization {
        fhir_types::r4::organization::Organization {
            identifier: vec![fhir_types::r4::identifier::Identifier {
                system: Some(self.system.as_str().into()),
                value: Some(self.value.as_str().into()),
                ..fhir_types::r4::identifier::Identifier::default()
            }],
            name: Some(self.name.as_str().into()),
            ..fhir_types::r4::organization::Organization::default()
        }
    }
}

/// What one facade deployment was configured with.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The absolute FHIR service base, as a client sees it.
    ///
    /// `Location` is written under this.
    pub base_url: String,
    /// Whether an unknown subject gets an EHR on its first write.
    pub ehr_policy: crate::identity::ehr::Policy,
    /// The link between a FHIR subject and its EHR: the namespace, the id
    /// form and the `PARTY_REF.type`.
    pub subject: crate::identity::subject::SubjectLink,
    /// The `AUDIT_DETAILS.system_id` every commit records.
    pub system_id: String,
    /// The `COMPOSITION.language` the facade writes, an ISO 639-1 code.
    ///
    /// `engine/defaults-for-fields.adoc` puts the composer and the context
    /// start time on the engine and every other field on "the project
    /// performing the mapping", so this deployment states it. There is no
    /// correct default for the language of a clinical record, so the
    /// configuration has none.
    pub language: String,
    /// The `COMPOSITION.territory` the facade writes, an ISO 3166-1 code.
    pub territory: String,
    /// The `Identifier.system` whose identifier a `mappingCode` function writes
    /// as `EHR_STATUS.subject.external_ref`, `None` when the deployment names
    /// none.
    ///
    /// The RM leaves which identifier the reference holds to the deployment: it
    /// "can be used to contain a direct reference to the subject in a
    /// demographic or identity service" (openEHR RM EHR IM Release 1.1.0, the
    /// `EHR_STATUS` class).
    pub ehr_status_system: Option<String>,
    /// The custodian every document the bridge writes names: the healthcare
    /// provider that holds the records behind the CDR, the health data
    /// holder of Regulation (EU) 2025/327, never the bridge.
    pub custodian: Custodian,
}

/// The programs and search declarations of one load, which a reload swaps
/// whole (no specification governs this: our own design).
#[derive(Debug)]
pub struct Mappings {
    /// The compiled programs.
    programs: Arc<Programs>,
    /// The search declarations, by resource type.
    search: Arc<search::Catalog>,
}

impl Mappings {
    /// Returns the compiled programs.
    #[must_use]
    pub fn programs(&self) -> &Programs {
        &self.programs
    }

    /// Returns the search declarations.
    #[must_use]
    pub fn search(&self) -> &search::Catalog {
        &self.search
    }
}

/// Everything a facade handler reaches.
#[derive(Debug)]
pub struct Facade {
    /// The programs and search declarations, swapped whole on a reload.
    mappings: std::sync::RwLock<Arc<Mappings>>,
    /// The identity map.
    store: Arc<dyn Store>,
    /// The source keys the in-flight deliveries into that map hold.
    claims: Claims,
    /// The CDR client.
    client: CdrClient,
    /// What the deployment configured.
    settings: Settings,
    /// The page sizes a search answers with.
    limits: search::Limits,
    /// The identifier resolve a chained `patient.identifier` runs, when one is
    /// configured.
    identifier: Option<search::identifier::IdentifierSearch>,
    /// The identifier queries the party types are searched with, when the
    /// deployment configures them.
    party_search: Option<search::party::PartySearch>,
    /// The issuers of the binding keys a party the facade never writes
    /// carries.
    binding_issuers: Vec<String>,
    /// The terminology server every `conceptmap` code translates through.
    translator: Translator,
    /// What may be fetched to resolve a reference the request does not carry.
    references: references::Policy,
    /// The usage report's window the ingest and the renders count mapping
    /// failures in.
    usage: Arc<Window>,
    /// The traffic record a write through this facade and a read or search
    /// count each resource in.
    traffic: Arc<crate::traffic::Traffic>,
    /// The failures queue a write the mapping refuses enters, when the
    /// bridge keeps one.
    failures: Option<Arc<crate::failures::queue::Queue>>,
    /// The demographics endpoint every run resolves a party reference
    /// through: the ids of this FHIR server.
    demographics: Arc<dyn Demographics>,
    /// The access directive exchange, when `Consent` is served.
    consent: Option<crate::consent::exchange::Settings>,
    /// The SMART App State store, when `Basic` is the App State endpoint.
    app_state: Option<Arc<owned::OwnedStore>>,
    /// The launch `Task` store, when `Task` is the launch endpoint.
    launch_tasks: Option<Arc<owned::OwnedStore>>,
    /// The CORS policy of the FHIR base.
    cors: cors::Cors,
    /// The patient summary, when `Patient/$summary` is served.
    summary: Option<Arc<summary::Summary>>,
    /// The endpoints served as `Endpoint` beside the FHIR base, when
    /// `Endpoint` serves them.
    endpoints: Option<endpoint::Endpoints>,
    /// Whether the IHE MHD Document Responder is served.
    mhd: bool,
    /// The bounds the FHIRPath of a search include is evaluated within.
    fhirpath: Limits,
}

/// Returns the demographics endpoint of a facade at `settings.base_url`: the
/// ids of this FHIR server, the fallback `engine/demographics.adoc` names when
/// no demographics service is implemented.
fn demographics_of(settings: &Settings) -> Arc<dyn Demographics> {
    match IssuerDemographics::new(&settings.base_url) {
        Ok(port) => Arc::new(port),
        // NOTE: no specification governs this: our own design; `[facade] base_url` is checked
        // at boot, and a base that still cannot issue refuses every reference rather than drop one.
        Err(_) => Arc::new(NoDemographics),
    }
}

impl Facade {
    /// Returns a facade over `programs`, `store` and `client`.
    #[must_use]
    pub fn new(
        programs: Programs,
        store: Arc<dyn Store>,
        client: CdrClient,
        settings: Settings,
    ) -> Self {
        Self {
            mappings: std::sync::RwLock::new(Arc::new(Mappings {
                programs: Arc::new(programs),
                search: Arc::new(search::Catalog::default()),
            })),
            store,
            claims: Claims::new(),
            client,
            demographics: demographics_of(&settings),
            settings,
            limits: search::Limits::default(),
            identifier: None,
            party_search: None,
            binding_issuers: Vec::new(),
            translator: Translator::default(),
            references: references::Policy::default(),
            usage: Arc::new(crate::usage_report::window()),
            traffic: Arc::new(crate::traffic::Traffic::new(jiff::tz::TimeZone::UTC)),
            failures: None,
            consent: None,
            app_state: None,
            launch_tasks: None,
            cors: cors::Cors::default(),
            summary: None,
            endpoints: None,
            mhd: false,
            fhirpath: Limits::default(),
        }
    }

    /// Returns this facade serving `Consent` over the CDR's `EHR_ACCESS`
    /// under `consent`, `None` serving no `Consent`.
    #[must_use]
    pub fn with_consent(mut self, consent: Option<crate::consent::exchange::Settings>) -> Self {
        self.consent = consent;
        self
    }

    /// Returns this facade serving SMART App State as `Basic` over `store`,
    /// `None` serving none.
    #[must_use]
    pub fn with_app_state(mut self, store: Option<Arc<owned::OwnedStore>>) -> Self {
        self.app_state = store;
        self
    }

    /// Returns the SMART App State store, when `Basic` is the App State
    /// endpoint.
    #[must_use]
    pub fn app_state(&self) -> Option<&owned::OwnedStore> {
        self.app_state.as_deref()
    }

    /// Returns this facade serving SMART launch `Task`s over `store`, `None`
    /// serving none.
    #[must_use]
    pub fn with_launch_tasks(mut self, store: Option<Arc<owned::OwnedStore>>) -> Self {
        self.launch_tasks = store;
        self
    }

    /// Returns the launch `Task` store, when `Task` is the launch endpoint.
    #[must_use]
    pub fn launch_tasks(&self) -> Option<&owned::OwnedStore> {
        self.launch_tasks.as_deref()
    }

    /// Returns this facade serving its FHIR base and `endpoints` as
    /// `Endpoint`, `None` serving none.
    #[must_use]
    pub fn with_endpoints(mut self, endpoints: Option<endpoint::Endpoints>) -> Self {
        self.endpoints = endpoints;
        self
    }

    /// Returns the endpoints served as `Endpoint` beside the FHIR base, when
    /// `Endpoint` serves them.
    #[must_use]
    pub const fn endpoints(&self) -> Option<&endpoint::Endpoints> {
        self.endpoints.as_ref()
    }

    /// Returns this facade serving the IHE MHD Document Responder when `on`.
    #[must_use]
    pub const fn with_mhd(mut self, on: bool) -> Self {
        self.mhd = on;
        self
    }

    /// Whether the IHE MHD Document Responder is served.
    #[must_use]
    pub const fn mhd(&self) -> bool {
        self.mhd
    }

    /// Returns the resource types the facade serves itself rather than
    /// through a program.
    #[must_use]
    pub fn owned_types(&self) -> Vec<&'static str> {
        [
            (self.app_state.is_some(), app_state::BASIC),
            (self.launch_tasks.is_some(), launch_task::TASK),
            (self.endpoints.is_some(), endpoint::ENDPOINT),
            (self.mhd, mhd::DOCUMENT_REFERENCE),
            (self.mhd, mhd::LIST),
        ]
        .into_iter()
        .filter_map(|(on, resource_type)| on.then_some(resource_type))
        .collect()
    }

    /// Returns this facade serving `Patient/$summary` from `summary`, `None`
    /// serving no summary.
    #[must_use]
    pub fn with_summary(mut self, summary: Option<summary::Summary>) -> Self {
        self.summary = summary.map(Arc::new);
        self
    }

    /// Returns the patient summary, when `Patient/$summary` is served.
    #[must_use]
    pub fn summary(&self) -> Option<&summary::Summary> {
        self.summary.as_deref()
    }

    /// Returns this facade admitting the origins of `cors` on its REST routes.
    #[must_use]
    pub fn with_cors(mut self, cors: cors::Cors) -> Self {
        self.cors = cors;
        self
    }

    /// Returns the facade evaluating the FHIRPath of a search include within
    /// `limits`, [`Limits::default`] otherwise.
    #[must_use]
    pub const fn with_fhirpath(mut self, limits: Limits) -> Self {
        self.fhirpath = limits;
        self
    }

    /// Returns the bounds the FHIRPath of a search include is evaluated
    /// within.
    #[must_use]
    pub const fn fhirpath(&self) -> &Limits {
        &self.fhirpath
    }

    /// Returns the CORS policy of the FHIR base.
    #[must_use]
    pub const fn cors(&self) -> &cors::Cors {
        &self.cors
    }

    /// Returns the access directive exchange, when `Consent` is served.
    #[must_use]
    pub const fn consent(&self) -> Option<&crate::consent::exchange::Settings> {
        self.consent.as_ref()
    }

    /// Returns this facade counting every unit its programs refuse to map,
    /// on ingest through any face and on a read or search, in `usage`, the
    /// window the server's usage report takes.
    #[must_use]
    pub fn with_usage(mut self, usage: Arc<Window>) -> Self {
        self.usage = usage;
        self
    }

    /// Returns this facade counting each resource it writes or renders in
    /// `traffic`.
    #[must_use]
    pub fn with_traffic(mut self, traffic: Arc<crate::traffic::Traffic>) -> Self {
        self.traffic = traffic;
        self
    }

    /// Returns this facade keeping each write the mapping refuses in the
    /// failures `queue`.
    #[must_use]
    pub fn with_failures(mut self, queue: Arc<crate::failures::queue::Queue>) -> Self {
        self.failures = Some(queue);
        self
    }

    /// Returns this facade translating every `conceptmap` code through
    /// `translator`, on every read, write and `$validate` and on the HL7 v2
    /// face that writes through it.
    ///
    /// A facade built without it translates through no server, so a
    /// `conceptmap` refuses.
    #[must_use]
    pub fn with_translator(mut self, translator: Translator) -> Self {
        self.translator = translator;
        self
    }

    /// Returns the usage report's window the facade counts mapping failures
    /// in.
    #[must_use]
    pub fn usage(&self) -> &Window {
        &self.usage
    }

    /// Returns the failures queue a refused write enters, when there is one.
    #[must_use]
    pub fn failures(&self) -> Option<&crate::failures::queue::Queue> {
        self.failures.as_deref()
    }

    /// Returns the traffic record the facade counts each resource in.
    #[must_use]
    pub fn traffic(&self) -> &crate::traffic::Traffic {
        &self.traffic
    }

    /// Returns the demographics endpoint every run resolves a party reference
    /// through.
    #[must_use]
    pub fn demographics(&self) -> &dyn Demographics {
        self.demographics.as_ref()
    }

    /// Returns the terminology server the engine runs translate through.
    #[must_use]
    pub const fn translator(&self) -> &Translator {
        &self.translator
    }

    /// Returns what resolves a subject to its person for one request,
    /// reading parties through `client` and asking the identity source on
    /// behalf of the caller `access` names.
    #[must_use]
    pub fn patients<'a>(
        &'a self,
        client: &'a CdrClient,
        access: &ferrohealth_smart::resource::Access,
    ) -> patients::Patients<'a> {
        patients::Patients {
            link: &self.settings.subject,
            store: self.store.as_ref(),
            programs: self.programs(),
            client,
            renders: self.renders(),
            on_behalf: patients::on_behalf(access),
            asked: std::sync::Mutex::default(),
            unknown: std::sync::atomic::AtomicBool::default(),
            withheld: std::sync::atomic::AtomicBool::default(),
        }
    }

    /// Returns what a party is rendered through: the terminology server and
    /// the demographics endpoint.
    #[must_use]
    pub fn renders(&self) -> (&Translator, &dyn Demographics) {
        (&self.translator, self.demographics.as_ref())
    }

    /// Returns this facade resolving a reference the request does not carry
    /// under `policy`.
    ///
    /// A facade built without it reads a relative reference to a resource it
    /// committed and fetches no absolute one.
    #[must_use]
    pub fn with_references(mut self, policy: references::Policy) -> Self {
        self.references = policy;
        self
    }

    /// Returns what may be fetched to resolve a reference.
    #[must_use]
    pub const fn references(&self) -> &references::Policy {
        &self.references
    }

    /// Returns this facade answering search as `catalog` declares, with the
    /// page sizes of `limits`.
    ///
    /// A facade built without it answers no search, and its
    /// `CapabilityStatement` declares none.
    #[must_use]
    pub fn with_search(mut self, catalog: search::Catalog, limits: search::Limits) -> Self {
        let programs = Arc::clone(&self.mappings().programs);
        self.mappings = std::sync::RwLock::new(Arc::new(Mappings {
            programs,
            search: Arc::new(catalog),
        }));
        self.limits = limits;
        self
    }

    /// Returns the programs and search declarations a request runs on, taken
    /// once at its entry so a reload never changes them under it.
    #[must_use]
    pub fn mappings(&self) -> Arc<Mappings> {
        // NOTE: no specification governs this: our own design; the lock only
        // guards an `Arc` swap, so a poisoned lock still holds a whole set.
        Arc::clone(
            &self
                .mappings
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Replaces the programs and search declarations every later request runs
    /// on; a request in flight finishes on the set it took.
    pub fn replace(&self, programs: Programs, catalog: search::Catalog) {
        let next = Arc::new(Mappings {
            programs: Arc::new(programs),
            search: Arc::new(catalog),
        });
        *self
            .mappings
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = next;
    }

    /// Returns the search declarations of the current set.
    #[must_use]
    pub fn search(&self) -> Arc<search::Catalog> {
        Arc::clone(&self.mappings().search)
    }

    /// Returns the page sizes a search answers with and its count budget.
    #[must_use]
    pub const fn search_limits(&self) -> search::Limits {
        self.limits
    }

    /// Returns this facade resolving a chained `patient.identifier` or
    /// `subject.identifier` through `identifier`, the configured query of
    /// Cadasto's experimental AQL demographic extension.
    ///
    /// A facade built without it supports no chained parameter.
    #[must_use]
    pub fn with_identifier_search(
        mut self,
        identifier: Option<search::identifier::IdentifierSearch>,
    ) -> Self {
        self.identifier = identifier;
        self
    }

    /// Returns the identifier resolve a chained search runs, when one is
    /// configured.
    #[must_use]
    pub const fn identifier_search(&self) -> Option<&search::identifier::IdentifierSearch> {
        self.identifier.as_ref()
    }

    /// Returns this facade searching party types by `identifier` through
    /// `party_search`, the configured queries of Cadasto's experimental AQL
    /// demographic extension.
    ///
    /// A facade built without it offers no search on a party type.
    #[must_use]
    pub fn with_party_search(mut self, party_search: Option<search::party::PartySearch>) -> Self {
        self.party_search = party_search;
        self
    }

    /// Returns this facade refusing to write a party that carries an
    /// identifier of one of `issuers`, the issuers of the binding keys the CDR
    /// binds a login to.
    #[must_use]
    pub fn with_binding_issuers(mut self, issuers: Vec<String>) -> Self {
        self.binding_issuers = issuers;
        self
    }

    /// Returns the issuers of the binding keys a party the facade never writes
    /// carries.
    #[must_use]
    pub fn binding_issuers(&self) -> &[String] {
        &self.binding_issuers
    }

    /// Returns the queries the party types are searched with, when they are
    /// configured.
    #[must_use]
    pub const fn party_search(&self) -> Option<&search::party::PartySearch> {
        self.party_search.as_ref()
    }

    /// Returns the compiled programs of the current set.
    #[must_use]
    pub fn programs(&self) -> Arc<Programs> {
        Arc::clone(&self.mappings().programs)
    }

    /// Returns the identity map.
    #[must_use]
    pub fn store(&self) -> &dyn Store {
        self.store.as_ref()
    }

    /// Returns a handle on the identity map, for the readiness probe.
    #[must_use]
    pub fn store_handle(&self) -> Arc<dyn Store> {
        Arc::clone(&self.store)
    }

    /// Returns the CDR client.
    #[must_use]
    pub const fn client(&self) -> &CdrClient {
        &self.client
    }

    /// Returns the CDR client one request calls through.
    ///
    /// The inbound `X-Request-Id` travels onto every outbound call, so one
    /// correlation identifier covers the request and the CDR calls it makes.
    /// Under `[cdr.endpoint.credentials.onward]` the calls carry the token the caller
    /// behind `access` was exchanged for ([`CdrClient::for_caller`]).
    ///
    /// # Errors
    ///
    /// Returns the refusal of a caller the onward lane does not carry or
    /// whose exchange failed (`crate::facade::status::onward`); the request
    /// then reaches the CDR under no credential at all.
    pub async fn client_for(
        &self,
        headers: &http::HeaderMap,
        access: &ferrohealth_smart::resource::Access,
    ) -> Result<CdrClient, reply::Refusal> {
        let client = headers
            .get(ferrohealth_server::request_id::HEADER)
            .and_then(|value| value.to_str().ok())
            .and_then(|text| crate::cdr::ids::RequestId::new(text).ok())
            .map_or_else(|| self.client.clone(), |id| self.client.with_request_id(id));
        client.for_caller(access, headers).await.map_err(|refusal| {
            handlers::write::refuse(&status::onward::of_onward_refusal(&refusal))
        })
    }

    /// Returns what the deployment configured.
    #[must_use]
    pub const fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Returns the claims the deliveries of this deployment hold while they
    /// commit.
    #[must_use]
    pub const fn claims(&self) -> &Claims {
        &self.claims
    }

    /// Returns the ingest service over this facade, calling the CDR through
    /// `client`.
    ///
    /// A handler passes [`Facade::client_for`] so one request's CDR calls
    /// carry its request id; another face passes [`Facade::client`] or a
    /// client of its own.
    #[must_use]
    pub fn ingest(&self, client: CdrClient) -> ingest::Ingest<'_> {
        self.ingest_under(client, &self.settings)
    }

    /// Returns the ingest service over this facade's programs, identity map
    /// and claims, calling the CDR through `client` under `settings`.
    ///
    /// A face whose deployment states its own EHR policy passes settings of
    /// its own; the identity map and the claims stay the facade's, so one
    /// source delivered through two faces is recognised by both.
    #[must_use]
    pub fn ingest_under<'a>(
        &'a self,
        client: CdrClient,
        settings: &'a Settings,
    ) -> ingest::Ingest<'a> {
        ingest::Ingest::new(
            self.programs(),
            self.store.as_ref(),
            &self.claims,
            client,
            settings,
        )
        .with_translator(&self.translator)
        .with_usage(&self.usage)
        .with_demographics(self.demographics.as_ref())
    }
}

/// Returns the routes of the FHIR operations of the facade.
fn operations() -> Router<Arc<Facade>> {
    Router::new()
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/$validate"),
            post(handlers::validate_route),
        )
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/$document"),
            get(handlers::document_type_route),
        )
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/$summary"),
            get(summary::type_route),
        )
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/$bppc"),
            post(handlers::exchange_import_route).get(handlers::exchange_export_route),
        )
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/$appc"),
            post(handlers::exchange_import_route).get(handlers::exchange_export_route),
        )
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/{{id}}/$document"),
            get(handlers::document_route),
        )
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/{{id}}/$summary"),
            get(summary::route),
        )
}

/// Returns the facade's routes, mounted under [`BASE_PATH`].
///
/// Only what is implemented is mounted: the conformance statement, a
/// type-level create and search (`GET` and `POST _search`), `$validate`, an
/// instance read and update, a vread, `Composition/$document`, and a
/// system-level transaction. Batch has
/// no route, so a request for it answers `404`
/// (<https://hl7.org/fhir/R4/http.html>). `shape`
/// says whether the same router serves the FHIRconnect operations, whether
/// the HL7 v2 face runs and which authorization server guards the facade,
/// which the conformance statement declares only then, and `operator` is the
/// operator scope `$validate` admits. With App State on, `Basic` is mounted as its endpoint
/// ([`app_state`]) ahead of the generic routes, and with launch `Task`s on,
/// `Task` ([`launch_task`]). `$summary` answers only with the
/// patient summary on ([`summary`]).
pub fn routes(
    facade: Arc<Facade>,
    shape: capability::Shape,
    operator: guard::OperatorScope,
) -> Router {
    let shape = Arc::new(shape);
    let router = Router::new()
        .route(
            &format!("{BASE_PATH}/metadata"),
            get(
                move |axum::extract::State(facade): axum::extract::State<Arc<Facade>>,
                      headers: http::HeaderMap,
                      uri: http::Uri| {
                    let shape = Arc::clone(&shape);
                    async move { handlers::metadata_route(&facade, &headers, &uri, &shape) }
                },
            ),
        )
        .route(BASE_PATH, post(handlers::transaction_route))
        .route(
            &format!("{BASE_PATH}/{{resource_type}}"),
            post(handlers::create_route)
                .get(handlers::search_route)
                .put(handlers::conditional_update_route),
        )
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/_search"),
            post(handlers::search_form_route),
        )
        .merge(operations())
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/{{id}}/_history/{{vid}}"),
            get(handlers::vread_route),
        )
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/{{id}}"),
            get(handlers::read_route)
                .put(handlers::update_route)
                .delete(handlers::party_only_route),
        )
        .route(
            &format!("{BASE_PATH}/{{resource_type}}/{{id}}/_history"),
            get(handlers::party_only_route),
        )
        .layer(axum::Extension(operator));
    let router = if facade.app_state().is_some() {
        router
            .route(
                &format!("{BASE_PATH}/Basic"),
                post(app_state::interactions::create)
                    .get(owned::answer::search(app_state::interactions::searched)),
            )
            .route(
                &format!("{BASE_PATH}/Basic/_search"),
                post(owned::answer::search(app_state::interactions::searched)),
            )
            .route(
                &format!("{BASE_PATH}/Basic/{{id}}"),
                put(app_state::interactions::update).delete(app_state::interactions::delete),
            )
    } else {
        router
    };
    let router = if facade.launch_tasks().is_some() {
        router
            .route(
                &format!("{BASE_PATH}/Task"),
                post(launch_task::interactions::create)
                    .get(owned::answer::search(launch_task::interactions::searched)),
            )
            .route(
                &format!("{BASE_PATH}/Task/_search"),
                post(owned::answer::search(launch_task::interactions::searched)),
            )
            .route(
                &format!("{BASE_PATH}/Task/{{id}}"),
                get(launch_task::interactions::read),
            )
    } else {
        router
    };
    router.with_state(facade)
}
