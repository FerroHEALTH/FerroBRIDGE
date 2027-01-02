// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reference CDR's database and server boot, and the reference CDR as a
//! node that checks the facility of every composition a relay client
//! commits.
//!
//! [`relay`] boots the CDR twice on one database. The first boot runs with
//! authentication off, uploads the templates and writes the relay client's
//! policy through the Demographic API, as the reference CDR's worked policy
//! examples do: the provider `ORGANISATION`, the client's `AGENT` carrying
//! its `client_id`, the `ROLE` it performs whose capabilities grant
//! `commit_composition` for its origins, templates and facilities and
//! `query_system_wide`, and the acts-for relationship to the provider. The
//! second boot trusts one `machines` issuer, whose key set is copied into the
//! container, so every commit of that client is checked against its grant.
//! No specification governs the harness: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "test support: the facility CDR stands in for a CDR and answers its JSON bodies"
)]

use crate::containers::{
    CDR, CDR_DATABASE_CA, CDR_DATABASE_ROLE, CDR_PORT, CDR_POSTGRES, CDR_READERS, Cdr,
    HarnessError, NETWORK_SEQUENCE, POSTGRES_PORT, PinnedImage, TLS_ENTRYPOINT, await_readiness,
    cdr_request, log_of, postgres_health_check,
};
use crate::tls::TlsMaterial;
use serde::Serialize;
use std::sync::atomic::Ordering;
use testcontainers::core::{CmdWaitFor, ExecCommand, IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, ContainerRequest, GenericImage, ImageExt};

/// Where the configuration file is copied in the CDR container.
const CONFIG_PATH: &str = "/etc/ferroehr/relay.toml";

/// Where the issuer's key set is copied in the CDR container.
const JWKS_PATH: &str = "/etc/ferroehr/machines.jwks.json";

/// Where a CDR's database answers, as the CDR container reaches it.
#[derive(Debug, Clone)]
pub(crate) struct Placement {
    /// The network the database and the CDR share.
    pub(crate) network: String,
    /// The connection URL of the CDR's role, by container name, verifying
    /// the database's certificate against [`Placement::ca`].
    pub(crate) dsn: String,
    /// The PEM CA the database's certificate chains to.
    pub(crate) ca: Vec<u8>,
}

/// Starts the PostgreSQL of `image`, the one the reference CDR image documents, on a network of
/// its own, serving TCP over TLS only under a throwaway CA, and returns it with where the CDR
/// reaches it.
///
/// # Errors
///
/// Returns [`HarnessError::Tls`] when the TLS material cannot be generated, and
/// [`HarnessError::Container`] when Docker refuses the container.
pub(crate) async fn database(
    image: PinnedImage,
) -> Result<(ContainerAsync<GenericImage>, Placement), HarnessError> {
    let sequence = NETWORK_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let process = std::process::id();
    let network = format!("ferrobridge-e2e-{process}-{sequence}");
    let database_name = format!("ferrobridge-e2e-db-{process}-{sequence}");
    let material =
        TlsMaterial::generate_for(&database_name).map_err(|source| HarnessError::Tls {
            image: image.repository,
            source,
        })?;
    let database = image
        .image()
        .with_entrypoint("/bin/sh")
        .with_wait_for(WaitFor::healthcheck())
        .with_health_check(postgres_health_check(CDR_DATABASE_ROLE, CDR_DATABASE_ROLE))
        .with_env_var("POSTGRES_PASSWORD", "postgres")
        .with_network(network.clone())
        .with_container_name(database_name.clone())
        .with_copy_to("/tls/server.key", material.server_key().to_vec())
        .with_copy_to("/tls/server.crt", material.server_certificate().to_vec())
        .with_cmd(["-c", TLS_ENTRYPOINT])
        .start()
        .await
        .map_err(|source| HarnessError::Container {
            image: image.repository,
            source,
        })?;
    // NOTE: PostgreSQL 19 documentation, section 32.19.1: verify-full checks the chain and that
    // the certificate names the container the CDR dials.
    let dsn = format!(
        "postgres://{CDR_DATABASE_ROLE}:{CDR_DATABASE_ROLE}@{database_name}:{POSTGRES_PORT}/{CDR_DATABASE_ROLE}?sslmode=verify-full&sslrootcert={CDR_DATABASE_CA}"
    );
    let ca = material.ca().to_vec();
    Ok((database, Placement { network, dsn, ca }))
}

