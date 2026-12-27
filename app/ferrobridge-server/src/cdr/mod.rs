// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The openEHR CDR, reached through the generated ITS-REST 1.1.0 client of
//! `openehr-its`.
//!
//! The generated per-group clients (`openehr_its::rest::generated::<group>::client`)
//! own every operation: the path, the parameters, `Prefer`, `If-Match`, the
//! documented statuses as one outcome enum per call, and the retry over
//! idempotent methods. This module holds what the bridge adds on top: the
//! handle built from `[cdr]`, the committal metadata values, the
//! `X-Request-Id` echo, the upstream answer kept for the response headers the
//! generated outcomes do not declare, the typed identifiers an `ETag` names,
//! the two-route template fetch and the AQL paging.
//!
//! openEHR is a registered trademark of the openEHR Foundation.

pub mod commit;
mod composition;
pub mod config;
mod contribution;
pub mod demographic;
pub mod drafts;
mod ehr;
pub mod ehr_access;
pub mod error;
pub mod held;
pub mod ids;
pub mod onward;
pub mod query;
pub mod reach;
pub mod template;
mod transport;
pub mod versions;

use http::HeaderMap;
use http::HeaderName;
use http::HeaderValue;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::client::Client;
use openehr_its::rest::client::ClientError;
use openehr_its::rest::client::Credentials;
use openehr_its::rest::client::ReqwestTransport;
use openehr_its::rest::client::RetryPolicy;
use openehr_its::rest::client::Transport;
use openehr_its::rest::generated::common::Identifier;
use openehr_its::rest::generated::definition::DefinitionTemplateAdl14ListParams;
use openehr_its::rest::generated::definition::client::DefinitionClient;
use openehr_its::rest::generated::definition::client::DefinitionTemplateAdl14ListOutcome;
use openehr_its::rest::runtime::Representation;

use crate::cdr::config::CdrConfig;
use crate::cdr::config::CdrCredentials;
use crate::cdr::error::CdrError;
use crate::cdr::error::TokenClientError;
use crate::cdr::error::Upstream;
use crate::cdr::ids::ContributionUid;
use crate::cdr::ids::EhrId;
use crate::cdr::ids::IdError;
use crate::cdr::ids::RequestId;
use crate::cdr::transport::Scoped;
use crate::credentials::UpstreamToken;

/// The openEHR ITS-REST release the bridge speaks.
///
/// The release is published at <https://specifications.openehr.org/releases/ITS-REST/Release-1.1.0/>.
pub const ITS_REST_VERSION: &str = "1.1.0";

/// The correlation header the bridge echoes onto every CDR call.
const REQUEST_ID: &str = "x-request-id";

/// The `Prefer` request header name.
const PREFER: &str = "prefer";

/// The template id the readiness probe filters the template list on; no CDR
/// holds it, so the answer stays an empty list.
const PROBE_TEMPLATE: &str = "ferrobridge-readiness-probe";

/// What the caller wants back from a state-changing call.
///
/// ITS-REST 1.1.0 §Requests and responses/HTTP headers/Prefer defines the
/// three values and tells clients to send one explicitly: "Although the
/// current default behavior is equivalent to `Prefer=minimal`, this might
/// change in the near future to `Prefer=identifier`." The bridge therefore
/// never omits the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Prefer {
    /// No body: the answer is the status, the `ETag` and the `Location`.
    Minimal,
    /// Only the identifier of the affected resource.
    Identifier,
    /// The full resource representation.
    Representation,
}

impl Prefer {
    /// Returns the header value this preference travels as.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "return=minimal",
            Self::Identifier => "return=identifier",
            Self::Representation => "return=representation",
        }
    }
}

/// What a successful state-changing call returned, per the [`Prefer`] it was
/// asked with.
#[derive(Debug, Clone)]
pub enum Returned<T> {
    /// [`Prefer::Minimal`]: the service sent no representation.
    Minimal,
    /// [`Prefer::Identifier`]: the service sent the resource identifier.
    Identifier(Identifier),
    /// [`Prefer::Representation`]: the service sent the whole resource.
    Representation(Box<T>),
}

/// A documented answer of one operation, with the upstream answer it was read
/// from.
///
/// `outcome` is the generated outcome enum of the operation, whose refusal
/// variants carry the error body; `upstream` keeps the status, the headers and
/// the body the CDR sent, because a generated outcome carries only the
/// response headers the `OpenAPI` documents declare for it.
#[derive(Debug)]
pub struct Answered<O> {
    /// The generated outcome.
    pub outcome: O,
    /// The status and body the outcome was read from.
    pub upstream: Upstream,
}

