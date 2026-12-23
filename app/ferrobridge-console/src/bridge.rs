// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one client of the FerroBRIDGE server.
//!
//! Every call carries the operator's own access token and an `X-Request-Id`
//! the console mints, and every failure is a typed [`BridgeError`] that keeps
//! the status and the RFC 9457 problem type, never a body.
//!
//! A path is built from fixed segments and ids a handler checked before,
//! never from text a person typed: a search posts its fields in a body.
//! No specification governs the client: our own design.

use std::fmt;
use std::time::Duration;

use ferrobridge_operator_api::problem::BASE;
use ferrohealth_config::tls::TlsVersion;
use ferrohealth_health::document::Readiness;
use ferrohealth_secret::secret::Secret;
use fhir_types::codec::{DecodeError, Json as _, Path, Value};
use fhir_types::r4::capability_statement::CapabilityStatement;
use http::{Method, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;

use crate::config::BridgeSettings;
use crate::config::error::Error;
use crate::views::overview::OpenFailures;

/// The header that carries the request id to the server.
pub const REQUEST_ID: &str = "x-request-id";

/// The header an operator's write names its reason in, which the bridge
/// records in its audit trail.
pub const REASON: &str = "ferrobridge-reason";

/// The FHIR JSON media type (FHIR R4 `http.html#mime-type`).
const FHIR_JSON: &str = "application/fhir+json";

/// The operator's access token, as the session holds it; never rendered.
#[derive(Clone)]
pub struct AccessToken(Secret);

impl AccessToken {
    /// The token `secret`.
    #[must_use]
    pub const fn new(secret: Secret) -> Self {
        Self(secret)
    }
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken(..)")
    }
}

/// Why a call to the server did not give its document.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BridgeError {
    /// The server answered with a refusal: its status and, when it sent an
    /// RFC 9457 problem, the problem's `type`.
    #[error("the FerroBRIDGE server refused the call with {status}")]
    Refused {
        /// The status.
        status: StatusCode,
        /// The problem's `type`, when the body was a problem document.
        problem: Option<String>,
    },
    /// The server could not be reached, or did not answer in time.
    #[error("the FerroBRIDGE server could not be reached")]
    Unreachable {
        /// Whether the call ran out of time.
        timeout: bool,
        /// The transport's refusal.
        #[source]
        source: reqwest::Error,
    },
    /// The server answered with a document the console cannot read.
    #[error("the FerroBRIDGE server answered with a document the console cannot read")]
    Decode(#[source] reqwest::Error),
    /// The server answered `/fhir/metadata` with a body that is no JSON.
    #[error("the FHIR facade answered its metadata with a body that is no JSON")]
    Metadata(#[source] serde_json::Error),
    /// The server answered `/fhir/metadata` with JSON that is no FHIR R4
    /// `CapabilityStatement`.
    #[error("the FHIR facade answered its metadata with no FHIR R4 CapabilityStatement")]
    Statement(#[source] DecodeError),
    /// The server answered `/fhir/metadata` with JSON that is no object.
    #[error("the FHIR facade answered its metadata with JSON that is no object")]
    NotAnObject,
}

impl BridgeError {
    /// The slug of the bridge's problem type this refusal carries, `None` for
    /// any other error or type.
    #[must_use]
    pub fn slug(&self) -> Option<&str> {
        let Self::Refused { problem, .. } = self else {
            return None;
        };
        problem.as_deref()?.strip_prefix(BASE)
    }

    /// The status the console answers the browser with for this failure:
    /// the server's own refusal status for a 4xx, and `503` for a server
    /// that failed, could not be reached or sent what cannot be read.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        match self {
            Self::Refused { status, .. } if status.is_client_error() => *status,
            Self::Refused { .. }
            | Self::Unreachable { .. }
            | Self::Decode(_)
            | Self::Metadata(_)
            | Self::Statement(_)
            | Self::NotAnObject => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

/// The RFC 9457 fields the console reads from a refusal.
#[derive(Debug, serde::Deserialize)]
struct ProblemType {
    #[serde(rename = "type")]
    kind: Option<String>,
}

/// A call that sends a file or names its precondition and reason in
/// headers, such as a save of a mapping file or an import of a set.
#[derive(Debug)]
pub struct Upload<'a> {
    /// The method.
    pub method: Method,
    /// The path under the server's root.
    pub segments: &'a [&'a str],
    /// The query.
    pub query: &'a [(&'a str, String)],
    /// The headers beside the token and the request id, by lowercase name.
    pub headers: &'a [(&'static str, String)],
    /// The body with its media type; none sends no body.
    pub body: Option<(&'static str, Vec<u8>)>,
}