/// Starts the CDR `request` describes beside `database` and waits for its
/// readiness endpoint.
///
/// # Errors
///
/// Returns [`HarnessError::Container`] when Docker refuses the container,
/// [`HarnessError::Probe`] when the readiness probe cannot be sent, and
/// [`HarnessError::NotReady`] when the CDR does not answer it in time.
pub(crate) async fn serve(
    database: ContainerAsync<GenericImage>,
    request: ContainerRequest<GenericImage>,
) -> Result<Cdr, HarnessError> {
    let failed = |source| HarnessError::Container {
        image: CDR.repository,
        source,
    };
    let server = request.start().await.map_err(failed)?;
    let origin = match reach(&server).await {
        Ok(origin) => origin,
        Err(source) => {
            return Err(HarnessError::Unserved {
                image: CDR.repository,
                source: Box::new(source),
                log: log_of(&server).await,
            });
        }
    };
    Ok(Cdr {
        server,
        database,
        base_url: format!("{origin}/ferroehr/rest/openehr/v1"),
        extensions_url: format!("{origin}/ferroehr/rest/extensions/v1"),
    })
}

/// The issuer the change-feed readers' grants name; the harness runs the CDR
/// with authentication off, so no token of it is ever checked.
const READER_ISSUER: &str = "urn:ferrobridge:e2e";

/// Grants each of [`CDR_READERS`] the change feed in the party store of
/// `cdr`, so every commit writes its outbox row for them.
///
/// # Errors
///
/// As [`grant`].
pub(crate) async fn grant_readers(cdr: &Cdr) -> Result<(), HarnessError> {
    for reader in CDR_READERS {
        let element = format!("reader={reader}");
        grant(
            cdr,
            reader,
            &[
                "--issuer",
                READER_ISSUER,
                "--client-id",
                reader,
                "--operation",
                "read_change_feed",
                "--element",
                &element,
            ],
        )
        .await?;
    }
    Ok(())
}

/// How many times a reader's feed is read while the CDR has not yet read its
/// grant.
const FEED_ATTEMPTS: u32 = 100;

/// How long the harness waits between two reads of a feed the CDR does not
/// serve yet.
const FEED_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// Reads the outbox feed of each of [`CDR_READERS`] until the CDR serves it,
/// which makes the CDR register the readers its grants name before the first
/// commit. The CDR's copy of the grants takes up a grant committed on the
/// operator's authority on a later request, and until then it answers `404`.
///
/// # Errors
///
/// Returns [`HarnessError::Probe`] when a read cannot be sent, and
/// [`HarnessError::FeedRefused`] when the CDR does not serve a reader's feed
/// within [`FEED_ATTEMPTS`] reads.
pub(crate) async fn open_feeds(cdr: &Cdr) -> Result<(), HarnessError> {
    let http = reqwest::Client::new();
    for reader in CDR_READERS {
        let url = format!(
            "{}/admin/outbox/{reader}?limit=1&domain=clinical",
            cdr.extensions_url
        );
        let mut attempt = 1;
        loop {
            let response = http
                .get(&url)
                .send()
                .await
                .map_err(|source| HarnessError::Probe {
                    url: url.clone(),
                    source,
                })?;
            let status = response.status();
            if status == reqwest::StatusCode::OK {
                break;
            }
            if status != reqwest::StatusCode::NOT_FOUND || attempt >= FEED_ATTEMPTS {
                return Err(HarnessError::FeedRefused { url, status });
            }
            attempt += 1;
            tokio::time::sleep(FEED_INTERVAL).await;
        }
    }
    Ok(())
}

