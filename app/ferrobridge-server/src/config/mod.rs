// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Configuration: the defaults, an optional TOML file, the environment and
//! the `--set` pairs, read by `ferrohealth-config` into one tree, then one
//! typed [`Settings`] the run path holds.
//!
//! Every struct refuses an unknown key, every default lives inline in its own
//! `Default` impl, and every credential is reachable through a `<key>_file`
//! sibling read at boot. A lane is off until its section is present. The
//! `[server]`, `[telemetry]` and `[usage_report]` sections are the family's
//! own, from `ferrohealth-server`, `ferrohealth-telemetry` and
//! `ferrohealth-usage-report`. No specification governs the configuration:
//! our own design.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

mod credentials;
pub mod document;
pub mod error;
pub mod hl7v2;
pub mod identity_source;
pub(crate) mod resolve;
pub mod section;

use ferrohealth_config::loader::{Loaded, Loader};
use ferrohealth_config::provenance::Provenance;
use ferrohealth_server::section::ServerSection;
use ferrohealth_telemetry::section::TelemetrySection;
use ferrohealth_usage_report::section::UsageReportSection;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use crate::aql::CheckedQuery;
use crate::cdr::query::PageSize;
use crate::change_feed::ReaderName;
use omocl::engine::concept::VocabularyAliases;
use omop_cdm::derived;
use omop_cdm::writer::input::VisitConcepts;

use error::Error;
use section::audit::Audit;
use section::cdm::Cdm;
use section::cdr::Cdr;
use section::change_feed::ChangeFeed;
use section::etl::Etl;
use section::events::Events;
use section::facade::Facade;
use section::fhir_outbound::FhirOutbound;
use section::fhirpath::Fhirpath;
use section::hl7v2::Hl7v2;
use section::identity_source::IdentitySource;
use section::inbound::Inbound;
use section::mappings::Mappings;
use section::omop_incremental::OmopIncremental;
use section::operations::Operations;
use section::operator::Operator;
use section::shl::Shl;
use section::state::State;
use section::terminology::Terminology;

/// The environment namespace: `FERROBRIDGE__SERVER__LISTEN` sets
/// `[server] listen`, and `FERROBRIDGE_CONFIG` names the file.
pub const PREFIX: &str = "FERROBRIDGE";

/// The prefix of every environment override.
///
/// The name after it is the dotted key with `__` between segments, upper or
/// lower case: `FERROBRIDGE__SERVER__LISTEN` sets `[server] listen`.
pub const ENV_PREFIX: &str = "FERROBRIDGE__";

/// The environment variable naming the configuration file.
pub const CONFIG_PATH_ENV: &str = "FERROBRIDGE_CONFIG";

/// The variable that sets `telemetry.format`.
pub const FORMAT_ENV: &str = "FERROBRIDGE_LOG_FORMAT";

/// The variable that sets `telemetry.filter`.
pub const FILTER_ENV: &str = "RUST_LOG";

/// The loader of the bridge's tree, with the two console variables as the
/// aliases of the keys they set.
///
/// # Errors
/// Returns the loader's error when the prefix is refused, which it never is
/// for [`PREFIX`].
pub fn loader() -> Result<Loader, ferrohealth_config::error::ConfigError> {
    Ok(Loader::new(PREFIX)?
        .alias(FORMAT_ENV, "telemetry.format")
        .alias(FILTER_ENV, "telemetry.filter"))
}