/// What the server answered an [`Upload`]: its status, the `ETag` it
/// named without its quotes, and its document.
#[derive(Debug)]
pub struct Answered<T> {
    /// The status.
    pub status: StatusCode,
    /// The `ETag`, unquoted.
    pub etag: Option<String>,
    /// The document.
    pub document: T,
}

/// The client of the FerroBRIDGE server.
#[derive(Debug, Clone)]
pub struct Bridge {
    base: Url,
    http: reqwest::Client,
}

impl Bridge {
    /// The client of the server `settings` names.
    ///
    /// # Errors
    /// Returns [`Error::Client`] when the HTTP client cannot be built.
    pub fn new(settings: &BridgeSettings) -> Result<Self, Error> {
        let http = builder(settings).build().map_err(Error::Client)?;
        Ok(Self {
            base: settings.base.clone(),
            http,
        })
    }

    /// Reads the document at `segments` under the server's root.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of the call.
    pub async fn read<T: DeserializeOwned>(
        &self,
        token: &AccessToken,
        segments: &[&str],
        query: &[(&str, String)],
    ) -> Result<T, BridgeError> {
        let mut url = self.url(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Self::answer(token, self.http.get(url), &[]).await
    }

    /// Sends `body` with `method` to `segments` and reads the answer.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of the call.
    pub async fn send<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        token: &AccessToken,
        segments: &[&str],
        body: &B,
    ) -> Result<T, BridgeError> {
        let request = self.http.request(method, self.url(segments)).json(body);
        Self::answer(token, request, &[]).await
    }

    /// Sends `body` with `method` to `segments`, for a call the server
    /// answers with no document, such as `204`.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of the call.
    pub async fn send_empty<B: Serialize + Sync>(
        &self,
        method: Method,
        token: &AccessToken,
        segments: &[&str],
        body: &B,
    ) -> Result<(), BridgeError> {
        let request = self.http.request(method, self.url(segments)).json(body);
        Self::call(token, request, &[]).await.map(drop)
    }

    /// Posts an operator's decision to `segments` with why in the
    /// `ferrobridge-reason` header, for a call the server answers with no
    /// document, such as a parked event's retry.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of the call.
    pub async fn decide(
        &self,
        token: &AccessToken,
        segments: &[&str],
        reason: &str,
    ) -> Result<(), BridgeError> {
        let request = self.http.post(self.url(segments)).header(REASON, reason);
        Self::call(token, request, &[]).await.map(drop)
    }

    /// Reads the file at `segments` as the bytes the server sent, such as a
    /// mapping file of `GET /operator/mappings/{path}`.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of the call.
    pub async fn read_bytes(
        &self,
        token: &AccessToken,
        segments: &[&str],
        query: &[(&str, String)],
    ) -> Result<Vec<u8>, BridgeError> {
        let mut url = self.url(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let response = Self::call(token, self.http.get(url), &[]).await?;
        response
            .bytes()
            .await
            .map(|bytes| bytes.to_vec())
            .map_err(BridgeError::Decode)
    }

    /// Sends `upload` and reads the answer as `T`, on a success or on a
    /// status of `document`, with the `ETag` the server named.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of the call.
    pub async fn upload<T: DeserializeOwned>(
        &self,
        token: &AccessToken,
        upload: Upload<'_>,
        document: &[StatusCode],
    ) -> Result<Answered<T>, BridgeError> {
        let (status, etag, response) = self.sent(token, upload, document).await?;
        let document = response.json::<T>().await.map_err(BridgeError::Decode)?;
        Ok(Answered {
            status,
            etag,
            document,
        })
    }

    /// Sends `upload` as [`Bridge::upload`] does and keeps the answer as the
    /// bytes the server sent, such as the output of a mapping a test runs.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of the call.
    pub async fn upload_bytes(
        &self,
        token: &AccessToken,
        upload: Upload<'_>,
        document: &[StatusCode],
    ) -> Result<Answered<Vec<u8>>, BridgeError> {
        let (status, etag, response) = self.sent(token, upload, document).await?;
        let document = response
            .bytes()
            .await
            .map_err(BridgeError::Decode)?
            .to_vec();
        Ok(Answered {
            status,
            etag,
            document,
        })
    }

    /// Sends `upload` and hands back the answer's status, its `ETag`
    /// unquoted, and the answer to read.
    async fn sent(
        &self,
        token: &AccessToken,
        upload: Upload<'_>,
        document: &[StatusCode],
    ) -> Result<(StatusCode, Option<String>, reqwest::Response), BridgeError> {
        let mut url = self.url(upload.segments);
        if !upload.query.is_empty() {
            url.query_pairs_mut().extend_pairs(upload.query);
        }
        let mut request = self.http.request(upload.method, url);
        for (name, value) in upload.headers {
            request = request.header(*name, value.as_str());
        }
        if let Some((media_type, body)) = upload.body {
            request = request
                .header(http::header::CONTENT_TYPE, media_type)
                .body(body);
        }
        let response = Self::call(token, request, document).await?;
        let status = response.status();
        let etag = response
            .headers()
            .get(http::header::ETAG)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.trim_matches('"').to_owned());
        Ok((status, etag, response))
    }