/// Commits a grant in the party store of `cdr` on the operator's authority,
/// running `ferroehr party-binding grant` with `arguments` in its container.
///
/// # Errors
///
/// Returns [`HarnessError::Container`] when the command cannot be run in the
/// container, and [`HarnessError::GrantRefused`] naming `what` when it exits
/// with a failure.
pub(crate) async fn grant(cdr: &Cdr, what: &str, arguments: &[&str]) -> Result<(), HarnessError> {
    let failed = |source| HarnessError::Container {
        image: CDR.repository,
        source,
    };
    let mut command = vec!["/usr/local/bin/ferroehr", "party-binding", "grant"];
    command.extend_from_slice(arguments);
    let mut exec = cdr
        .server
        .exec(ExecCommand::new(command).with_cmd_ready_condition(CmdWaitFor::exit()))
        .await
        .map_err(failed)?;
    if exec.exit_code().await.map_err(failed)? != Some(0) {
        let stderr = exec.stderr_to_vec().await.map_err(failed)?;
        return Err(HarnessError::GrantRefused {
            what: what.to_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        });
    }
    Ok(())
}

/// Returns the origin `server` answers at once its readiness endpoint
/// answers `200`.
async fn reach(server: &ContainerAsync<GenericImage>) -> Result<String, HarnessError> {
    let failed = |source| HarnessError::Container {
        image: CDR.repository,
        source,
    };
    let host = server.get_host().await.map_err(failed)?;
    let port = server
        .get_host_port_ipv4(CDR_PORT.tcp())
        .await
        .map_err(failed)?;
    let origin = format!("http://{host}:{port}");
    await_readiness(&format!("{origin}/health/readiness")).await?;
    Ok(origin)
}

/// One facility identifier a relay client commits for: an
/// `{ issuer, id }` entry of its `facilities`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Facility {
    /// The identifier's issuer, `DV_IDENTIFIER.issuer`.
    pub issuer: String,
    /// The identifier, `DV_IDENTIFIER.id`.
    pub id: String,
}

/// The client credentials client the CDR declares as a system client, of the
/// `relay` origin, the `device` origin or both, and the `machines` issuer whose
/// tokens name it.
#[derive(Debug, Clone)]
pub struct RelayClient {
    /// The issuer identifier its tokens carry in `iss`.
    pub issuer: String,
    /// The audience its tokens carry in `aud`.
    pub audience: String,
    /// The JWK Set of the issuer's public keys.
    pub keys: jsonwebtoken::jwk::JwkSet,
    /// The client id its tokens name.
    pub client_id: String,
    /// The healthcare provider it acts for.
    pub provider: Facility,
    /// The facility identifiers it may commit for.
    pub facilities: Vec<Facility>,
    /// The operational templates it may commit, each uploaded before the
    /// declaring boot: the template id and the OPT 1.4 document.
    pub templates: Vec<(String, Vec<u8>)>,
    /// The origins it commits under: `relay`, `device` or both.
    pub origins: Vec<String>,
    /// The issuers of the device identifiers a `device` client names.
    pub device_identifier_issuers: Vec<String>,
    /// The issuers of the professionals a `relay` client may name.
    pub professional_identifier_issuers: Vec<String>,
}