/// The whole configuration tree, as a file and the environment state it.
///
/// It serializes with every secret redacted (`ferrohealth_secret`'s
/// `Secret`, and the redacted sections of `ferrohealth-smart`), so the
/// operator API and `config check` can answer the running configuration.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The HTTP surface.
    pub server: ServerSection,
    /// The console.
    pub telemetry: TelemetrySection,
    /// The openEHR CDR, when one is configured.
    pub cdr: Option<Cdr>,
    /// The FHIR terminology server, when one is configured.
    pub terminology: Option<Terminology>,
    /// The identity source every EHR subject is asked of, when one is
    /// configured.
    pub identity_source: Option<IdentitySource>,
    /// The OMOP CDM database, when one is configured.
    pub cdm: Option<Cdm>,
    /// The PostgreSQL state store, when one is configured.
    pub state: Option<State>,
    /// The directory the secrets an inbound source names are read from,
    /// one file per secret, when one is configured.
    pub secrets: Option<ferrohealth_secret::dir::SecretDirConfig>,
    /// The OMOP ETL job, when one is configured.
    pub etl: Option<Etl>,
    /// Where the mapping files are read from.
    pub mappings: Mappings,
    /// The FHIR facade, off until its section turns it on.
    pub facade: Facade,
    /// Inbound authentication, on unless its section turns it off: the
    /// section `ferrohealth-smart` defines, with `deny_unknown_fields`.
    pub auth: ferrohealth_smart::config::AuthSection,
    /// The scopes and roles each Basic user of `[[auth.basic.users]]` is
    /// granted, by user-id: the table `ferrohealth-smart` defines for a
    /// product to compose into its own tree.
    pub basic_grants: ferrohealth_smart::config::BasicGrants,
    /// The eIDAS assurance level each guarded route class requires, over
    /// the `acr` mapping of each `[auth.issuer.<name>.assurance]`.
    pub assurance: crate::assurance::Minimums,
    /// The FHIRconnect operations.
    pub operations: Operations,
    /// The HL7 v2 face, off until its section turns it on.
    pub hl7v2: Hl7v2,
    /// The change-feed source, off until its section turns it on.
    pub change_feed: ChangeFeed,
    /// The AMQP publisher of the commit events, off until its section turns it
    /// on.
    pub events: Events,
    /// The incremental OMOP load, off until its section turns it on.
    pub omop_incremental: OmopIncremental,
    /// The outbound FHIR lane, off until its section turns it on.
    pub fhir_outbound: FhirOutbound,
    /// The installation report to `FerroPULSE`.
    pub usage_report: UsageReportSection,
    /// The operator API, off until its section turns it on.
    pub operator: Operator,
    /// The access records of the facade and the HL7 v2 face, off until its
    /// section turns it on.
    pub audit: Audit,
    /// The person's SMART Health Links, off until its section turns it on.
    pub shl: Shl,
    /// The inbound intake, off until its section turns it on.
    pub inbound: Inbound,
    /// The mail server the notifier mails through, when one is configured.
    pub notifications: section::notifications::Notifications,
    /// The bounds every FHIRPath evaluation of the bridge runs within.
    pub fhirpath: Fhirpath,
    /// Where each key came from, which the load records and no file states.
    #[serde(skip)]
    provenance: Provenance,
}

/// The process a configuration tree is resolved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Process {
    /// `serve`, which holds the resource server and reads `[auth]` when it
    /// serves a surface `[auth]` guards.
    Server,
    /// A job that serves no HTTP surface (`cdm init`, `etl run`, `mapping
    /// check`).
    Job,
}

impl Config {
    /// Reads the configuration of the running process: the file `path`
    /// names, or the one `FERROBRIDGE_CONFIG` names, the environment and the
    /// `--set` pairs `sets`, with where each key came from.
    ///
    /// # Errors
    /// Returns [`Error::Parse`] when the file cannot be read, a key or a
    /// variable is unknown, or a value does not read as its key.
    pub fn load(path: Option<&Path>, sets: &[(String, String)]) -> Result<Loaded<Self>, Error> {
        loader()
            .and_then(|loader| loader.load_with(path, sets))
            .map_err(|source| Error::Parse { source })
    }

    /// Returns the tree `loaded` read, with its provenance.
    #[must_use]
    pub fn from_loaded(loaded: Loaded<Self>) -> Self {
        let (config, provenance) = loaded.into_parts();
        Self {
            provenance,
            ..config
        }
    }

    /// Returns where each key came from.
    #[must_use]
    pub const fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    /// Reads `text` as TOML and applies `environment` over it.
    ///
    /// Reading the sources and reading the process environment are separate so
    /// a test can state both: setting an environment variable is `unsafe` in
    /// edition 2024 and this workspace forbids `unsafe`.
    ///
    /// # Errors
    /// Returns [`Error::Parse`] for TOML that does not read as this tree and
    /// for an override that names no key.
    pub fn from_sources(
        text: Option<&str>,
        environment: &BTreeMap<String, String>,
    ) -> Result<Self, Error> {
        loader()
            .and_then(|loader| loader.load_sources(text, None, environment))
            .map(Self::from_loaded)
            .map_err(|source| Error::Parse { source })
    }