    /// Reads the bridge's readiness with each indicator's detail, which it
    /// answers with `200` while ready and `503` while not.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of the call.
    pub async fn readiness(&self, token: &AccessToken) -> Result<Readiness, BridgeError> {
        let request = self.http.get(self.url(&["operator", "readiness"]));
        Self::answer(token, request, &[StatusCode::SERVICE_UNAVAILABLE]).await
    }

    /// Reads the document at `segments` as [`Bridge::read`] does, `None` for
    /// a part the bridge does not run, which it answers `404`.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of any other refusal.
    pub async fn read_kept<T: DeserializeOwned>(
        &self,
        token: &AccessToken,
        segments: &[&str],
        query: &[(&str, String)],
    ) -> Result<Option<T>, BridgeError> {
        match self.read::<T>(token, segments, query).await {
            Ok(document) => Ok(Some(document)),
            Err(BridgeError::Refused { status, .. }) if status == StatusCode::NOT_FOUND => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Reads the FHIR facade's `CapabilityStatement`, the capabilities
    /// interaction of the FHIR R4 REST API (`http.html#capabilities`),
    /// `None` on a bridge that mounts no facade, which answers `404`.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of any other refusal, and
    /// [`BridgeError::Metadata`], [`BridgeError::NotAnObject`] or
    /// [`BridgeError::Statement`] for a body that is no R4
    /// `CapabilityStatement`.
    pub async fn capability_statement(
        &self,
        token: &AccessToken,
    ) -> Result<Option<CapabilityStatement>, BridgeError> {
        let request = self
            .http
            .get(self.url(&["fhir", "metadata"]))
            .header(http::header::ACCEPT, FHIR_JSON);
        let body = match Self::call(token, request, &[]).await {
            Ok(response) => response.bytes().await.map_err(BridgeError::Decode)?,
            Err(BridgeError::Refused { status, .. }) if status == StatusCode::NOT_FOUND => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let json = serde_json::from_slice(&body).map_err(BridgeError::Metadata)?;
        let Value::Object(object) = Value::from_serde_json(json) else {
            return Err(BridgeError::NotAnObject);
        };
        CapabilityStatement::from_json(&object, &mut Path::root("CapabilityStatement"))
            .map(Some)
            .map_err(BridgeError::Statement)
    }

    /// Reads how many failures the bridge's queue holds open and when the
    /// newest of them was last seen; `None` for a bridge that keeps no
    /// failures queue.
    ///
    /// # Errors
    /// Returns the [`BridgeError`] of any other refusal.
    pub async fn open_failures(
        &self,
        token: &AccessToken,
    ) -> Result<Option<OpenFailures>, BridgeError> {
        let page = self
            .read_kept::<ferrobridge_operator_api::failures::Page>(
                token,
                &["operator", "failures"],
                &[("limit", String::from("1"))],
            )
            .await?;
        Ok(page.map(|page| OpenFailures {
            open: page.counts.open,
            newest: page
                .failures
                .into_iter()
                .next()
                .map(|failure| failure.last_seen),
        }))
    }

    /// The address of `segments` under the server's root.
    fn url(&self, segments: &[&str]) -> Url {
        let mut url = self.base.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(segments);
        }
        url
    }

    /// Sends `request` as [`Bridge::call`] does and reads the answer as `T`.
    async fn answer<T: DeserializeOwned>(
        token: &AccessToken,
        request: reqwest::RequestBuilder,
        document: &[StatusCode],
    ) -> Result<T, BridgeError> {
        Self::call(token, request, document)
            .await?
            .json::<T>()
            .await
            .map_err(BridgeError::Decode)
    }

    /// Sends `request` with the operator's token and a fresh request id, and
    /// hands back the answer on a success or on a status of `document`, or
    /// the refusal it is.
    #[expect(
        clippy::disallowed_methods,
        reason = "a request id is no key: random v4 needs no index locality"
    )]
    async fn call(
        token: &AccessToken,
        request: reqwest::RequestBuilder,
        document: &[StatusCode],
    ) -> Result<reqwest::Response, BridgeError> {
        let response = request
            .bearer_auth(token.0.expose())
            .header(REQUEST_ID, uuid::Uuid::new_v4().to_string())
            .send()
            .await
            .map_err(|source| BridgeError::Unreachable {
                timeout: source.is_timeout(),
                source,
            })?;
        let status = response.status();
        if status.is_success() || document.contains(&status) {
            return Ok(response);
        }
        // NOTE: RFC 9457 §3.1.1: only the problem's type is kept, never its detail or
        // the body, which may quote what the request named.
        let problem = response
            .json::<ProblemType>()
            .await
            .ok()
            .and_then(|problem| problem.kind);
        Err(BridgeError::Refused { status, problem })
    }
}