/// A relay CDR could not be booted.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RelayError {
    /// A container could not be started or did not become ready.
    #[error(transparent)]
    Harness(#[from] HarnessError),
    /// The configuration could not be written.
    #[error("the relay configuration could not be written")]
    Configuration(#[source] toml::ser::Error),
    /// The key set could not be written.
    #[error("the key set could not be written")]
    Keys(#[source] serde_json::Error),
    /// A template upload could not be sent.
    #[error("the template {template} could not be uploaded")]
    Upload {
        /// The template id.
        template: String,
        /// What the HTTP stack reported.
        #[source]
        source: reqwest::Error,
    },
    /// The CDR refused a template upload.
    #[error("the CDR answered {status} to the upload of the template {template}")]
    Refused {
        /// The template id.
        template: String,
        /// The status it answered.
        status: reqwest::StatusCode,
    },
    /// The first boot's server could not be removed.
    #[error("the first boot's CDR could not be removed")]
    Remove(#[source] testcontainers::TestcontainersError),
    /// A policy party could not be written or its answer read.
    #[error("the policy party at {url} could not be written")]
    Write {
        /// The Demographic API URL.
        url: String,
        /// What the HTTP stack reported.
        #[source]
        source: reqwest::Error,
    },
    /// The CDR refused a policy party.
    #[error("the CDR answered {status} to the policy party at {url}: {body}")]
    PartyRefused {
        /// The Demographic API URL.
        url: String,
        /// The status it answered.
        status: reqwest::StatusCode,
        /// The body it answered.
        body: String,
    },
    /// The CDR answered a written party with no version id.
    #[error("the CDR answered the policy party at {url} with no version id")]
    Answer {
        /// The Demographic API URL.
        url: String,
    },
}

/// The operations the party store may grant: the change-feed readers' and
/// the relay client's.
const GRANTS_ALLOWED: &str = "commit_composition,query_system_wide,read_change_feed";

/// The configuration file of the declaring boot.
#[derive(Debug, Serialize)]
struct Configuration<'a> {
    auth: Auth<'a>,
    authz: Authz<'a>,
}

/// `[auth]`: one `machines` issuer whose key set is the copied file.
#[derive(Debug, Serialize)]
struct Auth<'a> {
    enabled: bool,
    issuer: std::collections::BTreeMap<&'a str, TrustedIssuer<'a>>,
}

/// One `[auth.issuer.<name>]` table.
#[derive(Debug, Serialize)]
struct TrustedIssuer<'a> {
    issuer: &'a str,
    audience: Vec<&'a str>,
    jwks_file: &'a str,
    profile: IssuerProfile<'a>,
}

/// `[auth.issuer.<name>.profile]`.
#[derive(Debug, Serialize)]
struct IssuerProfile<'a> {
    token_types: Vec<&'a str>,
}

/// `[authz]`: the provider the deployment acts for, which the CDR requires
/// once authentication is on.
#[derive(Debug, Serialize)]
struct Authz<'a> {
    party_binding: PartyBinding<'a>,
}

/// `[authz.party_binding]`.
#[derive(Debug, Serialize)]
struct PartyBinding<'a> {
    provider: &'a Facility,
}

/// The `TERMINOLOGY_ID` of the draft openEHR access terminology the
/// reference CDR reads its grants in.
const ACCESS: &str = "openehr_access";

/// Returns an `archetype_details` naming `archetype` and its template
/// `archetype.0.0`.
fn archetyped(archetype: &str) -> serde_json::Value {
    serde_json::json!({
        "_type": "ARCHETYPED",
        "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
        "template_id": { "_type": "TEMPLATE_ID", "value": format!("{archetype}.0.0") },
        "rm_version": "1.1.0"
    })
}

/// Returns a `DV_CODED_TEXT` of the access terminology.
fn access_code(code: &str) -> serde_json::Value {
    serde_json::json!({
        "_type": "DV_CODED_TEXT",
        "value": code,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": ACCESS },
            "code_string": code
        }
    })
}

/// Returns the grant element `node` that names `operation`.
fn operation(node: &str, operation: &str) -> serde_json::Value {
    serde_json::json!({
        "_type": "ELEMENT",
        "archetype_node_id": node,
        "name": { "_type": "DV_TEXT", "value": "Operation" },
        "value": access_code(operation)
    })
}

/// Returns the scope element `node` named by the access code `code`, holding
/// `value`.
fn scoped(node: &str, code: &str, value: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "_type": "ELEMENT",
        "archetype_node_id": node,
        "name": access_code(code),
        "value": value
    })
}