    /// Returns whether the tree serves a surface `[auth]` guards: the facade,
    /// the operator API, or the FHIRconnect operations over a mapping set.
    ///
    /// `[auth]` is on by default, so `serve` refuses to start a server that
    /// serves one of them until it names an issuer or turns `[auth]` off; a
    /// server that serves only `/` and the health routes needs neither (no
    /// specification governs this: our own design).
    fn guards_a_surface(&self) -> bool {
        self.facade.enabled
            || self.operator.enabled
            || (self.operations.enabled
                && (self.mappings.directory.is_some() || !self.mappings.shipped.is_empty()))
    }

    /// Refuses `[identity_source.cache]` without `[auth]` or `[state]`: its
    /// feed receiver admits only the identity source's access token, and its
    /// subscription is held and announced through the state store.
    fn pseudonym_cache_guarded(&self) -> Result<(), Error> {
        let Some(source) = self.identity_source.as_ref() else {
            return Ok(());
        };
        if source.cache.is_none() {
            return Ok(());
        }
        let key = String::from("identity_source.cache");
        if !self.auth.enabled {
            return Err(Error::Needs {
                key,
                needs: String::from("[auth]"),
            });
        }
        if self.state.is_none() {
            return Err(Error::Needs {
                key,
                needs: String::from("[state]"),
            });
        }
        Ok(())
    }

    /// Refuses operations over a mapping directory with neither a template
    /// directory nor a CDR to take the templates from, before any network
    /// call.
    fn templates_sourced(&self) -> Result<(), Error> {
        if let Some(directory) = self.mappings.directory.as_ref()
            && self.operations.enabled
            && self.mappings.templates.is_none()
            && self.cdr.is_none()
        {
            return Err(Error::Mappings {
                source: error::NoTemplateSource {
                    directory: directory.clone(),
                },
            });
        }
        Ok(())
    }

    /// Refuses an onward lane on a server whose callers hold no token to
    /// exchange, because `[auth]` is off.
    fn onward_guarded(&self, serves: bool) -> Result<(), Error> {
        // NOTE: no specification governs this: our own design; without `[auth]` no caller
        // holds a token to exchange, so every facade request would be refused.
        if serves
            && !self.auth.enabled
            && self.cdr.as_ref().is_some_and(|cdr| {
                cdr.endpoint.credentials.onward.is_some() || !cdr.onward.is_empty()
            })
        {
            return Err(resolve::needed_by(
                "cdr.endpoint.credentials.onward",
                "auth.enabled",
            ));
        }
        Ok(())
    }

    /// Refuses an `[assurance]` minimum on a server that authenticates no
    /// caller, because `[auth]` is off.
    fn assurance_guarded(&self, serves: bool) -> Result<(), Error> {
        // NOTE: no specification governs this: our own design; with `[auth]` off no caller
        // carries a level, so the minimum would hold no request.
        if serves && !self.auth.enabled && self.assurance.any() {
            return Err(resolve::needed_by("assurance", "auth.enabled"));
        }
        Ok(())
    }

    /// Refuses the access directive exchange without an onward lane: the
    /// directives are read and written for the facade's caller, under the
    /// token exchanged for it, so the CDR decides for the patient or the
    /// gate-keeper and never for a standing credential of the bridge.
    fn consent_onward(&self) -> Result<(), Error> {
        // NOTE: no specification governs this: our own design; a bridge credential would read
        // and write every patient's directives whoever called.
        let onward = self
            .cdr
            .as_ref()
            .is_some_and(|cdr| cdr.endpoint.credentials.onward.is_some() || !cdr.onward.is_empty());
        if self.facade.enabled && self.facade.consent.enabled && !onward {
            return Err(resolve::needed_by(
                "facade.consent.enabled",
                "cdr.endpoint.credentials.onward",
            ));
        }
        Ok(())
    }