/// A client for one openEHR CDR.
///
/// The client is cheap to clone: the HTTP engine and its connection pool are
/// shared, so a clone carries the same pool.
#[derive(Debug, Clone)]
pub struct CdrClient {
    /// The configured generated-client runtime.
    client: Client<ReqwestTransport>,
    /// How the runtime authenticates, which a scoped call repeats.
    auth: Option<Auth>,
    /// The correlation identifier to echo, when the caller set one.
    request_id: Option<RequestId>,
    /// Whether `[cdr] demographic` lets the client reach the Demographic API.
    demographic: bool,
    /// The onward lane a facade request reaches the CDR under its caller
    /// through, when one is configured.
    onward: Option<onward::CdrOnward>,
    /// The person the client calls the CDR as, when it carries an onward
    /// token.
    on_behalf: Option<onward::OnwardSubject>,
    /// The party the CDR authenticates the bridge's own credential as, when
    /// it presents one.
    principal: Option<Principal>,
    /// The TLS the engine was built with, held so the clearing it carries
    /// keeps the CDR cleared for revocation while the client lives.
    tls: Option<ferrohealth_smart::client::PresentedTls>,
    /// Today's calls, counted under the connection `cdr` when the operator
    /// API reads them.
    calls: Option<std::sync::Arc<crate::connections::calls::Calls>>,
}

/// The party the CDR authenticates the bridge's own credential as, which a
/// CDR that writes the committer itself names in every version.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Principal {
    /// An RFC 7617 Basic user.
    Basic {
        /// The user name.
        user: String,
        /// The issuer the CDR names its Basic users under, from
        /// `[cdr] committer_issuer`, when the deployment states one.
        issuer: Option<String>,
    },
    /// The client of the bridge's own client credentials grant.
    Client {
        /// The client id the grant authenticates as.
        client_id: String,
    },
}

impl CdrClient {
    /// Returns a client for the CDR `config` describes.
    ///
    /// # Errors
    /// Returns [`CdrError::Build`] when the HTTP engine refuses the
    /// configuration, [`CdrError::TokenClient`] when the token client cannot
    /// be built, and [`CdrError::Client`] when the base URL cannot carry a
    /// path.
    pub fn new(config: &CdrConfig) -> Result<Self, CdrError> {
        let mut builder = reqwest::Client::builder();
        if let Some(connect) = config.connect_timeout {
            builder = builder.connect_timeout(connect);
        }
        if let Some(tls) = &config.tls {
            builder = builder.tls_backend_preconfigured(rustls::ClientConfig::clone(tls.config()));
        }
        let transport = ReqwestTransport::with_builder_timeout(builder, config.timeout)
            .map_err(|source| CdrError::Build { source })?;
        let principal = config
            .credentials
            .as_ref()
            .map(|credentials| match credentials {
                CdrCredentials::Basic { user, .. } => Principal::Basic {
                    user: user.clone(),
                    issuer: config.committer_issuer.clone(),
                },
                CdrCredentials::OAuth(oauth) => Principal::Client {
                    client_id: oauth.client_id.clone(),
                },
            });
        let auth = match config.credentials.clone() {
            None => None,
            Some(CdrCredentials::Basic { user, password }) => {
                Some(Auth::Static(Credentials::basic(user, password)))
            }
            Some(CdrCredentials::OAuth(oauth)) => Some(Auth::OAuth(
                UpstreamToken::new(*oauth)
                    .map_err(|source| CdrError::TokenClient(TokenClientError::new(source)))?,
            )),
        };
        let client = Client::new(transport, config.base_url.clone())
            .map_err(|source| CdrError::client(source, None))?
            .with_retry(config.retry);
        Ok(Self {
            client: authenticated(client, auth.as_ref()),
            auth,
            request_id: None,
            demographic: config.demographic,
            onward: config.onward.clone(),
            on_behalf: None,
            principal,
            tls: config.tls.clone(),
            calls: None,
        })
    }

    /// Returns this client counting each call it sends in `calls`.
    #[must_use]
    pub fn with_calls(mut self, calls: std::sync::Arc<crate::connections::calls::Calls>) -> Self {
        self.calls = Some(calls);
        self
    }

