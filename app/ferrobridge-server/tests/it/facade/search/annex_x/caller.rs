// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who sends an update: nobody the facade knows, a professional who signed in,
//! or a machine. Which of them it is never becomes a word of the resource.

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use jsonwebtoken::Algorithm;

use crate::facade::Harness;
use crate::facade::auth::CLIENT;
use crate::facade::auth::Issuer;
use crate::facade::auth::authority;
use crate::facade::auth::bearing;
use crate::facade::auth::ec_key;
use crate::facade::auth::mint;
use crate::facade::auth::secured;
use crate::facade::call;

/// The `fhirUser` of the professional.
const CLERK: &str = "Practitioner/pr-1";

/// Who sends a request.
#[derive(Debug, Clone, Copy)]
pub(super) enum Caller {
    /// Nobody: the surface is open.
    Open,
    /// A professional who signed in.
    Clerk,
    /// A machine with a token of its own.
    Machine,
}

impl Caller {
    /// Returns the name a composition gives the caller as its author, `None` on
    /// an open surface.
    pub(super) const fn name(self) -> Option<&'static str> {
        match self {
            Self::Open => None,
            Self::Clerk => Some(CLERK),
            Self::Machine => Some(CLIENT),
        }
    }

    /// Sends `request`, which is about resources of the type `kind`, as this
    /// caller.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(super) async fn send(
        self,
        harness: &Harness,
        kind: &str,
        request: Request<Body>,
    ) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
        let key = ec_key("k1", Algorithm::ES256);
        let issuer = Issuer::start(&[&key]).await;
        let claims = match self {
            Self::Open => return call(harness.app(), request).await,
            Self::Clerk => {
                let mut claims = issuer.claims(&format!("user/{kind}.cruds"));
                claims["fhirUser"] = serde_json::json!(CLERK);
                claims
            }
            Self::Machine => issuer.machine_claims(&format!("system/{kind}.cruds")),
        };
        let app = secured(harness, &authority(issuer.settings()).await);
        call(app, bearing(request, &mint(&key, &claims))).await
    }
}

/// Returns the place of care of a composition another place stored.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn another_place() -> serde_json::Value {
    serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": "Invented Place" })
}
