// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reference CDR with authentication on, reached by a Basic user bound
//! to a professional `PERSON`, the posture a deployment of it runs in.
//!
//! [`bound`] boots the CDR once, with authentication on, storing its shipped
//! professional `PERSON` and `ROLE` definitions. It trusts one `machines`
//! issuer for its SCIM client and one `persons` issuer the Basic user binds
//! under, both with the key set of the given provider, maps the Basic user to
//! the binding key and makes it the first administrator. The harness grants
//! the SCIM client `scim_provision` on the operator's authority, provisions
//! the `PERSON` through `/scim/v2/Users` (RFC 7644 §3.3), grants that
//! `PERSON` its SMART scopes (`hold_scopes`) and uploads the given templates
//! as the Basic user, so the CDR writes the committer of every commit from
//! the bound party. No specification governs the harness: our own design,
//! after the reference CDR's quickstart.

#![expect(
    clippy::disallowed_types,
    reason = "test support: the bound CDR answers JSON bodies"
)]

use crate::containers::{CDR_POSTGRES, Cdr, HarnessError, cdr_request};
use crate::facility_cdr::{database, grant, grant_readers, serve};
use crate::oidc::{Provider, ProviderError};
use testcontainers::ImageExt;

/// Where the configuration file is copied in the CDR container.
const CONFIG_PATH: &str = "/etc/ferroehr/bound.toml";

/// Where the issuers' key set is copied in the CDR container.
const JWKS_PATH: &str = "/etc/ferroehr/bound.jwks.json";

/// The Basic user the bridge reaches the CDR as.
pub const BASIC_USER: &str = "ferrobridge";

/// A bound CDR and the password of [`BASIC_USER`] at it, drawn for the run.
pub struct Bound {
    /// The CDR.
    cdr: Cdr,
    /// The Basic user's password.
    password: String,
}

impl Bound {
    /// Returns the CDR.
    #[must_use]
    pub const fn cdr(&self) -> &Cdr {
        &self.cdr
    }

    /// Returns the password of [`BASIC_USER`].
    #[must_use]
    pub fn password(&self) -> &str {
        &self.password
    }
}

impl std::fmt::Debug for Bound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bound")
            .field("cdr", &self.cdr)
            .finish_non_exhaustive()
    }
}

/// The issuer the reference CDR names a Basic user under in the committer
/// placeholder it accepts, its `[api] basic_issuer`, which `[cdr]
/// committer_issuer` states.
pub const COMMITTER_ISSUER: &str = "ferrobridge-e2e.test";

/// The name the SCIM client provisions the professional `PERSON` with.
pub const PERSON_NAME: &str = "Synthetic Professional";

/// The issuer of the SCIM client's tokens.
const MACHINES: &str = "https://machines.ferrobridge.test";

/// The `persons` issuer the Basic user binds under; it signs nothing.
const BASIC_USERS: &str = "https://basic-users.ferrobridge.test";

/// The identifier issuer of the binding keys.
const BINDING_ISSUER: &str = "urn:ferrobridge:basic-user";

/// The SCIM client's id and the scope its token holds.
const SCIM_CLIENT: (&str, &str) = ("ferrobridge-scim", "ferroehr/scim");

/// The audience the CDR accepts the SCIM client's tokens for.
const SCIM_AUDIENCE: &str = "ferroehr-scim";

/// The SMART scopes the Basic user's `PERSON` holds through its
/// `hold_scopes` grant.
const BASIC_USER_SCOPES: [&str; 4] = [
    "user/composition-*.cruds",
    "user/template-*.cruds",
    "user/aql-*.cruds",
    "user/ehr-*.cruds",
];

/// The operations the party store may grant: the change-feed readers', the
/// SCIM client's and the Basic user's.
const GRANTS_ALLOWED: &str = "commit_composition,read_change_feed,scim_provision,hold_scopes";