    /// Returns this client with `request_id` echoed into `X-Request-Id`.
    #[must_use]
    pub fn with_request_id(&self, request_id: RequestId) -> Self {
        Self {
            client: self.client.clone(),
            auth: self.auth.clone(),
            request_id: Some(request_id),
            demographic: self.demographic,
            onward: self.onward.clone(),
            on_behalf: self.on_behalf.clone(),
            principal: self.principal.clone(),
            tls: self.tls.clone(),
            calls: self.calls.clone(),
        }
    }

    /// Returns this client calling the CDR under the caller behind `access`,
    /// whose bearer token `headers` carry.
    ///
    /// Without an onward lane, and for a machine under one, the client keeps
    /// the bridge's own credential. Every other caller reaches the CDR under
    /// the token the onward issuer exchanged its own for, and a refused
    /// exchange refuses the call: the bridge's credential is never sent in
    /// its place. A `401` on the exchanged token is never renewed with the
    /// bridge's.
    ///
    /// # Errors
    /// Returns [`OnwardRefusal`](crate::cdr::onward::OnwardRefusal) as
    /// [`CdrOnward::token`](crate::cdr::onward::CdrOnward::token) does.
    pub async fn for_caller(
        &self,
        access: &ferrohealth_smart::resource::Access,
        headers: &HeaderMap,
    ) -> Result<Self, onward::OnwardRefusal> {
        let Some(onward) = self.onward.as_ref() else {
            return Ok(self.clone());
        };
        let Some(exchanged) = onward.token(access, headers).await? else {
            return Ok(self.clone());
        };
        let auth = Some(Auth::Static(Credentials::bearer(exchanged.token)));
        Ok(Self {
            client: authenticated(self.client.clone(), auth.as_ref()),
            auth,
            request_id: self.request_id.clone(),
            demographic: self.demographic,
            onward: None,
            on_behalf: Some(exchanged.subject),
            principal: self.principal.clone(),
            tls: self.tls.clone(),
            calls: self.calls.clone(),
        })
    }

    /// Returns the person this client calls the CDR as, when it carries a
    /// token the caller's was exchanged for.
    #[must_use]
    pub const fn on_behalf(&self) -> Option<&onward::OnwardSubject> {
        self.on_behalf.as_ref()
    }

    /// Returns the party the CDR authenticates the bridge's own credential
    /// as, when the client presents one.
    #[must_use]
    pub const fn principal(&self) -> Option<&Principal> {
        self.principal.as_ref()
    }

    /// Returns the openEHR REST API root every call is resolved under.
    #[must_use]
    pub fn base_url(&self) -> &url::Url {
        self.client.base()
    }

    /// Returns the configured generated-client runtime.
    #[must_use]
    pub const fn runtime(&self) -> &Client<ReqwestTransport> {
        &self.client
    }

    /// Returns the retry budget the runtime was configured with.
    #[must_use]
    pub fn retry(&self) -> RetryPolicy {
        self.client.retry()
    }