/// Returns a `DV_TEXT` of `value`.
fn text(value: &str) -> serde_json::Value {
    serde_json::json!({ "_type": "DV_TEXT", "value": value })
}

/// Returns a `PARTY_REF` to the demographic party `id` of `kind`.
fn party_ref(kind: &str, id: &str) -> serde_json::Value {
    serde_json::json!({
        "_type": "PARTY_REF",
        "namespace": "demographic",
        "type": kind,
        "id": { "_type": "HIER_OBJECT_ID", "value": id }
    })
}

/// Returns the single-item `ITEM_TREE` `node` of `items`.
fn tree(node: &str, name: &str, items: &[serde_json::Value]) -> serde_json::Value {
    serde_json::json!({
        "_type": "ITEM_TREE",
        "archetype_node_id": node,
        "name": text(name),
        "items": items
    })
}

/// Returns the `PARTY_IDENTITY` `identity` whose tree `details` holds one
/// `DV_TEXT` element `element` of `name`.
fn named(identity: &str, details: &str, element: &str, name: &str) -> serde_json::Value {
    serde_json::json!([{
        "_type": "PARTY_IDENTITY",
        "archetype_node_id": identity,
        "name": text("Name"),
        "details": tree(details, "Items", &[serde_json::json!({
            "_type": "ELEMENT",
            "archetype_node_id": element,
            "name": text("Name"),
            "value": text(name)
        })])
    }])
}

impl RelayClient {
    /// Returns the configuration file of the declaring boot.
    fn configuration(&self) -> Result<String, RelayError> {
        let configuration = Configuration {
            auth: Auth {
                enabled: true,
                issuer: std::collections::BTreeMap::from([(
                    "machines",
                    TrustedIssuer {
                        issuer: &self.issuer,
                        audience: vec![&self.audience],
                        jwks_file: JWKS_PATH,
                        profile: IssuerProfile {
                            token_types: vec!["at+jwt"],
                        },
                    },
                )]),
            },
            authz: Authz {
                party_binding: PartyBinding {
                    provider: &self.provider,
                },
            },
        };
        toml::to_string(&configuration).map_err(RelayError::Configuration)
    }

    /// Returns the provider `ORGANISATION`, identified by its provider
    /// identifier.
    fn organisation(&self) -> serde_json::Value {
        let identifier = scoped(
            "id3",
            "provider",
            &serde_json::json!({
                "_type": "DV_IDENTIFIER",
                "issuer": self.provider.issuer,
                "id": self.provider.id,
                "type": "provider"
            }),
        );
        serde_json::json!({
            "_type": "ORGANISATION",
            "archetype_node_id": "openEHR-DEMOGRAPHIC-ORGANISATION.healthcare_provider.v1",
            "archetype_details": archetyped("openEHR-DEMOGRAPHIC-ORGANISATION.healthcare_provider.v1"),
            "name": text("Provider"),
            "details": tree("id2", "Identifiers", &[identifier]),
            "identities": named("id4", "id5", "id6", "Synthetic provider")
        })
    }

    /// Returns the client's `AGENT`, carrying its `client_id`, with the
    /// `ROLE` it performs and its acts-for relationship to `provider` once
    /// both are known.
    fn agent(&self, acting: Option<(&str, &str, &str)>) -> serde_json::Value {
        let client_id = scoped(
            "id3",
            "client_id",
            &serde_json::json!({
                "_type": "DV_IDENTIFIER",
                "issuer": self.issuer,
                "id": self.client_id,
                "type": "client_id"
            }),
        );
        let mut agent = serde_json::json!({
            "_type": "AGENT",
            "archetype_node_id": "openEHR-DEMOGRAPHIC-AGENT.system.v1",
            "archetype_details": archetyped("openEHR-DEMOGRAPHIC-AGENT.system.v1"),
            "name": text("System agent"),
            "details": tree("id2", "Identifiers", &[client_id]),
            "identities": named("id4", "id5", "id6", "FerroBRIDGE")
        });
        if let (Some((agent_id, role, provider)), Some(fields)) = (acting, agent.as_object_mut()) {
            fields.insert(
                String::from("roles"),
                serde_json::json!([party_ref("ROLE", role)]),
            );
            fields.insert(
                String::from("relationships"),
                serde_json::json!([{
                    "_type": "PARTY_RELATIONSHIP",
                    "archetype_node_id": "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.acts_for.v1",
                    "name": {
                        "_type": "DV_CODED_TEXT",
                        "value": "Acts for",
                        "defining_code": {
                            "_type": "CODE_PHRASE",
                            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                            "code_string": "at10"
                        }
                    },
                    "details": tree("id3", "Details", &[serde_json::json!({
                        "_type": "ELEMENT",
                        "archetype_node_id": "id6",
                        "name": text("Acts-for code"),
                        "value": access_code("acts_for")
                    })]),
                    "source": party_ref("AGENT", agent_id),
                    "target": party_ref("ORGANISATION", provider)
                }]),
            );
        }
        agent
    }