    /// Resolves this tree into the settings `process` holds.
    ///
    /// Every `_file` sibling is read here, so a secret reaches the process
    /// once, at boot, and never sits in the configuration tree. A
    /// [`Process::Job`] holds no resource server, so `[auth]` is neither read
    /// nor required and neither [`Error::Auth`] nor [`Error::BasicGrants`] is
    /// ever returned.
    ///
    /// # Errors
    /// Returns [`Error::Conflict`] when a value and its `_file` sibling are
    /// both set, [`Error::Secret`] when a `_file` cannot be read, the value
    /// errors ([`Error::Listen`], [`Error::Url`], [`Error::WireVersion`],
    /// [`Error::Missing`], [`Error::Client`]) each naming the key that carries
    /// the fault, [`Error::Auth`] and [`Error::Credentials`] naming the rule
    /// of `ferrohealth-smart` a section breaks, and [`Error::BasicGrants`]
    /// when `[basic_grants]` names a user `[[auth.basic.users]]` does not
    /// list or grants a Basic user a `system/` scope, [`Error::Assurance`]
    /// for an `[assurance]` minimum no issuer's `acr` mapping reaches, and
    /// [`Error::Needs`] for one set while `[auth]` is off. Returns [`Error::Mappings`]
    /// over [`error::NoTemplateSource`] when the operations
    /// are enabled and `[mappings] directory` is set with neither
    /// `[mappings] templates` nor `[cdr]`, so the refusal comes before any
    /// network call.
    pub fn resolve(&self, process: Process) -> Result<Settings, Error> {
        let serves = process == Process::Server;
        self.templates_sourced()?;
        if self.server.caller_rate.is_some() {
            return Err(Error::CallerRate);
        }
        self.onward_guarded(serves)?;
        self.assurance_guarded(serves)?;
        self.consent_onward()?;
        self.pseudonym_cache_guarded()?;
        let identity_source = resolve::identity_source::resolve(self)?;
        let (cdm, cdm_transport) = resolve::cdm::resolve(self)?.unzip();
        let (state, state_transport) = resolve::state::resolve(self)?.unzip();
        let unverified_transport = [cdm_transport, state_transport]
            .into_iter()
            .flatten()
            .filter(|transport| {
                matches!(
                    transport,
                    ferrohealth_config::libpq::Transport::Accepted { .. }
                )
            })
            .collect();
        Ok(Settings {
            server: self.server.clone(),
            telemetry: self.telemetry.clone(),
            cdr: resolve::cdr::resolve(self)?,
            terminology: resolve::terminology::resolve(self)?,
            identity_source: identity_source.clone(),
            display_fallback: self
                .terminology
                .as_ref()
                .is_some_and(|terminology| terminology.display_fallback),
            terminology_cache: self.terminology.as_ref().map_or_else(
                crate::terminology::cache::Limits::default,
                |terminology| crate::terminology::cache::Limits {
                    max_entries: terminology.cache.max_entries,
                    max_ttl: terminology.cache.max_ttl.into(),
                },
            ),
            cdm,
            state,
            unverified_transport,
            secrets: self.secrets.clone(),
            etl: resolve::etl::resolve(self)?,
            mapping_directory: self.mappings.directory.clone(),
            shipped: resolve::mappings::sets(self)?,
            store_templates: self.mappings.store_templates,
            omocl_directory: self.mappings.omocl.clone(),
            shipped_omocl: resolve::mappings::omocl_sets(self)?,
            fhir_omop_directory: self.mappings.fhir_omop.clone(),
            mappings: resolve::mappings::resolve(self)?,
            facade: resolve::facade::resolve(self, identity_source)?,
            auth: if serves && self.guards_a_surface() {
                resolve::auth::resolve(self)?
            } else {
                None
            },
            change_feed: resolve::change_feed::resolve(self)?,
            events: resolve::events::resolve(self)?,
            omop_incremental: resolve::omop_incremental::resolve(self)?,
            fhir_outbound: resolve::fhir_outbound::resolve(self)?,
            shl: resolve::shl::resolve(self)?,
            inbound: resolve::inbound::resolve(self)?,
            fhirpath: self.fhirpath.into(),
            hl7v2: resolve::hl7v2::resolve(self)?,
            operations: resolve::operations::resolve(self),
            usage_report: self.usage_report.clone(),
            operator: resolve::operator::resolve(self)?,
            audit: resolve::audit::resolve(self)?,
            notifications: resolve::notifications::resolve(self)?,
            log_filter: None,
            configuration: if serves && self.operator.enabled {
                Some(
                    document::document(self, jiff::Timestamp::now())
                        .map_err(|source| Error::Render { source })?,
                )
            } else {
                None
            },
        })
    }
}

