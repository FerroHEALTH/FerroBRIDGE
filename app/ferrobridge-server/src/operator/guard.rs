// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What every operator route requires, for the `ferrohealth-smart` layer in
//! front of it, and the problem details a refusal answers with.
//!
//! A request without a valid credential answers `401` and one whose token
//! does not carry the operator scope answers `403` (RFC 6750 §3.1). The
//! layer's audit line names the caller and the matched route, never a path
//! value or a body. No specification governs the operator surface: our own
//! design.

use axum::response::Response;
use ferrohealth_smart::guard::AuthLayer;
use ferrohealth_smart::guard::Render;
use ferrohealth_smart::guard::Requirement;
use ferrohealth_smart::refusal::Denied;
use ferrohealth_smart::refusal::Refusal;
use ferrohealth_smart::scope::Permission;
use http::request::Parts;

use crate::problem::{Kind, respond};
use crate::smart::{Routed, Smart};

/// The `tracing` target of the change record a save or a reload writes
/// beside the layer's audit line, so a deployment can route it apart.
pub const AUDIT_TARGET: &str = "ferrobridge::audit";

/// Logs one operator change under [`AUDIT_TARGET`]: the subject, the
/// action, the fields that name what changed, and the status, never a value
/// of the request; and returns the future that records it in the operator
/// action record ([`crate::operator::journal`]), a field named `reason` as
/// the reason the operator gave.
macro_rules! audited {
    ($subject:expr, $action:expr, $status:expr $(, $field:ident = $value:expr)* $(,)?) => {{
        ::tracing::info!(
            target: $crate::operator::guard::AUDIT_TARGET,
            subject = $subject,
            action = $action,
            $($field = $value,)*
            status = $status.as_u16(),
            "operator"
        );
        $crate::operator::journal::note(
            $crate::operator::journal::Noted::new($subject, $action, $status)
                $(.with(::std::stringify!($field), &$value))*,
        )
    }};
}
pub(crate) use audited;

/// The interaction the audit line records for every operator route.
const OPERATOR: &str = "operator";

/// The problem details every refusal of the layer answers with (RFC 9457).
///
/// A refusal whose status says all there is to say is `about:blank`.
#[derive(Debug, Clone)]
pub struct Body {
    /// The realm every challenge names.
    realm: Option<String>,
}

impl Render for Body {
    fn render(&self, denied: &Denied, _parts: &Parts) -> Response {
        let refused = denied.refusal();
        let problem = match refused {
            Refusal::Missing(_) | Refusal::InvalidToken | Refusal::InvalidBasic => Kind::Unauthenticated
                .problem("the request carries no valid access token for this server"),
            Refusal::InvalidRequest => Kind::InvalidRequest
                .problem("the Authorization header carries no single credential"),
            Refusal::Forbidden | Refusal::Unclassified => Kind::NotPermitted
                .problem("the access token does not carry the operator scope"),
            Refusal::Unavailable => Kind::AuthorizationUnavailable.problem(
                "the access token could not be checked: the authorization server's keys could not be read",
            ),
            _ => ferrohealth_server::problem::Problem::new(refused.status())
                .with_detail("the request was refused at the gate"),
        };
        respond(problem, denied.challenge(self.realm.as_deref()).as_deref())
    }
}

/// Returns the layer that guards the operator routes with the gate of
/// `smart` and the operator scope.
#[must_use]
pub fn layer(smart: &Smart) -> AuthLayer<Routed> {
    requiring(Requirement::Scope(smart.operator_scope().to_owned()), smart)
}

/// Returns the layer that guards an operator route that shows patient data: it asks for the
/// operator scope and for the one to read a FHIR `resource_type`.
#[must_use]
pub fn reading(resource_type: &str, smart: &Smart) -> AuthLayer<Routed> {
    let read = Requirement::Fhir {
        permission: Permission::Read,
        resource_type: resource_type.to_owned(),
    };
    let operator = Requirement::Scope(smart.operator_scope().to_owned());
    requiring(Requirement::All(vec![operator, read]), smart)
}

/// Returns the layer that guards with the gate of `smart` and `requirement`.
fn requiring(requirement: Requirement, smart: &Smart) -> AuthLayer<Routed> {
    let gate = smart.gate().clone();
    let body = Body {
        realm: gate.realm().map(str::to_owned),
    };
    AuthLayer::new(gate, Routed::new(OPERATOR, requirement)).with_render(body)
}