    /// Returns the `ROLE` the `AGENT` `agent` performs: one capability per
    /// origin granting `commit_composition` for the client's templates and
    /// facilities, a `device` one with its identifier issuers, and one
    /// granting `query_system_wide`.
    fn role(&self, agent: &str) -> serde_json::Value {
        let mut capabilities: Vec<serde_json::Value> =
            self.origins
                .iter()
                .map(|origin| {
                    let mut items = vec![
                        operation("id90", "commit_composition"),
                        scoped("id18", "origin", &access_code(origin)),
                    ];
                    items.extend(
                        self.templates
                            .iter()
                            .map(|(template, _)| scoped("id9", "template", &text(template))),
                    );
                    items.extend(self.facilities.iter().map(|facility| {
                        serde_json::json!({
                            "_type": "CLUSTER",
                            "archetype_node_id": "id10",
                            "name": access_code("facility"),
                            "items": [
                                scoped("id11", "issuer", &text(&facility.issuer)),
                                scoped("id12", "identifier", &text(&facility.id)),
                            ]
                        })
                    }));
                    if origin == "device" {
                        items.extend(self.device_identifier_issuers.iter().map(|issuer| {
                            scoped("id14", "device_identifier_issuer", &text(issuer))
                        }));
                    }
                    if origin == "relay" {
                        items.extend(self.professional_identifier_issuers.iter().map(|issuer| {
                            scoped("id20", "professional_identifier_issuer", &text(issuer))
                        }));
                    }
                    serde_json::json!({
                        "_type": "CAPABILITY",
                        "archetype_node_id": "id6",
                        "name": text(origin),
                        "credentials": tree("id8", "Grant", &items)
                    })
                })
                .collect();
        capabilities.push(serde_json::json!({
            "_type": "CAPABILITY",
            "archetype_node_id": "id6",
            "name": text("Query"),
            "credentials": tree("id8", "Grant", &[operation("id90", "query_system_wide")])
        }));
        serde_json::json!({
            "_type": "ROLE",
            "archetype_node_id": "openEHR-DEMOGRAPHIC-ROLE.system_client.v1",
            "archetype_details": archetyped("openEHR-DEMOGRAPHIC-ROLE.system_client.v1"),
            "name": text("System client"),
            "identities": named("id2", "id3", "id4", "FerroBRIDGE writes"),
            "performer": party_ref("AGENT", agent),
            "capabilities": capabilities
        })
    }
}