/// The facade lane, resolved.
#[derive(Debug, Clone)]
pub struct FacadeSettings {
    /// What the facade itself was configured with.
    pub settings: crate::facade::Settings,
    /// The page sizes a search answers with.
    pub search: crate::facade::search::Limits,
    /// What may be fetched to resolve a reference the request does not carry.
    pub references: crate::facade::references::Policy,
    /// The identifier resolve a chained `patient.identifier` runs, when on.
    pub identifier: Option<crate::facade::search::identifier::IdentifierSearch>,
    /// The queries the party types are searched with, when on.
    pub party_search: Option<crate::facade::search::party::PartySearch>,
    /// The issuers of the binding keys a party the facade never writes
    /// carries.
    pub binding_issuers: Vec<String>,
    /// The access directive exchange, when `Consent` is served.
    pub consent: Option<crate::consent::exchange::Settings>,
    /// Whether `Basic` is the SMART App State endpoint.
    pub app_state: bool,
    /// Whether `Task` is the SMART launch endpoint.
    pub launch_task: bool,
    /// The CORS policy of the FHIR base.
    pub cors: crate::facade::cors::Cors,
    /// The FHIR packages the facade validates over; empty validates
    /// nothing.
    pub packages: Vec<PathBuf>,
    /// The patient summary, when `Patient/[id]/$summary` is served.
    pub summary: Option<SummarySettings>,
    /// The endpoints served as `Endpoint` beside the FHIR base, when
    /// `Endpoint` serves them.
    pub endpoints: Option<crate::facade::endpoint::Endpoints>,
    /// Whether the IHE MHD Document Responder is served.
    pub mhd: bool,
}

/// The patient summary, resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummarySettings {
    /// The name of the organisation that operates this server.
    pub operator: String,
}

/// The HL7 v2 face's listeners, resolved; its senders are MLLP sources.
#[derive(Debug, Clone)]
pub struct Hl7v2Settings {
    /// The socket address the TLS listener binds, when one runs.
    pub listen: SocketAddr,
    /// How long a connection and a frame may wait on the peer.
    pub timeouts: ferrobridge_hl7v2::mllp::listener::Timeouts,
    /// The largest message one frame may carry, in bytes.
    pub frame_limit: usize,
    /// How many MLLP connections may be open at once, across the listeners.
    pub max_connections: core::num::NonZeroUsize,
    /// How long an assigning authority's registry answer is held across
    /// messages (`[hl7v2] authority_max_age`).
    pub authority_max_age: std::time::Duration,
    /// How long a message waits for a registration of its patient that is on
    /// its way (`[hl7v2] registration_wait`).
    pub registration_wait: std::time::Duration,
    /// The TLS the listener serves, requiring a client certificate; `None`
    /// when no TLS listener runs.
    pub tls: Option<hl7v2::Tls>,
    /// The socket address the plain listener binds, when one runs.
    pub plain: Option<SocketAddr>,
}