    /// Returns a runtime for one call that adds `headers` to every attempt and
    /// keeps the last answer.
    fn scoped(
        &self,
        headers: HeaderMap,
        retry: RetryPolicy,
        parties: bool,
    ) -> Result<Client<Scoped<'_>>, CdrError> {
        self.scoped_at(self.client.base(), headers, retry, parties)
    }

    /// Returns a runtime for one call under `base` that adds `headers` to
    /// every attempt and keeps the last answer.
    fn scoped_at(
        &self,
        base: &url::Url,
        headers: HeaderMap,
        retry: RetryPolicy,
        parties: bool,
    ) -> Result<Client<Scoped<'_>>, CdrError> {
        let mut extra = headers;
        if let Some(request_id) = self.request_id.as_ref() {
            let value = HeaderValue::from_str(request_id.as_str()).map_err(|source| {
                CdrError::HeaderValue {
                    header: REQUEST_ID,
                    source,
                }
            })?;
            extra.insert(HeaderName::from_static(REQUEST_ID), value);
        }
        let renewal = match self.auth.as_ref() {
            Some(Auth::OAuth(token)) => Some(token.source().clone()),
            Some(Auth::Static(_)) | None => None,
        };
        let transport = Scoped::new(self.client.transport(), extra, renewal)
            .counting(self.calls.as_deref(), self.client.base());
        let transport = if parties {
            transport.reading_parties()
        } else {
            transport
        };
        let client = Client::new(transport, base.clone())
            .map_err(|source| CdrError::client(source, None))?
            .with_retry(retry);
        Ok(authenticated(client, self.auth.as_ref()))
    }

    /// Sends `request` once under `base`, a root the CDR serves outside
    /// ITS-REST, with the configured credentials, and returns the answer
    /// whatever its status.
    ///
    /// No specification governs a CDR's own extension routes: our own design.
    /// The call shares the engine, the credentials, the `X-Request-Id` echo
    /// and the one renewal of a refused token with every ITS-REST call, and is
    /// never retried, so the caller decides what each status means. A `GET`
    /// asks for a representation as every ITS-REST read does, so a refusal
    /// carries its details.
    ///
    /// # Errors
    /// Returns [`CdrError::Client`] when the request never reached the
    /// service, the configured timeout included, [`CdrError::Renewal`] when
    /// the service refused the token and no new one could be obtained, and
    /// [`CdrError::Unrecorded`] when no answer was kept.
    pub(crate) async fn extension(
        &self,
        base: &url::Url,
        request: openehr_its::rest::client::Request,
    ) -> Result<Upstream, CdrError> {
        let once = RetryPolicy {
            max_attempts: 1,
            ..self.client.retry()
        };
        let headers = if request.method() == http::Method::GET {
            representation()
        } else {
            HeaderMap::new()
        };
        let client = self.scoped_at(base, headers, once, false)?;
        let answered = client.forward(&request, false).await;
        let upstream = client.transport().answered();
        match answered {
            Err(source) => Err(refusal(&client, source, upstream)),
            Ok(answer) if answer.status() == StatusCode::UNAUTHORIZED => {
                match client.transport().renewal_refused() {
                    Some(source) => Err(CdrError::Renewal {
                        source,
                        upstream: upstream.map(Box::new),
                    }),
                    None => upstream.ok_or(CdrError::Unrecorded),
                }
            }
            Ok(_answer) => upstream.ok_or(CdrError::Unrecorded),
        }
    }

    /// Returns a runtime for one call under the configured retry budget.
    fn call(&self, headers: HeaderMap) -> Result<Client<Scoped<'_>>, CdrError> {
        self.scoped(headers, self.client.retry(), false)
    }

    /// Returns a runtime for one Demographic API call under the configured
    /// retry budget, reading every `2xx` body as a Release 1.1.0 `PARTY`.
    fn party_call(&self, headers: HeaderMap) -> Result<Client<Scoped<'_>>, CdrError> {
        self.scoped(headers, self.client.retry(), true)
    }

    /// Returns the status the service answers an authenticated probe with.
    ///
    /// The probe is the ADL 1.4 template list (ITS-REST 1.1.0 Definition API,
    /// `definition_template_adl1.4_list`), filtered on a template id no CDR
    /// holds, so the answer is an empty list. It is sent once, with the
    /// configured credentials and timeout, so a refused credential answers
    /// `401` or `403`. Every status is returned as it stands, and a caller
    /// reading reachability decides what each one means.
    ///
    /// # Errors
    /// Returns [`CdrError::Client`] when the request never reached the
    /// service, the configured timeout included, or the answer was not the
    /// documented template list, and [`CdrError::Renewal`] when the service
    /// refused the token and no new one could be obtained.
    pub async fn reachability(&self) -> Result<StatusCode, CdrError> {
        let once = RetryPolicy {
            max_attempts: 1,
            ..self.client.retry()
        };
        let client = self.scoped(HeaderMap::new(), once, false)?;
        let params = DefinitionTemplateAdl14ListParams {
            accept: None,
            template_id: Some(String::from(PROBE_TEMPLATE)),
            concept: None,
            version: None,
            offset: None,
            fetch: None,
        };
        let answered = DefinitionClient::new(&client)
            .definition_template_adl1_4_list(&params)
            .await;
        let status = match answered {
            Err(source @ ClientError::Unauthorized { .. })
                if client.transport().renewal_refused().is_some() =>
            {
                return Err(refusal(&client, source, client.transport().answered()));
            }
            Ok(DefinitionTemplateAdl14ListOutcome::Ok { .. }) => StatusCode::OK,
            Err(ClientError::Unauthorized { .. }) => StatusCode::UNAUTHORIZED,
            Err(ClientError::Forbidden { .. }) => StatusCode::FORBIDDEN,
            Err(
                ClientError::ServiceFailure { status, .. }
                | ClientError::UndocumentedStatus { status, .. },
            ) => status,
            Err(source) => return Err(CdrError::client(source, None)),
        };
        tracing::debug!(status = %status, "the openEHR service answered a probe");
        Ok(status)
    }
}