/// Starts the reference CDR granting `client` its relay writes, with its
/// templates stored, and waits for its readiness endpoint.
///
/// Every commit the CDR answers carries the facility check of the client's
/// grant: a composition naming no facility of `client.facilities` is refused
/// with `422`.
///
/// # Errors
///
/// Returns [`RelayError`] when a container cannot be started, a template or
/// a policy party is refused, or the configuration cannot be written.
pub async fn relay(client: &RelayClient) -> Result<Cdr, RelayError> {
    let configuration = client.configuration()?;
    let keys = serde_json::to_vec(&client.keys).map_err(RelayError::Keys)?;
    let (database, placement) = database(CDR_POSTGRES).await?;
    let first = serve(
        database,
        cdr_request(placement.clone())
            .with_env_var("FERROEHR__AUTHZ__GRANTS__ALLOWED", GRANTS_ALLOWED),
    )
    .await?;
    upload(first.base_url(), &client.templates).await?;
    let demographic = format!("{}/demographic", first.base_url());
    let provider = create(
        &format!("{demographic}/organisation"),
        &client.organisation(),
    )
    .await?;
    let (agent, agent_version) =
        written(&format!("{demographic}/agent"), &client.agent(None)).await?;
    let role = create(&format!("{demographic}/role"), &client.role(&agent)).await?;
    update(
        &format!("{demographic}/agent/{agent}"),
        &agent_version,
        &client.agent(Some((&agent, &role, &provider))),
    )
    .await?;
    let Cdr {
        server, database, ..
    } = first;
    server.rm().await.map_err(RelayError::Remove)?;
    let request = cdr_request(placement)
        .with_env_var("FERROEHR__AUTH__ENABLED", "true")
        .with_env_var("FERROEHR__AUTHZ__GRANTS__ALLOWED", GRANTS_ALLOWED)
        .with_env_var("FERROEHR_CONFIG", CONFIG_PATH)
        .with_copy_to(CONFIG_PATH, configuration.into_bytes())
        .with_copy_to(JWKS_PATH, keys);
    let cdr = serve(database, request).await?;
    grant_readers(&cdr).await?;
    Ok(cdr)
}

/// Writes the party `body` with `POST url` and returns its object id.
async fn create(url: &str, body: &serde_json::Value) -> Result<String, RelayError> {
    Ok(written(url, body).await?.0)
}

/// Writes the party `body` with `POST url` and returns its object id and
/// its version id.
async fn written(url: &str, body: &serde_json::Value) -> Result<(String, String), RelayError> {
    let answer = send(reqwest::Client::new().post(url), url, body).await?;
    let version = answer
        .pointer("/uid/value")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| RelayError::Answer {
            url: url.to_owned(),
        })?
        .to_owned();
    let object = version
        .split("::")
        .next()
        .ok_or_else(|| RelayError::Answer {
            url: url.to_owned(),
        })?
        .to_owned();
    Ok((object, version))
}

/// Writes the new version `body` of the party at `url` over `version`.
async fn update(url: &str, version: &str, body: &serde_json::Value) -> Result<(), RelayError> {
    let request = reqwest::Client::new()
        .put(url)
        .header(reqwest::header::IF_MATCH, format!("\"{version}\""));
    send(request, url, body).await?;
    Ok(())
}

