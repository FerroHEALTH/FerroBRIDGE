// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The indicators readiness runs: one per configured upstream.
//!
//! Each probe calls its upstream with the configured credentials. A refused
//! credential (`401` or `403`) counts as down, because every real call would
//! be refused the same way; a `5xx` and a failure to connect count as down;
//! any other status means the service answered. No specification governs the
//! probe: our own design.

use http::StatusCode;

use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};

/// The openEHR CDR probe.
#[derive(Debug, Clone)]
pub struct Cdr {
    /// The client the probe calls through, with its configured credentials.
    client: crate::cdr::CdrClient,
}

impl Cdr {
    /// Returns a probe over `client`.
    #[must_use]
    pub const fn new(client: crate::cdr::CdrClient) -> Self {
        Self { client }
    }
}

impl HealthIndicator for Cdr {
    fn name(&self) -> &'static str {
        "cdr"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move { classify(self.client.reachability().await.map_err(reason)) })
    }
}

/// The FHIR terminology server probe.
#[derive(Debug, Clone)]
pub struct Terminology {
    /// The client the probe calls through, with its configured credentials.
    client: ferrobridge_term::client::Client,
}

impl Terminology {
    /// Returns a probe over `client`.
    #[must_use]
    pub const fn new(client: ferrobridge_term::client::Client) -> Self {
        Self { client }
    }
}

impl HealthIndicator for Terminology {
    fn name(&self) -> &'static str {
        "terminology"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move { classify(self.client.reachability().await.map_err(reason)) })
    }
}

/// The OMOP CDM database probe.
///
/// `serve` runs no ETL, so it holds no CDM connection of its own; the probe
/// keeps one lazy connection, opened on the first check over the TLS the
/// `[cdm]` section settles, and asks `SELECT 1` on it. A refused connection
/// and a failed query both count as down, so an operator sees an unreachable
/// CDM before the next `etl run` fails.
#[derive(Debug, Clone)]
pub struct Cdm {
    /// The lazy pool of one connection the probe asks through.
    pool: sqlx::PgPool,
}

impl Cdm {
    /// Returns a probe of the database `connection` reaches.
    ///
    /// Nothing is opened until the first check.
    ///
    /// # Errors
    ///
    /// Returns the [`omop_cdm::connection::ConnectionError`] of
    /// `CdmConnection::pool_options`, when the pool's TLS relay cannot be
    /// started.
    pub fn new(
        connection: &omop_cdm::connection::CdmConnection,
    ) -> Result<Self, omop_cdm::connection::ConnectionError> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .min_connections(0)
            .acquire_timeout(ferrohealth_health::registry::CHECK_TIMEOUT)
            .connect_lazy_with(connection.pool_options()?);
        Ok(Self { pool })
    }
}

impl HealthIndicator for Cdm {
    fn name(&self) -> &'static str {
        "cdm"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            match sqlx::query("SELECT 1").execute(&self.pool).await {
                Ok(_answered) => Outcome::up(),
                Err(error) => Outcome::down(reason(error)),
            }
        })
    }
}

/// The state store probe: `SELECT 1` through the store's pool, so a store
/// that cannot answer takes the replica out of service before a request
/// that needs it fails.
#[derive(Debug, Clone)]
pub struct State {
    /// The store the probe asks through.
    store: crate::store::Store,
}

impl State {
    /// Returns a probe over `store`.
    #[must_use]
    pub const fn new(store: crate::store::Store) -> Self {
        Self { store }
    }
}

impl HealthIndicator for State {
    fn name(&self) -> &'static str {
        "state"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            match self.store.ping().await {
                Ok(()) => Outcome::up(),
                Err(error) => Outcome::down(reason(error)),
            }
        })
    }
}

/// The identity-map probe.
///
/// The facade resolves every request through the identity store, so a store
/// that cannot be read is a facade that cannot answer
/// (no specification governs this: our own design).
#[derive(Debug, Clone)]
pub struct IdentityStore {
    /// The store the probe reads.
    store: std::sync::Arc<dyn crate::identity::store::Store>,
}

impl IdentityStore {
    /// Returns a probe over `store`.
    #[must_use]
    pub const fn new(store: std::sync::Arc<dyn crate::identity::store::Store>) -> Self {
        Self { store }
    }
}