/// The settings the run path holds, with every secret already read.
#[derive(Debug)]
pub struct Settings {
    /// The HTTP surface.
    pub server: ServerSection,
    /// The console.
    pub telemetry: TelemetrySection,
    /// The CDR client configuration, when the lane is on.
    pub cdr: Option<crate::cdr::config::CdrConfig>,
    /// The terminology client, when the lane is on.
    pub terminology: Option<ferrobridge_term::client::Client>,
    /// The identity source every EHR subject is asked of, when one is
    /// configured.
    pub identity_source: Option<std::sync::Arc<crate::identity_source::IdentitySource>>,
    /// Whether a code the terminology server does not know takes its code as
    /// display (`[terminology] display_fallback`).
    pub display_fallback: bool,
    /// The bounds of the terminology answers kept across requests
    /// (`[terminology.cache]`).
    pub terminology_cache: crate::terminology::cache::Limits,
    /// The OMOP CDM database, when the lane is on.
    pub cdm: Option<CdmSettings>,
    /// The PostgreSQL state store, when one is configured, boxed so the
    /// settings stay small enough to move through a job's future.
    pub state: Option<Box<crate::store::Settings>>,
    /// The database connections `unverified_transport` accepted, which the
    /// start warns about.
    pub unverified_transport: Vec<ferrohealth_config::libpq::Transport>,
    /// The directory of the secrets the inbound sources name, when one is
    /// configured.
    pub secrets: Option<ferrohealth_secret::dir::SecretDirConfig>,
    /// The OMOP ETL job, when it is configured.
    pub etl: Option<EtlSettings>,
    /// The directory the mapping files are read from, when one is configured.
    pub mapping_directory: Option<PathBuf>,
    /// The mapping sets of the server itself this deployment runs.
    pub shipped: Vec<crate::mappings::shipped::Shipped>,
    /// Whether the server stores a shipped template the CDR lacks.
    pub store_templates: bool,
    /// The directory the OMOCL mapping files are read from, when one is
    /// configured.
    pub omocl_directory: Option<PathBuf>,
    /// The OMOCL sets of the server itself the load maps with.
    pub shipped_omocl: Vec<crate::mappings::shipped::omop::OmoclSet>,
    /// The directory of the HL7 FHIR to OMOP guide `etl fhir` maps with, when
    /// one is configured.
    pub fhir_omop_directory: Option<PathBuf>,
    /// The mapping set the operations compile from disk, when both
    /// directories are set.
    ///
    /// With `None` and a [`Settings::mapping_directory`], the operations take
    /// their templates from the CDR instead.
    pub mappings: Option<MappingSettings>,
    /// The facade lane, when it is on.
    pub facade: Option<FacadeSettings>,
    /// The resource server, when inbound authentication is on and a surface
    /// it guards is served.
    pub auth: Option<crate::smart::SmartSettings>,
    /// The HL7 v2 face, when it is on.
    pub hl7v2: Option<Hl7v2Settings>,
    /// The change-feed source, when it is on.
    pub change_feed: Option<crate::change_feed::Settings>,
    /// The AMQP publisher of the commit events, when it is on.
    pub events: Option<crate::events::Settings>,
    /// The incremental OMOP load, when it is on.
    pub omop_incremental: Option<OmopIncrementalSettings>,
    /// The outbound FHIR lane, when it is on.
    pub fhir_outbound: Option<crate::outbound::Settings>,
    /// The person's SMART Health Links, when they are served.
    pub shl: Option<crate::shl::Settings>,
    /// The inbound intake, when it is on.
    pub inbound: Option<crate::inbound::Settings>,
    /// The bounds every FHIRPath evaluation of the bridge runs within.
    pub fhirpath: ferrobridge_fhirpath::eval::limits::Limits,
    /// The FHIRconnect operations lane.
    pub operations: OperationsSettings,
    /// The installation report to `FerroPULSE`.
    pub usage_report: UsageReportSection,
    /// The operator API, when it is mounted.
    pub operator: Option<OperatorSettings>,
    /// The access-record lane, when it is on.
    pub audit: Option<crate::audit::Settings>,
    /// The running configuration the operator API answers, when it is
    /// mounted.
    pub configuration: Option<ferrobridge_operator_api::configuration::Configuration>,
    /// The notifier's mail server.
    pub notifications: crate::notify::Settings,
    /// The handle that replaces the console filter, once the process has
    /// installed its subscriber.
    pub log_filter: Option<ferrohealth_telemetry::telemetry::FilterHandle>,
}

/// The OMOP CDM database, resolved.
#[derive(Debug, Clone)]
pub struct CdmSettings {
    /// The PostgreSQL connection URL, which may carry a password.
    pub url: SecretString,
    /// The connection both CDM clients open, with its TLS settled.
    pub connection: omop_cdm::connection::CdmConnection,
    /// The schema the CDM tables live in.
    pub schema: omop_cdm::ddl::SchemaName,
    /// The schema the natural-key side table lives in.
    pub bridge_schema: omop_cdm::ddl::SchemaName,
    /// What the writer does for an EHR with no `PERSON`.
    pub person_policy: omop_cdm::writer::input::PersonPolicy,
    /// The pseudonymisation every ETL writer applies, when configured.
    pub pseudonymiser: Option<omop_cdm::writer::pseudonym::Pseudonymiser>,
}

/// The mapping set, resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappingSettings {
    /// The directory holding the FHIRconnect mapping files.
    pub directory: PathBuf,
    /// The directory holding the operational templates.
    pub templates: PathBuf,
}