/// Sends the party `body` to `url` and returns the representation the CDR
/// answers with.
async fn send(
    request: reqwest::RequestBuilder,
    url: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, RelayError> {
    let failed = |source| RelayError::Write {
        url: url.to_owned(),
        source,
    };
    let response = request
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header("Prefer", "return=representation")
        .json(body)
        .send()
        .await
        .map_err(failed)?;
    let status = response.status();
    if !status.is_success() {
        return Err(RelayError::PartyRefused {
            url: url.to_owned(),
            status,
            body: response.text().await.map_err(failed)?,
        });
    }
    response.json().await.map_err(failed)
}

/// Uploads each template of `templates` through the Definition API.
async fn upload(base_url: &str, templates: &[(String, Vec<u8>)]) -> Result<(), RelayError> {
    let client = reqwest::Client::new();
    for (template, document) in templates {
        let response = client
            .post(format!("{base_url}/definition/template/adl1.4"))
            .header(reqwest::header::CONTENT_TYPE, "application/xml")
            .body(document.clone())
            .send()
            .await
            .map_err(|source| RelayError::Upload {
                template: template.clone(),
                source,
            })?;
        if response.status() != reqwest::StatusCode::CREATED {
            return Err(RelayError::Refused {
                template: template.clone(),
                status: response.status(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Facility, RelayClient};

    fn client(origins: &[&str]) -> RelayClient {
        RelayClient {
            issuer: String::from("https://machines.example"),
            audience: String::from("ferroehr-machines"),
            keys: jsonwebtoken::jwk::JwkSet { keys: Vec::new() },
            client_id: String::from("ferrobridge"),
            provider: Facility {
                issuer: String::from("urn:oid:2.999.7"),
                id: String::from("clinic"),
            },
            facilities: vec![Facility {
                issuer: String::from("urn:oid:2.999.1"),
                id: String::from("NORTHWARD"),
            }],
            templates: vec![(String::from("synthetic.v1"), Vec::new())],
            origins: origins.iter().map(|origin| (*origin).to_owned()).collect(),
            device_identifier_issuers: vec![String::from("urn:oid:2.999.9")],
            professional_identifier_issuers: vec![String::from("urn:oid:2.999.8")],
        }
    }

    /// Returns the text of every element of `capability` named by the access
    /// code `code`.
    fn granted(capability: &serde_json::Value, code: &str) -> Vec<String> {
        capability["credentials"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["name"]["defining_code"]["code_string"] == code)
            .map(|item| {
                item["value"]["value"]
                    .as_str()
                    .or_else(|| item["value"]["defining_code"]["code_string"].as_str())
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn a_device_client_is_granted_its_identifier_issuers() {
        let role = client(&["device"]).role("agent");
        let device = &role["capabilities"][0];
        assert_eq!(vec!["device"], granted(device, "origin"));
        assert_eq!(
            vec!["urn:oid:2.999.9"],
            granted(device, "device_identifier_issuer")
        );
    }

    #[test]
    fn the_role_grants_the_client_its_templates_and_facilities() {
        let role = client(&["relay"]).role("agent");
        assert_eq!("agent", role["performer"]["id"]["value"].as_str().unwrap());
        let relay = &role["capabilities"][0];
        assert_eq!(
            "commit_composition",
            relay["credentials"]["items"][0]["value"]["defining_code"]["code_string"]
        );
        assert_eq!(vec!["relay"], granted(relay, "origin"));
        assert_eq!(vec!["synthetic.v1"], granted(relay, "template"));
        assert_eq!(
            Vec::<String>::new(),
            granted(relay, "device_identifier_issuer")
        );
        let facility = &relay["credentials"]["items"][3];
        assert_eq!("facility", facility["name"]["defining_code"]["code_string"]);
        assert_eq!("NORTHWARD", facility["items"][1]["value"]["value"]);
        assert_eq!(
            "query_system_wide",
            role["capabilities"][1]["credentials"]["items"][0]["value"]["defining_code"]["code_string"]
        );
    }

    #[test]
    fn the_agent_carries_its_client_id_and_acts_for_the_provider() {
        let agent = client(&["relay"]).agent(Some(("agent", "role", "provider")));
        let client_id = &agent["details"]["items"][0];
        assert_eq!(
            "client_id",
            client_id["name"]["defining_code"]["code_string"]
        );
        assert_eq!("ferrobridge", client_id["value"]["id"]);
        assert_eq!("role", agent["roles"][0]["id"]["value"]);
        assert_eq!(
            "provider",
            agent["relationships"][0]["target"]["id"]["value"]
        );
    }

    #[test]
    fn the_configuration_trusts_the_machines_issuer() {
        let written: toml::Table =
            toml::from_str(&client(&["relay"]).configuration().unwrap()).unwrap();
        let machines = &written["auth"]["issuer"]["machines"];
        assert_eq!(
            "https://machines.example",
            machines["issuer"].as_str().unwrap()
        );
        assert_eq!(
            "at+jwt",
            machines["profile"]["token_types"][0].as_str().unwrap()
        );
        assert_eq!(
            "clinic",
            written["authz"]["party_binding"]["provider"]["id"]
                .as_str()
                .unwrap()
        );
    }
}