/// A bound CDR could not be booted.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BoundError {
    /// A container could not be started or did not become ready.
    #[error(transparent)]
    Harness(#[from] HarnessError),
    /// The key set could not be written.
    #[error("the key set could not be written")]
    Keys(#[source] serde_json::Error),
    /// The SCIM client's token could not be signed.
    #[error("the SCIM client's token could not be signed")]
    Token(#[source] ProviderError),
    /// A request to the CDR could not be sent.
    #[error("the request for {what} could not be sent")]
    Send {
        /// What the request was for.
        what: String,
        /// What the HTTP stack reported.
        #[source]
        source: reqwest::Error,
    },
    /// The CDR refused a request.
    #[error("the CDR answered {status} to {what}: {body}")]
    Refused {
        /// What the request was for.
        what: String,
        /// The status it answered.
        status: reqwest::StatusCode,
        /// The body it answered.
        body: String,
    },
    /// The Basic user's password could not be drawn.
    #[error("the Basic user's password could not be drawn")]
    Random(#[source] aws_lc_rs::error::Unspecified),
    /// The Basic user's password could not be hashed.
    #[error("the Basic user's password could not be hashed")]
    Hash(#[source] argon2::password_hash::Error),
}

/// Returns the configuration of the second boot.
fn configuration(public_base_url: &str, password_hash: &str) -> String {
    format!(
        r#"[auth]
enabled = true

[auth.issuer.basic_users]
issuer = "{BASIC_USERS}"
audience = ["ferroehr-basic-users"]
jwks_file = "{JWKS_PATH}"

[auth.issuer.basic_users.party]
identifier_issuer = "{BINDING_ISSUER}"
identifier_type = "login"

[auth.issuer.machines]
issuer = "{MACHINES}"
audience = ["{SCIM_AUDIENCE}"]
jwks_file = "{JWKS_PATH}"

[auth.issuer.machines.profile]
token_types = ["at+jwt"]

[[auth.basic.users]]
user = "{BASIC_USER}"
password_hash = "{password_hash}"

[server]
public_base_url = "{public_base_url}"

[api]
basic_issuer = "{COMMITTER_ISSUER}"

[auth.scim]

[authz.party_binding]
provider = {{ issuer = "urn:oid:2.999.7.9", id = "ferrobridge-e2e" }}

[[authz.party_binding.basic_user]]
user = "{BASIC_USER}"
key_issuer = "{BINDING_ISSUER}"
key = "{BASIC_USER}"

[authz.rbac]
enabled = false
first_admin = "{BASIC_USER}"
"#
    )
}

/// Starts the reference CDR with authentication on and [`BASIC_USER`] bound.
///
/// `templates` are stored first, each an OPT 1.4 document by its template
/// id. The CDR trusts `provider`'s key set, and the Basic user binds to a
/// professional `PERSON` named [`PERSON_NAME`] the harness provisions.
///
/// # Errors
///
/// Returns [`BoundError`] when a container cannot be started, a definition
/// or the provisioning is refused, or a request cannot be sent.
pub async fn bound(provider: &Provider, templates: &[(&str, &str)]) -> Result<Bound, BoundError> {
    let (password, password_hash) = password()?;
    let keys = serde_json::to_vec(&provider.jwks()).map_err(BoundError::Keys)?;
    let (database, placement) = database(CDR_POSTGRES).await?;
    let http = reqwest::Client::new();
    let request = cdr_request(placement)
        .with_env_var("FERROEHR__AUTH__ENABLED", "true")
        .with_env_var("FERROEHR_CONFIG", CONFIG_PATH)
        .with_copy_to(
            CONFIG_PATH,
            configuration("http://localhost:8080", &password_hash).into_bytes(),
        )
        .with_copy_to(JWKS_PATH, keys)
        .with_env_var("FERROEHR__AUTHZ__GRANTS__ALLOWED", GRANTS_ALLOWED);
    let cdr = serve(database, request).await?;
    grant_readers(&cdr).await?;
    let (client, scope) = SCIM_CLIENT;
    grant(
        &cdr,
        "the SCIM client's scim_provision",
        &[
            "--issuer",
            MACHINES,
            "--client-id",
            client,
            "--operation",
            "scim_provision",
            "--element",
            &format!("binding_issuer={BINDING_ISSUER}"),
            "--element",
            &format!("token_scope={scope}"),
        ],
    )
    .await?;
    once_granted(async || provision(&http, provider, cdr.base_url()).await).await?;
    let mut held = vec!["--basic-user", BASIC_USER, "--operation", "hold_scopes"];
    let scopes: Vec<String> = BASIC_USER_SCOPES
        .iter()
        .map(|scope| format!("scope={scope}"))
        .collect();
    for scope in &scopes {
        held.extend(["--element", scope.as_str()]);
    }
    grant(&cdr, "the Basic user's hold_scopes", &held).await?;
    for (id, opt) in templates {
        once_granted(async || {
            let request = http
                .post(format!("{}/definition/template/adl1.4", cdr.base_url()))
                .basic_auth(BASIC_USER, Some(&password))
                .header(reqwest::header::CONTENT_TYPE, "application/xml")
                .body(String::from(*opt));
            expect(request, id, reqwest::StatusCode::CREATED).await
        })
        .await?;
    }
    Ok(Bound { cdr, password })
}

/// Draws a password for the run and returns it with its Argon2id PHC string.
fn password() -> Result<(String, String), BoundError> {
    use aws_lc_rs::rand::SecureRandom as _;
    use base64::Engine as _;
    let mut bytes = [0_u8; 24];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(BoundError::Random)?;
    let password = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    let mut salt = [0_u8; 16];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut salt)
        .map_err(BoundError::Random)?;
    let hash = argon2::password_hash::PasswordHasher::hash_password_with_salt(
        &argon2::Argon2::default(),
        password.as_bytes(),
        &salt,
    )
    .map_err(BoundError::Hash)?
    .to_string();
    Ok((password, hash))
}

/// How many times a request is sent while the CDR has not yet read the grant
/// it needs.
const GRANTED_ATTEMPTS: u32 = 20;

/// Runs `send` again while the CDR answers it `403`, up to
/// [`GRANTED_ATTEMPTS`] times: the CDR's copy of the grants takes up a grant
/// committed on the operator's authority on a later request.
async fn once_granted(send: impl AsyncFn() -> Result<(), BoundError>) -> Result<(), BoundError> {
    let mut attempt = 1;
    loop {
        match send().await {
            Err(BoundError::Refused { status, .. })
                if status == reqwest::StatusCode::FORBIDDEN && attempt < GRANTED_ATTEMPTS =>
            {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            answer => return answer,
        }
    }
}

/// Provisions the professional `PERSON` [`BASIC_USER`] binds to through the
/// CDR's SCIM endpoint, under a token of the SCIM client.
async fn provision(
    http: &reqwest::Client,
    provider: &Provider,
    base_url: &str,
) -> Result<(), BoundError> {
    let (client, scope) = SCIM_CLIENT;
    let now = jiff::Timestamp::now().as_second();
    let mut header = Provider::header();
    header.typ = Some(String::from("at+jwt"));
    let token = provider
        .sign(
            &header,
            &serde_json::json!({
                "iss": MACHINES,
                "aud": SCIM_AUDIENCE,
                "sub": client,
                "client_id": client,
                "iat": now,
                "exp": now.saturating_add(300),
                "jti": "synthetic-scim-access",
                "scope": scope,
            }),
        )
        .map_err(BoundError::Token)?;
    let origin = base_url
        .strip_suffix("/ferroehr/rest/openehr/v1")
        .unwrap_or(base_url);
    let request = http
        .post(format!("{origin}/scim/v2/Users"))
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/scim+json")
        .body(
            serde_json::json!({
                "schemas": [
                    "urn:ietf:params:scim:schemas:core:2.0:User",
                    "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:User"
                ],
                "userName": BASIC_USER,
                "name": { "formatted": PERSON_NAME },
                "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:User": {
                    "loginIdentifier": BASIC_USER
                }
            })
            .to_string(),
        );
    expect(
        request,
        "the SCIM provisioning",
        reqwest::StatusCode::CREATED,
    )
    .await
}

/// Sends `request` for `what` and refuses any answer but `status`.
async fn expect(
    request: reqwest::RequestBuilder,
    what: &str,
    status: reqwest::StatusCode,
) -> Result<(), BoundError> {
    let response = request.send().await.map_err(|source| BoundError::Send {
        what: what.to_owned(),
        source,
    })?;
    if response.status() == status {
        return Ok(());
    }
    let answered = response.status();
    Err(BoundError::Refused {
        what: what.to_owned(),
        status: answered,
        body: response
            .text()
            .await
            .unwrap_or_else(|error| format!("(the body could not be read: {error})")),
    })
}

#[cfg(test)]
mod tests {
    use super::{BASIC_USER, configuration};

    #[test]
    fn the_configuration_binds_the_basic_user_as_the_first_administrator() {
        let written: toml::Table = toml::from_str(&configuration(
            "http://localhost:8080",
            "$argon2id$synthetic",
        ))
        .unwrap();
        assert_eq!(
            BASIC_USER,
            written["authz"]["party_binding"]["basic_user"][0]["user"]
                .as_str()
                .unwrap()
        );
        assert_eq!(
            BASIC_USER,
            written["authz"]["rbac"]["first_admin"].as_str().unwrap()
        );
        assert_eq!(
            "urn:ferrobridge:basic-user",
            written["auth"]["issuer"]["basic_users"]["party"]["identifier_issuer"]
                .as_str()
                .unwrap()
        );
        assert_eq!(
            "at+jwt",
            written["auth"]["issuer"]["machines"]["profile"]["token_types"][0]
                .as_str()
                .unwrap()
        );
        let user = written["auth"]["basic"]["users"][0].as_table().unwrap();
        assert_eq!(
            vec!["password_hash", "user"],
            user.keys().map(String::as_str).collect::<Vec<_>>()
        );
        assert!(written["auth"].get("scim").is_some());
    }
}