impl HealthIndicator for IdentityStore {
    fn name(&self) -> &'static str {
        "identity-store"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            // NOTE: no specification governs a health probe: our own design,
            // and the read asks a key the map never holds, so the probe reads
            // the store without touching a recorded identity.
            let probe = crate::identity::ExternalResourceId::new("ferrobridge-readiness");
            match probe {
                Err(error) => Outcome::down(reason(error)),
                Ok(key) => match self.store.internal_of("OperationOutcome", &key).await {
                    Ok(_answered) => Outcome::up(),
                    Err(error) => Outcome::down(reason(error)),
                },
            }
        })
    }
}

/// The probe of an identity source that offers no patient search, as the configuration says.
///
/// It is always degraded: messages are taken, and nobody looks whether their patient is the one who
/// has the number.
#[derive(Debug, Clone, Copy)]
pub struct PatientsUncompared;

impl HealthIndicator for PatientsUncompared {
    fn name(&self) -> &'static str {
        "patient-index"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async {
            Outcome::degraded(
                "the patient index does not say who has a number (ITI-78), so no patient is compared with it",
            )
        })
    }
}

/// The HL7 v2 listener probe.
///
/// The face answers only while its MLLP listener accepts, so readiness
/// reports it down from the stop signal on, and when an `accept` failed.
#[derive(Debug, Clone)]
pub struct Hl7v2Listener {
    /// Whether the listener accepts.
    listening: crate::hl7v2::Listening,
    /// The indicator's name.
    name: &'static str,
}

impl Hl7v2Listener {
    /// Returns a probe over `listening`, the TLS listener's.
    #[must_use]
    pub const fn new(listening: crate::hl7v2::Listening) -> Self {
        Self {
            listening,
            name: "hl7v2-listener",
        }
    }

    /// Returns a probe over `listening`, the plain listener's.
    #[must_use]
    pub const fn plain(listening: crate::hl7v2::Listening) -> Self {
        Self {
            listening,
            name: "hl7v2-plain-listener",
        }
    }
}

impl HealthIndicator for Hl7v2Listener {
    fn name(&self) -> &'static str {
        self.name
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            if self.listening.is_up() {
                Outcome::up()
            } else {
                Outcome::down("the MLLP listener is not accepting connections")
            }
        })
    }
}

/// Returns `error` and every cause behind it as one line.
///
/// The readiness body states why an upstream is down, so the whole chain is
/// rendered (RFC 0201, `Error::source`); the typed error itself stays in the
/// client and never becomes a string on any other path.
pub(crate) fn reason(error: impl std::error::Error) -> String {
    let mut line = error.to_string();
    let mut cause = std::error::Error::source(&error);
    while let Some(source) = cause {
        line.push_str(": ");
        line.push_str(&source.to_string());
        cause = source.source();
    }
    line
}

/// Returns the indicator state a probe outcome means.
fn classify(outcome: Result<StatusCode, String>) -> Outcome {
    match outcome {
        Err(detail) => Outcome::down(detail),
        Ok(status) if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN => {
            Outcome::down(format!(
                "the upstream refused the configured credentials with {status}"
            ))
        }
        Ok(status) if status.is_server_error() => {
            Outcome::down(format!("the upstream answered {status}"))
        }
        Ok(_) => Outcome::up(),
    }
}

#[cfg(test)]
mod tests {
    use super::classify;
    use ferrohealth_health::document::State;
    use http::StatusCode;

    #[test]
    fn a_2xx_and_a_4xx_are_up_and_a_5xx_is_down() {
        for reachable in [
            StatusCode::OK,
            StatusCode::BAD_REQUEST,
            StatusCode::NOT_FOUND,
        ] {
            assert_eq!(State::Up, classify(Ok(reachable)).state(), "{reachable}");
        }
        for unreachable in [
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            assert_eq!(
                State::Down,
                classify(Ok(unreachable)).state(),
                "{unreachable}"
            );
        }
    }

    #[test]
    fn a_refused_credential_is_down_and_names_the_status() {
        for refused in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
            let outcome = classify(Ok(refused));
            assert_eq!(State::Down, outcome.state(), "{refused}");
            assert!(
                outcome
                    .detail()
                    .is_some_and(|detail| detail.contains(refused.as_str())),
                "the detail names {refused}: {:?}",
                outcome.detail()
            );
        }
    }

    #[test]
    fn a_call_that_never_reached_the_upstream_is_down_and_keeps_its_reason() {
        let outcome = classify(Err(String::from("the request could not be sent")));
        assert_eq!(State::Down, outcome.state());
        assert_eq!(Some("the request could not be sent"), outcome.detail());
    }
}