/// The FHIRconnect operations lane, resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationsSettings {
    /// Whether the two operations are served.
    pub enabled: bool,
    /// The `Device` reference the `Provenance` `agent.who` defaults to.
    pub device_reference: String,
    /// The composer an inbound run fills in when no mapping does.
    pub composer: String,
    /// The composition language, as an ISO 639-1 code.
    pub composition_language: Option<String>,
    /// The composition territory, as an ISO 3166-1 alpha-2 code.
    pub composition_territory: Option<String>,
}

/// The operator API, resolved from `[operator]`: mounted, saving the
/// console's mapping files when `[state]` is configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatorSettings;

/// The derived visits a run writes before the compositions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisitSettings {
    /// The checked visit query.
    pub query: CheckedQuery,
    /// The concepts every visit carries.
    pub concepts: VisitConcepts,
}

/// The `[etl]` section, resolved: the checked queries and the concepts the
/// deployment configures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtlSettings {
    /// The checked composition query, which `etl run` needs and `etl fhir`
    /// does not read.
    pub compositions: Option<CheckedQuery>,
    /// How many rows one page of either query asks for.
    pub page_size: PageSize,
    /// The `*_type_concept_id` the mapper writes: the provenance of the
    /// records, which the deployment knows.
    pub type_concept_id: i32,
    /// The `period_type_concept_id` of every observation period.
    pub observation_period_type_concept_id: i32,
    /// The name of the system whose resources `etl fhir` loads, which it needs
    /// and `etl run` does not read.
    pub source: Option<String>,
    /// The zone every date and datetime is written in.
    pub time_zone: jiff::tz::TimeZone,
    /// The visit derivation, when configured.
    pub visits: Option<VisitSettings>,
    /// What the run does with a composition the CDR reports deleted.
    pub deletions: DeletionPolicy,
    /// The OHDSI `vocabulary_id` each terminology id is looked up under.
    pub aliases: VocabularyAliases,
    /// The OHDSI vocabularies the site states for each FHIR code system.
    pub code_systems: crate::structuremap::engine::vocabulary::Systems,
    /// Whether `etl run` runs the quality checks after the load.
    pub quality_checks: bool,
    /// Which rows of the derived tables a run rebuilds.
    pub derived_tables: derived::Scope,
}

/// What a run does with a composition the CDR reports deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DeletionPolicy {
    /// Removes the composition's rows, links and watermark.
    #[default]
    Remove,
    /// Lists the composition in the run report and keeps its rows.
    Report,
}

/// The incremental load, resolved from `[omop_incremental]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmopIncrementalSettings {
    /// The reader name the load follows the change feed under.
    pub reader: ReaderName,
}

#[cfg(test)]
mod tests {
    use super::Config;
    use super::error::Error;
    use std::collections::BTreeMap;

    #[test]
    fn an_absent_file_and_an_empty_environment_leave_the_defaults() {
        let config = Config::from_sources(None, &BTreeMap::new()).expect("the defaults parse");
        assert_eq!(format!("{:?}", Config::default()), format!("{config:?}"));
        assert_eq!("127.0.0.1:8080", config.server.listen.to_string());
        assert_eq!(1024 * 1024, config.server.body_limit.bytes());
        assert_eq!(10_000, config.server.shutdown_timeout.as_millis());
        assert_eq!(
            config.telemetry.logged_query_parameters,
            Vec::<String>::new()
        );
    }

    #[test]
    fn an_override_under_a_value_that_is_not_a_section_is_refused() {
        let environment = BTreeMap::from([(
            String::from("FERROBRIDGE__SERVER__LISTEN__PORT"),
            String::from("1"),
        )]);
        let error =
            Config::from_sources(Some("[server]\nlisten = \"127.0.0.1:1\"\n"), &environment)
                .expect_err("listen is a string, not a section");
        assert!(matches!(error, Error::Parse { .. }), "{error:?}");
    }

    #[test]
    fn an_unknown_key_refuses_to_boot_and_the_message_names_it() {
        let error = Config::from_sources(Some("[server]\nlisten_port = 8080\n"), &BTreeMap::new())
            .expect_err("an unknown key is refused");
        assert!(
            error.to_string().contains("listen_port")
                || format!("{:?}", std::error::Error::source(&error)).contains("listen_port"),
            "the refusal names the key: {error:?}"
        );
    }
}