/// How a [`CdrClient`] authenticates to the CDR.
#[derive(Debug, Clone)]
enum Auth {
    /// One credential presented on every call.
    Static(Credentials),
    /// The token cache the client credentials grant fills.
    OAuth(UpstreamToken),
}

/// Returns `client` presenting what `auth` describes on every attempt.
fn authenticated<T: Transport>(client: Client<T>, auth: Option<&Auth>) -> Client<T> {
    match auth {
        None => client,
        Some(Auth::Static(credentials)) => client.with_credentials(credentials.clone()),
        Some(Auth::OAuth(token)) => client.with_credentials_provider(token.clone()),
    }
}

/// A point in time a version is read at, in the extended ISO 8601 form.
///
/// The value travels as the `version_at_time` query parameter
/// (`ehr-codegen.openapi.yaml`, `components.parameters.version_at_time`); the
/// service interprets it, and the bridge only carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionAtTime(String);

impl VersionAtTime {
    /// Returns the instant `text` names.
    ///
    /// # Errors
    /// Returns [`IdError`] when `text` is empty or carries a control
    /// character.
    pub fn new(text: &str) -> Result<Self, IdError> {
        if text.is_empty() {
            return Err(IdError::Empty {
                kind: "version_at_time",
            });
        }
        if let Some(character) = text.chars().find(|c| c.is_control()) {
            return Err(IdError::ForbiddenCharacter {
                kind: "version_at_time",
                character,
            });
        }
        Ok(Self(text.to_owned()))
    }

    /// Returns the instant as it travels on the wire.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Returns the extra headers of a read.
///
/// A read asks for a representation, because ITS-REST 1.1.0 §Requests and
/// responses/HTTP status codes makes error details conditional on it:
/// "services MAY return additional error details if the `Prefer:
/// return=representation` header is present in the request".
fn representation() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static(PREFER),
        HeaderValue::from_static(Prefer::Representation.as_str()),
    );
    headers
}

/// Returns the generated answer of `client` with the upstream answer it kept.
fn answered_by<O>(
    client: &Client<Scoped<'_>>,
    answered: Result<O, ClientError>,
) -> Result<Answered<O>, CdrError> {
    let upstream = client.transport().answered();
    match answered {
        Ok(outcome) => upstream
            .map(|upstream| Answered { outcome, upstream })
            .ok_or(CdrError::Unrecorded),
        Err(source) => Err(refusal(client, source, upstream)),
    }
}

/// Returns the error a refusal of the generated client becomes: the renewal
/// failure when the `401` stood because no new token could be obtained, the
/// refusal itself otherwise.
fn refusal(
    client: &Client<Scoped<'_>>,
    source: ClientError,
    upstream: Option<Upstream>,
) -> CdrError {
    match (&source, client.transport().renewal_refused()) {
        (ClientError::Unauthorized { .. }, Some(renewal)) => CdrError::Renewal {
            source: renewal,
            upstream: upstream.map(Box::new),
        },
        _ => CdrError::client(source, upstream),
    }
}

/// Returns the `If-Match` field value for `version_id`.
///
/// "The format is always an `version_uid` identifier enclosed by double
/// quotes" (`ehr-codegen.openapi.yaml`, `components.parameters.If-Match`), so
/// the weakness indicator an `ETag` carries never travels back.
#[must_use]
pub fn if_match_value(version_id: &ObjectVersionId) -> String {
    format!("\"{}\"", version_id.value())
}

/// Returns the version identifier the `ETag` of a `status` answer of
/// `operation` names.
///
/// # Errors
/// Returns [`CdrError::MissingHeader`] when the answer carries no `ETag`, and
/// [`CdrError::MalformedHeader`] when it names no `OBJECT_VERSION_ID`.
pub fn version_from_etag(
    operation: &'static str,
    status: StatusCode,
    etag: Option<&str>,
) -> Result<ObjectVersionId, CdrError> {
    let etag = etag.ok_or(CdrError::MissingHeader {
        operation,
        status,
        header: "ETag",
    })?;
    ids::version_from_etag(etag).map_err(|source| CdrError::MalformedHeader {
        operation,
        header: "ETag",
        source: Box::new(source),
    })
}

