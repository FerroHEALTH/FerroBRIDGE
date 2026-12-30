// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What every handler shares: the health registry, the lifecycle and the log
//! allowlist.

use std::sync::Arc;

use crate::indicators;
use crate::mappings::shipped::provision::Keeper;
use crate::operations::lane::{OperationsLane, OperationsOff};
use ferrohealth_health::lifecycle::Lifecycle;
use ferrohealth_health::registry::{HealthIndicator, Registry};

use crate::connections::{About, Checks};

mod build;
mod samples;

/// Why the lanes could not be built from the resolved settings.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BuildError {
    /// An upstream client or a lane refused the settings it was handed.
    #[error(transparent)]
    Config(#[from] crate::config::error::Error),
    /// The state store could not be opened or migrated.
    #[error("the state store could not be opened")]
    Store {
        /// Why it could not, the database's own error included.
        #[source]
        source: crate::store::StoreError,
    },
    /// The mapping set the operations lane runs did not load.
    #[error("the mapping set could not be loaded")]
    Mappings {
        /// Why it did not load, the template and upstream status included.
        #[source]
        source: Box<crate::mappings::Error>,
    },
    /// The notifier could not be built.
    #[error("the notifier could not be built")]
    Notifier(#[from] crate::notify::BuildError),
}

/// Whether each HL7 v2 listener accepts: the TLS one and the plain one, each
/// when it runs.
#[derive(Debug, Clone, Default)]
struct Hl7v2Listeners {
    /// The TLS listener, when a sender sends over TLS.
    tls: Option<crate::hl7v2::Listening>,
    /// The plain listener, when one is configured.
    plain: Option<crate::hl7v2::Listening>,
}

/// The state the router is built over.
#[derive(Debug)]
pub struct AppState {
    /// The indicators readiness runs.
    health: Registry,
    /// The last checks of every indicator, which the connections list reads.
    checks: Arc<Checks>,
    /// Today's calls to the CDR and the terminology server.
    calls: Arc<crate::connections::calls::Calls>,
    /// The FHIR facade's requests, refusals and scopes.
    facade_requests: Arc<crate::facade::requests::Requests>,
    /// The HL7 v2 face's messages by type.
    hl7v2_messages: Arc<crate::hl7v2::messages::Messages>,
    /// Where the process is in its life: booting, serving or draining.
    lifecycle: Lifecycle,
    /// The query parameter names whose values may reach the request log.
    logged_query_parameters: Vec<String>,
    /// The FHIR facade, when its lane is on.
    ///
    /// A disabled facade is `None` and mounts no route, so a request answers
    /// `404` rather than `403` (no specification governs this: our own design).
    facade: Option<Arc<crate::facade::Facade>>,
    /// The FHIRconnect operations lane, when a mapping set is configured.
    operations: Option<Arc<OperationsLane>>,
    /// Why the operations are not served, when [`Self::operations`] is
    /// `None`.
    operations_off: OperationsOff,
    /// The lanes the boot summary reported, for `GET /health/info`.
    lanes: Vec<crate::startup::Lane>,
    /// Whether the HL7 v2 listeners accept, when the face runs.
    hl7v2: Option<Hl7v2Listeners>,
    /// The OMOP ETL run history the operator API reads, when `[cdm]` is set,
    /// and the launcher of its runs, when the bridge can run one.
    etl: crate::operator::etl::Etl,
    /// The HL7 v2 face's `ConceptMap` directory, when the face runs.
    concept_maps: Option<Arc<crate::hl7v2::directory::Directory>>,
    /// The HL7 v2 face, which the operator API's dry run runs a message
    /// through, when the face runs.
    hl7v2_face: Option<Arc<crate::hl7v2::Face>>,
    /// The resource server, when inbound authentication is on.
    auth: Option<Arc<crate::smart::Smart>>,
    /// The requests the usage report counts, recorded by the request log.
    usage: Arc<ferrohealth_usage_report::window::Window>,
    /// What each lane mapped, refused and delivered, which the overview reads.
    traffic: Arc<crate::traffic::Traffic>,
    /// The operator API, when `[operator] enabled` mounts it.
    operator: Option<Arc<crate::operator::Operator>>,
    /// The one client of the `[cdr]` CDR, when one is configured, shared by
    /// readiness and every lane that reaches the CDR.
    cdr: Option<crate::cdr::CdrClient>,
    /// The one client of the `[terminology]` server, when one is configured,
    /// shared by readiness and every lane that translates.
    terminology: Option<ferrobridge_term::client::Client>,
    /// The terminology server's answers every lane shares, when
    /// `[terminology.cache]` keeps them.
    terminology_cache: Option<Arc<crate::terminology::cache::Cache>>,
    /// The access-record lane, when `[audit]` turns it on.
    access_log: Option<Arc<crate::audit::AccessLog>>,
    /// The person's SMART Health Links, when they are served.
    links: Option<Arc<crate::shl::Links>>,
    /// The change-feed consumers the operator API reports, when any runs.
    change_feed: Option<Arc<crate::change_feed::report::Report>>,
    /// The state store, when `[state]` is configured.
    store: Option<crate::store::Store>,
    /// The runtime settings registers of the state store.
    registers: Option<Arc<crate::settings::Registers>>,
    /// The notifier, when the state store holds its register.
    notifier: Option<Arc<crate::notify::Notifier>>,
    /// The operator action record of the state store.
    journal: Option<Arc<crate::operator::journal::Journal>>,
    /// The test cases of the state store.
    test_cases: Option<Arc<crate::mappings::test_cases::TestCases>>,
    /// The FHIR packages of `[facade] packages`, when configured.
    packages: Option<Arc<ferrobridge_validator::set::PackageSet>>,
    /// The OMOP dry run, when the bridge has `[cdm]` and `[etl]`.
    dry_run: Option<Arc<crate::etl::dry_run::DryRun>>,
    /// The inbound sources, when `[state]` is configured.
    sources: Option<Arc<crate::sources::Sources>>,
    /// The inbound intake, when `[inbound]` is on.
    intake: Option<Arc<crate::inbound::intake::Intake>>,
    /// The identity source's pseudonym cache, when it runs.
    pseudonyms: Option<Arc<crate::identity_source::Running>>,
    /// What finds and moves the compositions an undone merge left in the record
    /// of another person, when the facade runs over a state store.
    misfiled: Option<Arc<crate::misfiled::Misfiled>>,
    /// The templates of the shipped mapping sets in the CDR, when the facade
    /// runs any.
    shipped: Option<Arc<Keeper>>,
}

impl AppState {
    /// Returns a state with `health` as its registry and no logged query
    /// parameter.
    #[must_use]
    pub fn with_health(health: Registry) -> Self {
        Self {
            health,
            checks: Arc::default(),
            calls: Arc::new(crate::connections::calls::Calls::new(
                jiff::tz::TimeZone::system(),
            )),
            facade_requests: Arc::default(),
            hl7v2_messages: Arc::default(),
            lifecycle: Lifecycle::default(),
            logged_query_parameters: Vec::new(),
            facade: None,
            operations: None,
            operations_off: OperationsOff::default(),
            lanes: Vec::new(),
            hl7v2: None,
            etl: crate::operator::etl::Etl::default(),
            concept_maps: None,
            hl7v2_face: None,
            auth: None,
            usage: Arc::new(crate::usage_report::window()),
            traffic: Arc::new(crate::traffic::Traffic::new(jiff::tz::TimeZone::system())),
            operator: None,
            cdr: None,
            terminology: None,
            terminology_cache: None,
            change_feed: None,
            access_log: None,
            links: None,
            pseudonyms: None,
            misfiled: None,
            shipped: None,
            store: None,
            registers: None,
            notifier: None,
            journal: None,
            test_cases: None,
            packages: None,
            dry_run: None,
            sources: None,
            intake: None,
        }
    }

    /// Returns this state serving the person's SMART Health Links through
    /// `links`.
    #[must_use]
    pub fn with_links(mut self, links: Arc<crate::shl::Links>) -> Self {
        self.links = Some(links);
        self
    }

    /// Returns this state running the identity source's pseudonym cache.
    #[must_use]
    pub fn with_pseudonyms(mut self, running: Arc<crate::identity_source::Running>) -> Self {
        self.pseudonyms = Some(running);
        self
    }

    /// Returns the identity source's pseudonym cache, when it runs.
    #[must_use]
    pub fn pseudonyms(&self) -> Option<&Arc<crate::identity_source::Running>> {
        self.pseudonyms.as_ref()
    }

    /// Returns this state finding and moving what an undone merge left in the
    /// record of another person through `misfiled`.
    #[must_use]
    pub fn with_misfiled(mut self, misfiled: Arc<crate::misfiled::Misfiled>) -> Self {
        self.misfiled = Some(misfiled);
        self
    }

    /// Returns what finds and moves what an undone merge left in the record of
    /// another person.
    #[must_use]
    pub const fn misfiled(&self) -> Option<&Arc<crate::misfiled::Misfiled>> {
        self.misfiled.as_ref()
    }

    /// Returns the state store, when `[state]` is configured.
    #[must_use]
    pub const fn store(&self) -> Option<&crate::store::Store> {
        self.store.as_ref()
    }

    /// Returns the runtime settings registers, when `[state]` is configured.
    #[must_use]
    pub const fn registers(&self) -> Option<&Arc<crate::settings::Registers>> {
        self.registers.as_ref()
    }

    /// Returns the notifier, when `[state]` is configured.
    #[must_use]
    pub const fn notifier(&self) -> Option<&Arc<crate::notify::Notifier>> {
        self.notifier.as_ref()
    }

    /// Returns the last checks of every indicator.
    #[must_use]
    pub const fn checks(&self) -> &Arc<Checks> {
        &self.checks
    }

    /// Returns this state keeping its runtime settings registers in `store`.
    #[must_use]
    pub fn with_registers(mut self, store: &crate::store::Store) -> Self {
        self.registers = Some(Arc::new(crate::settings::Registers::new(store)));
        self
    }

    /// Returns this state sending its notifications through `notifier`.
    #[must_use]
    pub fn with_notifier(mut self, notifier: Arc<crate::notify::Notifier>) -> Self {
        self.notifier = Some(notifier);
        self
    }

    /// Returns the operator action record, when `[state]` is configured.
    #[must_use]
    pub const fn journal(&self) -> Option<&Arc<crate::operator::journal::Journal>> {
        self.journal.as_ref()
    }

    /// Returns this state keeping its operator action record in `store`.
    #[must_use]
    pub fn with_journal(mut self, store: &crate::store::Store) -> Self {
        self.journal = Some(Arc::new(crate::operator::journal::Journal::new(store)));
        self
    }

    /// Returns this state serving the inbound sources `sources`.
    #[must_use]
    pub fn with_sources(mut self, sources: Arc<crate::sources::Sources>) -> Self {
        self.sources = Some(sources);
        self
    }

    /// Returns this state serving the inbound intake `intake`.
    #[must_use]
    pub fn with_intake(mut self, intake: Arc<crate::inbound::intake::Intake>) -> Self {
        self.intake = Some(intake);
        self
    }

    /// Returns the inbound intake, when `[inbound]` is on.
    #[must_use]
    pub const fn intake(&self) -> Option<&Arc<crate::inbound::intake::Intake>> {
        self.intake.as_ref()
    }

    /// Returns the inbound sources, when `[state]` is configured.
    #[must_use]
    pub const fn sources(&self) -> Option<&Arc<crate::sources::Sources>> {
        self.sources.as_ref()
    }

    /// Returns the links lane, when it is on.
    #[must_use]
    pub const fn links(&self) -> Option<&Arc<crate::shl::Links>> {
        self.links.as_ref()
    }

    /// Returns this state recording every facade access and every committed
    /// HL7 v2 message through `log`.
    #[must_use]
    pub fn with_access_log(mut self, log: Arc<crate::audit::AccessLog>) -> Self {
        self.access_log = Some(log);
        self
    }

    /// Returns the access-record lane, when it is on.
    #[must_use]
    pub const fn access_log(&self) -> Option<&Arc<crate::audit::AccessLog>> {
        self.access_log.as_ref()
    }

    /// Returns this state with `indicator` joining readiness, its checks kept
    /// as the connection `about` describes.
    fn probed(mut self, about: About, indicator: Arc<dyn HealthIndicator>) -> Self {
        self.health = self.health.and(self.checks.watch(about, indicator));
        self
    }

    /// Returns the connections: every indicator with its last checks, and
    /// the lanes that use each.
    #[must_use]
    pub fn connections(&self) -> crate::connections::Listing {
        crate::connections::Listing::new(
            Arc::clone(&self.checks),
            Arc::clone(&self.calls),
            &self.lanes,
        )
    }

    /// Returns this state with `facade` mounted and its store probed.
    ///
    /// The identity-store indicator joins readiness with the facade, so a
    /// deployment that does not run the facade does not report on a store it
    /// has no use for.
    #[must_use]
    pub fn with_facade(mut self, facade: Arc<crate::facade::Facade>) -> Self {
        self = self.probed(
            About::identity_store(),
            Arc::new(indicators::IdentityStore::new(facade.store_handle())),
        );
        let identity = facade.settings().subject.identity();
        if !identity.offers_patient_search() {
            let about = About::patient_index(identity);
            self = self.probed(about, Arc::new(indicators::PatientsUncompared));
        }
        self.facade = Some(facade);
        self
    }

    /// Returns this state with the change-feed consumer `following` reported
    /// to readiness, degraded and never down while it cannot follow, as the
    /// connection `about` describes.
    #[must_use]
    pub fn with_following(
        self,
        following: crate::change_feed::health::Following,
        about: About,
    ) -> Self {
        self.probed(about, Arc::new(following))
    }

    /// Returns this state with the change-feed consumers `report` reported
    /// by the operator API.
    #[must_use]
    pub fn with_change_feed(mut self, report: crate::change_feed::report::Report) -> Self {
        self.change_feed = Some(Arc::new(report));
        self
    }

    /// Returns the change-feed consumers, when any runs.
    #[must_use]
    pub const fn change_feed(&self) -> Option<&Arc<crate::change_feed::report::Report>> {
        self.change_feed.as_ref()
    }

    /// Returns this state with the HL7 v2 listener on `listen` probed and
    /// reported.
    #[must_use]
    pub fn with_hl7v2(mut self, listening: crate::hl7v2::Listening, listen: &str) -> Self {
        self = self.probed(
            About::hl7v2_listener(listen),
            Arc::new(indicators::Hl7v2Listener::new(listening.clone())),
        );
        self.hl7v2.get_or_insert_default().tls = Some(listening);
        self
    }

    /// Returns this state with the HL7 v2 face's plain listener on `listen`
    /// probed and reported.
    #[must_use]
    pub fn with_hl7v2_plain(mut self, listening: crate::hl7v2::Listening, listen: &str) -> Self {
        self = self.probed(
            About::hl7v2_listener(listen),
            Arc::new(indicators::Hl7v2Listener::plain(listening.clone())),
        );
        self.hl7v2.get_or_insert_default().plain = Some(listening);
        self
    }

    /// Returns this state answering the OMOP ETL run history `history` on
    /// the operator API.
    #[must_use]
    pub fn with_etl_history(mut self, history: Arc<crate::etl::history::Store>) -> Self {
        self.etl.history = Some(history);
        self
    }

    /// Returns the OMOP ETL run history, when the bridge has a CDM database.
    #[must_use]
    pub const fn etl_history(&self) -> Option<&Arc<crate::etl::history::Store>> {
        self.etl.history.as_ref()
    }

    /// Returns this state starting the operator's ETL runs through `launcher`.
    #[must_use]
    pub fn with_etl_launcher(mut self, launcher: Arc<crate::etl::launch::Launcher>) -> Self {
        self.etl.launcher = Some(launcher);
        self
    }

    /// Returns the launcher of the operator's ETL runs, when the bridge can
    /// run one.
    #[must_use]
    pub const fn etl_launcher(&self) -> Option<&Arc<crate::etl::launch::Launcher>> {
        self.etl.launcher.as_ref()
    }

    /// Returns this state answering the HL7 v2 face's `ConceptMap`
    /// directory `directory` on the operator API.
    #[must_use]
    pub fn with_concept_maps(mut self, directory: Arc<crate::hl7v2::directory::Directory>) -> Self {
        self.concept_maps = Some(directory);
        self
    }

    /// Returns the HL7 v2 face's `ConceptMap` directory, when the face runs.
    #[must_use]
    pub const fn concept_maps(&self) -> Option<&Arc<crate::hl7v2::directory::Directory>> {
        self.concept_maps.as_ref()
    }

    /// Returns this state running the operator API's HL7 v2 dry run through
    /// `face`.
    #[must_use]
    pub fn with_hl7v2_face(mut self, face: Arc<crate::hl7v2::Face>) -> Self {
        self.hl7v2_face = Some(face);
        self
    }

    /// Returns the HL7 v2 face, when it runs.
    #[must_use]
    pub const fn hl7v2_face(&self) -> Option<&Arc<crate::hl7v2::Face>> {
        self.hl7v2_face.as_ref()
    }

    /// Returns this state with `smart` checking the credential of every guarded
    /// request.
    #[must_use]
    pub fn with_auth(mut self, smart: Arc<crate::smart::Smart>) -> Self {
        self.auth = Some(smart);
        self
    }

    /// Returns this state with `operator` serving the operator API.
    #[must_use]
    pub fn with_operator(mut self, operator: Arc<crate::operator::Operator>) -> Self {
        self.operator = Some(operator);
        self
    }

    /// Returns the operator API, when it is mounted.
    #[must_use]
    pub const fn operator(&self) -> Option<&Arc<crate::operator::Operator>> {
        self.operator.as_ref()
    }

    /// Returns the resource server, when inbound authentication is on.
    #[must_use]
    pub const fn auth(&self) -> Option<&Arc<crate::smart::Smart>> {
        self.auth.as_ref()
    }

    /// Returns whether the HL7 v2 face runs, on either listener.
    #[must_use]
    pub const fn hl7v2_runs(&self) -> bool {
        self.hl7v2.is_some()
    }

    /// Returns whether the HL7 v2 TLS listener accepts, when it runs.
    #[must_use]
    pub fn hl7v2(&self) -> Option<&crate::hl7v2::Listening> {
        self.hl7v2
            .as_ref()
            .and_then(|listeners| listeners.tls.as_ref())
    }

    /// Returns this state with `lanes` as the lanes `GET /health/info`
    /// reports.
    #[must_use]
    pub fn with_lanes(mut self, lanes: Vec<crate::startup::Lane>) -> Self {
        self.lanes = lanes;
        self
    }

    /// Returns the document `GET /health/info` answers: the build facts, the
    /// pins and every lane, the HL7 v2 lane with its listen address, whether
    /// its listener accepts now, and its plain listener.
    #[must_use]
    pub fn info(&self) -> ferrobridge_operator_api::health::Info {
        let lanes = self
            .lanes
            .iter()
            .map(|lane| ferrobridge_operator_api::health::Lane {
                name: lane.name.to_owned(),
                enabled: lane.enabled,
                listen: lane.listen.clone(),
                up: lane
                    .listen
                    .as_ref()
                    .map(|_| self.hl7v2().is_some_and(crate::hl7v2::Listening::is_up)),
                plain: lane.plain_listen.as_ref().map(|listen| {
                    ferrobridge_operator_api::health::PlainListener {
                        listen: listen.clone(),
                        up: self
                            .hl7v2
                            .as_ref()
                            .and_then(|listeners| listeners.plain.as_ref())
                            .is_some_and(crate::hl7v2::Listening::is_up),
                    }
                }),
                sources_without_domains: self
                    .sources()
                    .filter(|_| lane.name == "hl7v2")
                    .map_or_default(|sources| sources.undomained()),
            })
            .collect();
        crate::build_info::info(lanes)
    }

    /// Returns the facade, when its lane is on.
    #[must_use]
    pub fn facade(&self) -> Option<&Arc<crate::facade::Facade>> {
        self.facade.as_ref()
    }

    /// Returns this state with `names` as the query parameters it may log.
    #[must_use]
    pub fn logging_query_parameters(mut self, names: Vec<String>) -> Self {
        self.logged_query_parameters = names;
        self
    }

    /// Returns this state with `lane` serving the FHIRconnect operations.
    #[must_use]
    pub fn serving_operations(mut self, lane: OperationsLane) -> Self {
        self.operations = Some(Arc::new(lane));
        self
    }

    /// Returns the FHIRconnect operations lane, when one is configured.
    #[must_use]
    pub fn operations(&self) -> Option<&OperationsLane> {
        self.operations.as_deref()
    }

    /// Returns a shared handle on the operations lane, for the reload that
    /// swaps its programs.
    #[must_use]
    pub const fn operations_handle(&self) -> Option<&Arc<OperationsLane>> {
        self.operations.as_ref()
    }

    /// Returns the keeper of the shipped templates in the CDR, when the facade
    /// runs a shipped set.
    #[must_use]
    pub const fn shipped(&self) -> Option<&Arc<Keeper>> {
        self.shipped.as_ref()
    }

    /// Returns the client of the `[cdr]` CDR, `None` when none is configured.
    #[must_use]
    pub const fn cdr(&self) -> Option<&crate::cdr::CdrClient> {
        self.cdr.as_ref()
    }

    /// Returns the client of the `[terminology]` server, `None` when none is
    /// configured.
    #[must_use]
    pub const fn terminology(&self) -> Option<&ferrobridge_term::client::Client> {
        self.terminology.as_ref()
    }

    /// Returns the terminology server's answers every lane shares, `None`
    /// when no server is configured or `[terminology.cache]` turns it off.
    #[must_use]
    pub const fn terminology_cache(&self) -> Option<&Arc<crate::terminology::cache::Cache>> {
        self.terminology_cache.as_ref()
    }

    /// Returns the indicators readiness runs.
    #[must_use]
    pub const fn health(&self) -> &Registry {
        &self.health
    }

    /// Returns the lifecycle the health routes and the drain share.
    #[must_use]
    pub const fn lifecycle(&self) -> &Lifecycle {
        &self.lifecycle
    }

    /// Returns the query parameter names whose values may reach the log.
    #[must_use]
    pub fn logged_query_parameters(&self) -> &[String] {
        &self.logged_query_parameters
    }

    /// Returns the lanes the boot summary reported.
    #[must_use]
    pub fn lanes(&self) -> &[crate::startup::Lane] {
        &self.lanes
    }

    /// Returns the window the request log records the usage report's
    /// request counts into.
    #[must_use]
    pub const fn usage_window(&self) -> &Arc<ferrohealth_usage_report::window::Window> {
        &self.usage
    }

    /// Returns the HL7 v2 face's message record.
    #[must_use]
    pub const fn hl7v2_messages(&self) -> &Arc<crate::hl7v2::messages::Messages> {
        &self.hl7v2_messages
    }

    /// Returns the FHIR facade's request record.
    #[must_use]
    pub const fn facade_requests(&self) -> &Arc<crate::facade::requests::Requests> {
        &self.facade_requests
    }

    /// Returns the traffic record every lane counts into.
    #[must_use]
    pub const fn traffic(&self) -> &Arc<crate::traffic::Traffic> {
        &self.traffic
    }

    /// Returns what the routes of the FHIRconnect operations read.
    #[must_use]
    pub fn served_operations(&self) -> crate::operations::Served {
        crate::operations::Served::new(
            self.operations.clone(),
            self.operations_off,
            Arc::clone(&self.usage),
        )
    }

    /// Returns what the usage report reads of this process.
    #[must_use]
    pub fn reported(&self) -> crate::usage_report::Reported {
        crate::usage_report::Reported::new(
            self.lanes.clone(),
            self.health.clone(),
            self.lifecycle.clone(),
            self.auth.is_some(),
            Arc::clone(&self.usage),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::AppState;
    use crate::hl7v2::Listening;
    use crate::startup::Lane;
    use ferrohealth_health::registry::Registry;

    fn lanes() -> Vec<Lane> {
        vec![
            Lane {
                name: "facade",
                enabled: true,
                ..Lane::default()
            },
            Lane {
                name: "hl7v2",
                enabled: true,
                listen: Some(String::from("127.0.0.1:2575")),
                ..Lane::default()
            },
        ]
    }

    #[test]
    fn the_info_names_every_lane_and_the_hl7v2_listener_state() {
        let state = AppState::with_health(Registry::default())
            .with_hl7v2(Listening::default(), "127.0.0.1:2575")
            .with_lanes(lanes());
        let document = serde_json::to_value(state.info()).expect("the info serializes");
        let lanes = document["lanes"].as_array().expect("a lanes array");
        assert_eq!(2, lanes.len());
        assert_eq!(Some("facade"), lanes[0]["name"].as_str());
        assert!(lanes[0].get("listen").is_none(), "a lane with no listener");
        assert_eq!(Some("hl7v2"), lanes[1]["name"].as_str());
        assert_eq!(Some("127.0.0.1:2575"), lanes[1]["listen"].as_str());
        assert_eq!(Some(false), lanes[1]["up"].as_bool(), "not accepting yet");
    }

    #[test]
    fn a_listener_that_accepts_reads_up_on_the_info() {
        let listening = Listening::default();
        let state = AppState::with_health(Registry::default())
            .with_hl7v2(listening.clone(), "127.0.0.1:2575")
            .with_lanes(lanes());
        listening.set(true);
        let info = state.info();
        let lane = info.lanes.iter().find(|lane| lane.name == "hl7v2");
        assert_eq!(Some(Some(true)), lane.map(|lane| lane.up));
    }

    #[test]
    fn the_info_shows_the_plain_listener() {
        let plain = Listening::default();
        let state = AppState::with_health(Registry::default())
            .with_hl7v2(Listening::default(), "127.0.0.1:2575")
            .with_hl7v2_plain(plain.clone(), "10.20.0.5:2576")
            .with_lanes(vec![Lane {
                name: "hl7v2",
                enabled: true,
                listen: Some(String::from("127.0.0.1:2575")),
                plain_listen: Some(String::from("10.20.0.5:2576")),
                ..Lane::default()
            }]);
        plain.set(true);
        let document = serde_json::to_value(state.info()).expect("the info serializes");
        let lane = &document["lanes"][0];
        assert_eq!(Some("10.20.0.5:2576"), lane["plain"]["listen"].as_str());
        assert_eq!(Some(true), lane["plain"]["up"].as_bool());
    }

    #[tokio::test]
    async fn a_face_of_plain_devices_alone_shows_only_its_plain_listener() {
        let plain = Listening::default();
        let state = AppState::with_health(Registry::default())
            .with_hl7v2_plain(plain.clone(), "10.20.0.5:2576")
            .with_lanes(vec![Lane {
                name: "hl7v2",
                enabled: true,
                plain_listen: Some(String::from("10.20.0.5:2576")),
                ..Lane::default()
            }]);
        plain.set(true);
        assert!(state.hl7v2_runs(), "the face runs");
        assert!(state.hl7v2().is_none(), "no TLS listener runs");
        let document = serde_json::to_value(state.info()).expect("the info serializes");
        let lane = &document["lanes"][0];
        assert!(lane.get("listen").is_none(), "no TLS address: {lane}");
        assert!(lane.get("up").is_none(), "no TLS state: {lane}");
        assert_eq!(Some(true), lane["plain"]["up"].as_bool());
        let readiness = state
            .health()
            .readiness(&ferrohealth_health::lifecycle::Lifecycle::default())
            .await;
        let names: Vec<&str> = readiness
            .indicators
            .iter()
            .map(|indicator| indicator.name.as_str())
            .collect();
        assert_eq!(vec!["hl7v2-plain-listener"], names);
    }
}