/// The client builder of `settings`: its timeouts, no redirect, and its
/// TLS floor; every client is built over the process default provider.
fn builder(settings: &BridgeSettings) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .timeout(settings.timeout)
        .connect_timeout(settings.timeout.min(Duration::from_secs(5)))
        .redirect(reqwest::redirect::Policy::none())
        .min_tls_version(match settings.min_version {
            TlsVersion::Tls12 => reqwest::tls::Version::TLS_1_2,
            TlsVersion::Tls13 => reqwest::tls::Version::TLS_1_3,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_refusal_keeps_its_status_and_a_failing_server_is_unavailable() {
        let refused = BridgeError::Refused {
            status: StatusCode::FORBIDDEN,
            problem: None,
        };
        assert_eq!(StatusCode::FORBIDDEN, refused.status());
        let failed = BridgeError::Refused {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            problem: None,
        };
        assert_eq!(StatusCode::SERVICE_UNAVAILABLE, failed.status());
    }

    #[test]
    fn a_token_is_never_rendered() {
        let token = AccessToken::new(Secret::new("synthetic-access"));
        assert_eq!("AccessToken(..)", format!("{token:?}"));
    }
}

#[cfg(test)]
mod key_exchange {
    use std::time::Duration;
    use url::Url;

    use ferrobridge_testkit::mllp_tls::{Keys, Pki};
    use ferrobridge_testkit::post_quantum::{FAMILY_OFFER, Peer, Preamble, handshake_once};
    use ferrohealth_config::tls::TlsVersion;
    use rustls::{NamedGroup, ProtocolVersion};

    use super::builder;
    use crate::config::BridgeSettings;

    // NOTE: RFC 10024 and RFC 8446 §4.2.1; over the provider the console's boot installs, a
    // call prefers X25519MLKEM768 and offers TLS 1.3 alone until `min_version` lowers it.
    #[tokio::test]
    async fn a_call_prefers_x25519mlkem768_and_speaks_tls_1_2_only_where_min_version_lowers_it() {
        crate::console::install_tls_provider();
        let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
        let ca = reqwest::Certificate::from_pem(pki.ca().as_bytes()).expect("the CA reads");
        for (min_version, peer, expected) in [
            (
                TlsVersion::Tls13,
                Peer::Hybrid,
                Some((ProtocolVersion::TLSv1_3, NamedGroup::X25519MLKEM768)),
            ),
            (
                TlsVersion::Tls13,
                Peer::Classical,
                Some((ProtocolVersion::TLSv1_3, NamedGroup::secp384r1)),
            ),
            (TlsVersion::Tls13, Peer::Tls12, None),
            (
                TlsVersion::Tls12,
                Peer::Tls12,
                Some((ProtocolVersion::TLSv1_2, NamedGroup::secp384r1)),
            ),
        ] {
            let (address, served) = handshake_once(&pki, peer, Preamble::None)
                .await
                .expect("the stand-in starts");
            let base: Url = format!("https://localhost:{}/", address.port())
                .parse()
                .expect("a legal URL");
            let client = builder(&BridgeSettings {
                base: base.clone(),
                timeout: Duration::from_secs(5),
                min_version,
            })
            .tls_certs_only([ca.clone()])
            .build()
            .expect("the client builds");
            let called = client.get(base.as_str()).send().await;
            assert!(called.is_err(), "the stand-in answers no request");
            let handshake = served
                .await
                .expect("the stand-in task ends")
                .expect("a client connects");
            assert_eq!(
                FAMILY_OFFER.to_vec(),
                handshake.offered,
                "{min_version:?} against {peer:?}"
            );
            assert_eq!(
                expected, handshake.negotiated,
                "{min_version:?} against {peer:?}"
            );
        }
    }
}