/// Returns the version identifier the `ETag` of an answer of `operation`
/// names, when it sent one.
///
/// The `412` and `409` answers SHOULD carry the latest `version_uid` in the
/// `ETag` (ITS-REST 1.1.0 §Requests and responses/HTTP headers/If-Match and
/// accidental overwrites), so an absent header is a legal answer and stays an
/// absent value.
///
/// # Errors
/// Returns [`CdrError::MalformedHeader`] when the `ETag` names no
/// `OBJECT_VERSION_ID`.
pub fn optional_version_from_etag(
    operation: &'static str,
    etag: Option<&str>,
) -> Result<Option<ObjectVersionId>, CdrError> {
    etag.map(|etag| {
        ids::version_from_etag(etag).map_err(|source| CdrError::MalformedHeader {
            operation,
            header: "ETag",
            source: Box::new(source),
        })
    })
    .transpose()
}

/// Returns the `ehr_id` the `ETag` of a `201` or `204` of `ehr_create` names.
///
/// "The `ETag` (i.e. entity tag) response header is the `ehr_id` identifier,
/// enclosed by double quotes" (`ehr-codegen.openapi.yaml`,
/// `components.headers.ETag_EHR`).
///
/// # Errors
/// Returns [`CdrError::MissingHeader`] when the answer carries no `ETag`, and
/// [`CdrError::MalformedHeader`] when it names no `ehr_id`.
pub fn ehr_id_from_etag(status: StatusCode, etag: Option<&str>) -> Result<EhrId, CdrError> {
    let etag = etag.ok_or(CdrError::MissingHeader {
        operation: "ehr_create",
        status,
        header: "ETag",
    })?;
    EhrId::new(&ids::entity_tag(etag)).map_err(|source| CdrError::MalformedHeader {
        operation: "ehr_create",
        header: "ETag",
        source: Box::new(source),
    })
}

/// Returns the `contribution_uid` the `ETag` of a `status` answer of
/// `operation` names.
///
/// # Errors
/// Returns [`CdrError::MissingHeader`] when the answer carries no `ETag`, and
/// [`CdrError::MalformedHeader`] when it names no contribution.
pub fn contribution_uid_from_etag(
    operation: &'static str,
    status: StatusCode,
    etag: Option<&str>,
) -> Result<ContributionUid, CdrError> {
    let etag = etag.ok_or(CdrError::MissingHeader {
        operation,
        status,
        header: "ETag",
    })?;
    ContributionUid::new(&ids::entity_tag(etag)).map_err(|source| CdrError::MalformedHeader {
        operation,
        header: "ETag",
        source: Box::new(source),
    })
}

/// Returns what a `2xx` body carries, per the `Prefer` it was asked with.
///
/// ITS-REST 1.1.0 pairs each preference with a body: no body for
/// `return=minimal`, the `Identifier` schema for `return=identifier`, and the
/// resource itself for `return=representation`. The generated client reads
/// such a body as `oneOf` the resource and `Identifier` ([`Representation`]),
/// so a body that is neither is its refusal and never reaches this function.
/// An absent body answers [`Returned::Minimal`] whatever was asked, because
/// the answer's status and headers already name what the service stored.
#[must_use]
pub fn returned<T>(body: Option<Representation<T>>, prefer: Prefer) -> Returned<T> {
    // NOTE: RFC 7240 §2 lets a server ignore a preference it cannot honour, so
    // the body is taken in the form the server chose, and none is minimal.
    match (body, prefer) {
        (None, _) | (Some(_), Prefer::Minimal) => Returned::Minimal,
        (Some(Representation::Full(full)), _) => Returned::Representation(Box::new(full)),
        (Some(Representation::Identifier(identifier)), _) => Returned::Identifier(identifier),
    }
}

#[cfg(test)]
mod tests {
    use super::{Prefer, VersionAtTime, if_match_value};
    use crate::cdr::ids::version_from_etag;

    #[test]
    fn each_preference_renders_its_rfc_7240_value() {
        assert_eq!("return=minimal", Prefer::Minimal.as_str());
        assert_eq!("return=identifier", Prefer::Identifier.as_str());
        assert_eq!("return=representation", Prefer::Representation.as_str());
    }

    #[test]
    fn an_if_match_value_is_the_bare_quoted_version_id() {
        let version_id = version_from_etag("W/\"8849182c-82ad-4088-a07f-48ead4180515::system::1\"")
            .expect("a well-formed version id");
        assert_eq!(
            "\"8849182c-82ad-4088-a07f-48ead4180515::system::1\"",
            if_match_value(&version_id)
        );
    }

    #[test]
    fn a_version_at_time_refuses_a_control_character() {
        assert!(VersionAtTime::new("2015-01-20T19:30:22\u{7}").is_err());
        assert!(VersionAtTime::new("").is_err());
    }
}
