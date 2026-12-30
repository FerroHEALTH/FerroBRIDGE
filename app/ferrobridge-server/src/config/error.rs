// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusals of a configuration: every reason the server does not start on
//! what the file and the environment state.

use std::path::PathBuf;

/// A configuration the server refuses to start on.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The configuration could not be read: a file that does not read, TOML
    /// that does not parse, an unknown key or variable, or a value of the
    /// wrong type, each named by its key.
    #[error("the configuration is not valid")]
    Parse {
        /// What the family's loader reported, with the offending key.
        #[source]
        source: ferrohealth_config::error::ConfigError,
    },
    /// The running configuration could not be written for the operator API.
    #[error("the running configuration could not be rendered for the operator API")]
    Render {
        /// What the TOML writer reported.
        #[source]
        source: toml::ser::Error,
    },
    /// A value and its `_file` sibling are both set.
    #[error("{key} is set together with {key}_file; set one of them")]
    Conflict {
        /// The inline key.
        key: String,
    },
    /// A `_file` sibling could not be read.
    #[error("{key} names {}, which could not be read", path.display())]
    Secret {
        /// The `_file` key.
        key: String,
        /// The path it named.
        path: PathBuf,
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// A secret could not be read from its key or its `_file` sibling.
    #[error("a secret could not be read")]
    SecretFile {
        /// What `ferrohealth-secret` reported, with the key.
        #[source]
        source: ferrohealth_secret::file::SecretError,
    },
    /// A section is present and a key it needs is not set.
    #[error("{key} is not set, and its section is present")]
    Missing {
        /// The key that carries no value.
        key: String,
    },
    /// `[mappings] shipped` names a set the server does not ship, or one
    /// twice.
    #[error("mappings.shipped names `{name}`, {reason}; the sets are {known}")]
    ShippedSet {
        /// The name it holds.
        name: String,
        /// What is wrong with it.
        reason: &'static str,
        /// Every set the server ships.
        known: String,
    },
    /// Two contexts of the sets `[mappings] shipped` names claim one profile.
    #[error("mappings.shipped: {clash}")]
    ShippedProfile {
        /// Which contexts share which profile, and what to do.
        clash: String,
    },
    /// A shipped set did not load.
    #[error("mappings.shipped: a shipped set did not load")]
    ShippedLoad {
        /// What its load reported.
        #[source]
        source: Box<crate::mappings::Error>,
    },
    /// `[mappings] shipped_omocl` names an OMOCL set the server does not ship,
    /// or one twice.
    #[error("mappings.shipped_omocl names `{name}`, {reason}; the sets are {known}")]
    ShippedOmocl {
        /// The name it holds.
        name: String,
        /// What is wrong with it.
        reason: &'static str,
        /// Every set the server ships.
        known: String,
    },
    /// `[server.caller_rate]` is set, and the bridge limits no caller's rate.
    #[error(
        "server.caller_rate: FerroBRIDGE applies no per-caller rate limit; remove the table, or bound the server with server.max_concurrent_requests"
    )]
    CallerRate,
    /// A socket address does not parse.
    #[error("{key} is not a socket address")]
    Listen {
        /// The key that holds it.
        key: String,
        /// What the address parser reported.
        #[source]
        source: std::net::AddrParseError,
    },
    /// One call to the CDR may take longer than a message is held for it.
    #[error(
        "cdr.endpoint.timeout is above {} seconds, the longest a call to the CDR may take: another message about the same document or patient waits for it",
        limit.as_secs()
    )]
    CdrTimeout {
        /// The longest it may be.
        limit: std::time::Duration,
    },
    /// An identity domain is no absolute URI.
    #[error("{key} holds `{value}`, which is no absolute URI")]
    IdentityDomain {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// The EHR policy names neither of the two values.
    #[error("{key} is `{value}`; the policies are existing and create_on_first_write")]
    EhrPolicy {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// The access default names none of the three values.
    #[error("{key} is `{value}`; the access defaults are open, restricted and consent_required")]
    AccessDefault {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// The identity store could not be opened at boot.
    #[error("the identity store at {} could not be opened", path.display())]
    IdentityStore {
        /// The path that was tried.
        path: PathBuf,
        /// What the store reported.
        #[source]
        source: Box<crate::identity::store::StoreError>,
    },
    /// The facade base cannot issue demographic identities.
    #[error("{key} cannot be the issuer of a demographic identity")]
    DemographicsIssuer {
        /// The key that holds it.
        key: String,
        /// Why.
        #[source]
        source: Box<fhirconnect::engine::demographics::DemographicsError>,
    },
    /// A URL does not parse.
    #[error("{key} is not a URL")]
    Url {
        /// The key that holds it.
        key: String,
        /// What the URL parser reported.
        #[source]
        source: url::ParseError,
    },
    /// A FHIR release name is not one this client speaks.
    #[error("{key} is `{value}`; the releases this client speaks are stu3, r4 and r4b")]
    WireVersion {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// The `[auth]` section breaks a rule of `ferrohealth-smart`.
    #[error("[auth] is refused")]
    Auth {
        /// The rule, naming its key.
        #[source]
        source: Box<ferrohealth_smart::config::ConfigError>,
    },
    /// An `[assurance]` minimum cannot be held to.
    #[error("[assurance] is refused")]
    Assurance {
        /// The rule it breaks.
        #[source]
        source: crate::assurance::AssuranceError,
    },
    /// A `[basic_grants]` table names a user `[[auth.basic.users]]` does
    /// not list, or grants a scope or a role a Basic user may not hold.
    #[error("[basic_grants] is refused")]
    BasicGrants {
        /// The rule, naming the user.
        #[source]
        source: ferrohealth_smart::basic::StoreError,
    },
    /// A `[<lane>.credentials]` table breaks a rule of `ferrohealth-smart`.
    #[error("[{section}] is refused")]
    Credentials {
        /// The table, such as `cdr.endpoint.credentials`.
        section: String,
        /// The rule, naming its key under the table.
        #[source]
        source: Box<ferrohealth_smart::config::ConfigError>,
    },
    /// A `[<lane>.credentials]` table resolves to a credential form this
    /// bridge cannot send.
    #[error("[{section}] names a credential form the bridge does not send")]
    CredentialForm {
        /// The table, such as `cdr.endpoint.credentials`.
        section: String,
    },
    /// A `[<lane>.credentials.onward]` table names a lane other than the CDR's.
    #[error(
        "[{section}.onward] is set; only the CDR lane reaches its upstream on a caller's behalf, under [cdr.endpoint.credentials.onward]"
    )]
    OnwardLane {
        /// The credentials table, such as `terminology.endpoint.credentials`.
        section: String,
    },
    /// The identity source is asked about merges and offers no patient search.
    #[error(
        "identity_source.pdqm is true and identity_source.offers_patient_search is false: a read asks whether a patient was merged over the patient search (ITI-78), which this identity source does not offer"
    )]
    NoPatientSearch,
    /// A base URL is no http or https base without a query or a fragment.
    #[error("{key} holds `{value}`, which is no http or https base without a query or a fragment")]
    FetchBase {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// A configured CORS origin is no `http` or `https` origin.
    #[error("{key} holds `{value}`, which is no http or https origin")]
    CorsOrigin {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
        /// Why it is no origin.
        #[source]
        source: crate::facade::cors::OriginError,
    },
    /// An upstream client refused the configuration it was handed.
    #[error("the {upstream} client refused its configuration")]
    Client {
        /// Which upstream it was.
        upstream: &'static str,
        /// What the client reported.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// A schema name is not an unquoted PostgreSQL identifier.
    #[error("{key} is not a schema name")]
    Schema {
        /// The key that holds it.
        key: String,
        /// Why the name is refused.
        #[source]
        source: omop_cdm::ddl::SchemaNameError,
    },
    /// The CDM database URL, or the CA it is checked against, is refused.
    #[error("{key} is refused")]
    CdmConnection {
        /// The key that holds the refused value.
        key: String,
        /// Why it is refused, the `sslmode` named when that is the fault.
        #[source]
        source: omop_cdm::connection::ConnectionError,
    },
    /// The state database URL, or the CA it is checked against, is refused.
    #[error("{key} is refused")]
    StateConnection {
        /// The key that holds the refused value.
        key: String,
        /// Why it is refused, the `sslmode` named when that is the fault.
        #[source]
        source: omop_cdm::connection::ConnectionError,
    },
    /// A database URL to a host on the network names an `sslmode` short of
    /// `verify-full` while the section's `unverified_transport` is off; the
    /// message names the escape hatch, and its source the key and the mode.
    #[error("{section}.unverified_transport is off")]
    UnverifiedTransport {
        /// The section whose URL is refused, `cdm` or `state`.
        section: &'static str,
        /// The shared rule's refusal, naming the key and the mode.
        #[source]
        source: ferrohealth_config::libpq::TransportError,
    },
    /// A database URL is not one libpq reads; the error names the key.
    #[error(transparent)]
    Transport(ferrohealth_config::libpq::TransportError),
    /// A sealing key of `[state.seal]` or `[state.numbers]`, or its id, is refused.
    #[error("{key} is refused")]
    SealKey {
        /// The key that holds the refused value.
        key: String,
        /// Why it is refused; never the key material.
        #[source]
        source: crate::store::seal::KeyError,
    },
    /// A key of `[notifications.smtp]` holds a value it does not read.
    #[error("{key} is `{value}`; {reason}")]
    Smtp {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
        /// Why it is refused.
        reason: &'static str,
    },
    /// The person policy names neither of the two values.
    #[error("{key} is `{value}`; the policies are create_on_first_sight and existing")]
    PersonPolicy {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// A search page size outside the range a search can answer.
    #[error("{key} is {value}; {reason}")]
    SearchCount {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: u32,
        /// Why it is refused.
        reason: &'static str,
    },
    /// The deletion policy names neither of the two values.
    #[error("{key} is `{value}`; the policies are remove and report")]
    Deletions {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// The time zone is none the machine's IANA database holds.
    #[error("{key} is `{value}`, which names no IANA time zone such as Europe/Amsterdam or UTC")]
    TimeZone {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
        /// Why it is refused.
        #[source]
        source: Box<jiff::Error>,
    },
    /// The pseudonymisation section is refused.
    #[error("{key}: the pseudonymisation is refused")]
    Pseudonymisation {
        /// The section that holds it.
        key: String,
        /// Why it is refused.
        #[source]
        source: omop_cdm::writer::pseudonym::PseudonymError,
    },
    /// The derived-table scope names neither of the two values.
    #[error("{key} is `{value}`; the scopes are owned_persons and whole_table")]
    DerivedTables {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// A vocabulary alias names an empty terminology id.
    #[error("{key} names an empty terminology id")]
    AliasTerminology {
        /// The table that holds it.
        key: String,
    },
    /// A vocabulary alias names a vocabulary OMOP CDM v5.4
    /// `VOCABULARY.vocabulary_id` cannot hold.
    #[error("{key} is `{value}`, which is no OMOP CDM v5.4 vocabulary_id")]
    AliasVocabulary {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
        /// Why the column refuses it.
        #[source]
        source: omop_cdm::value::ValueError,
    },
    /// A page size that would never advance.
    #[error("{key} is 0; a page holds at least one row")]
    PageSize {
        /// The key that holds it.
        key: String,
        /// What the page size reported.
        #[source]
        source: crate::cdr::query::PageSizeError,
    },
    /// A configured AQL the runner cannot read.
    #[error("{key} is refused")]
    Aql {
        /// The key that holds it.
        key: String,
        /// Why the query is refused.
        #[source]
        source: Box<crate::aql::AqlError>,
    },
    /// A configured identifier query that binds no parameter it is handed.
    #[error("{key} is refused")]
    IdentifierQuery {
        /// The key that holds it.
        key: String,
        /// Why the query is refused.
        #[source]
        source: crate::facade::search::identifier::IdentifierQueryError,
    },
    /// The change-feed source names neither source.
    #[error("{key} is `{value}`; the sources are aql and ferroehr")]
    FeedSource {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// The change-feed start names no start.
    #[error("{key} is `{value}`; a start is now, beginning or an RFC 3339 instant")]
    FeedStart {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: String,
    },
    /// A count or a duration outside the range its key admits.
    #[error("{key} is {value}; {reason}")]
    Bound {
        /// The key that holds it.
        key: String,
        /// The value it holds.
        value: u64,
        /// Why it is refused.
        reason: &'static str,
    },
    /// A reader name the change feed refuses.
    #[error("{key} is no reader name")]
    ReaderName {
        /// The key that holds it.
        key: String,
        /// Why it is refused.
        #[source]
        source: crate::change_feed::ReaderNameError,
    },
    /// A broker URL that is no `amqp` or `amqps` URL; the URL itself is never
    /// repeated, since it may carry a password.
    #[error("{key} is no amqp:// or amqps:// URL")]
    BrokerUrl {
        /// The key that holds it.
        key: String,
    },
    /// The change feed is on and no consumer follows it.
    #[error("{key} is set, and no consumer follows the change feed; switch one on or the feed off")]
    NoConsumer {
        /// The key that switches the feed on.
        key: String,
    },
    /// A count or a duration is zero where at least one is needed.
    #[error("{key} is 0; it needs at least 1")]
    Zero {
        /// The key that holds it.
        key: String,
    },
    /// A value lies below another it bounds from above.
    #[error("{key} is less than {bound}")]
    Below {
        /// The key that holds it.
        key: String,
        /// The key it may not be less than.
        bound: String,
    },
    /// A lane is switched on and a lane it needs is not.
    #[error("{key} is set, and it needs {needs}")]
    Needs {
        /// The key that switches the lane on.
        key: String,
        /// The lane it needs, as the key that switches it on.
        needs: String,
    },
    /// A value named twice in one list.
    #[error("{key} names {value} twice")]
    Duplicate {
        /// The list that holds it.
        key: String,
        /// The value named twice.
        value: String,
    },
    /// The events lane's TLS configuration could not be built.
    #[error("[events] does not make a TLS configuration for the broker")]
    EventsTls {
        /// What the TLS client reported.
        #[source]
        source: Box<ferrohealth_server::tls_client::TlsClientError>,
    },
    /// The HL7 v2 face's TLS material does not make an acceptor.
    #[error("[hl7v2.tls] does not make a TLS listener")]
    Hl7v2Tls {
        /// What the acceptor reported.
        #[source]
        source: Box<ferrohealth_server::tls::TlsError>,
    },
    /// The plain listener would bind the TLS listener's address.
    #[error(
        "{key} is {value}, the address the TLS listener binds; the plain listener takes its own"
    )]
    SharedListener {
        /// The key that holds it.
        key: String,
        /// The address both name.
        value: String,
    },
    /// A size that would refuse every message.
    #[error("{key} is 0; a frame carries at least one byte")]
    FrameLimit {
        /// The key that holds it.
        key: String,
    },
    /// The mapping set the operations lane runs did not load.
    #[error("the mapping set could not be loaded")]
    Mappings {
        /// Why it did not load.
        #[source]
        source: NoTemplateSource,
    },
    /// An Audit Record Repository base the FHIR Feed refuses.
    #[error("{key} is refused as the base of an Audit Record Repository")]
    AuditBase {
        /// The key that holds it.
        key: String,
        /// Why it is refused.
        #[source]
        source: ihe_atna::atna::feed::FeedConfigError,
    },
    /// A span of time outside the range its key admits.
    #[error("{key} is {value}; {reason}")]
    Span {
        /// The key that holds it.
        key: String,
        /// The span it holds.
        value: ferrohealth_config::units::Duration,
        /// Why it is refused.
        reason: &'static str,
    },
    /// A call may last as long as the hold on the item it is made for.
    #[error(
        "{key} is {value} and {bound} is {limit}; the first has to be shorter, or a replica that lost an item can still send what is old by then"
    )]
    Outlasts {
        /// The key that bounds the call.
        key: &'static str,
        /// The span it holds.
        value: ferrohealth_config::units::Duration,
        /// The key that bounds the hold.
        bound: &'static str,
        /// The span that one holds.
        limit: ferrohealth_config::units::Duration,
    },
}

/// The operations lane has a mapping directory and nowhere to take its
/// templates from.
#[derive(Debug, thiserror::Error)]
#[error(
    "[mappings] directory {} is set with no [mappings] templates and no [cdr]: the FHIRconnect operations have no template to compile against",
    directory.display()
)]
pub struct NoTemplateSource {
    /// The mapping directory that was configured.
    pub directory: PathBuf,
}
