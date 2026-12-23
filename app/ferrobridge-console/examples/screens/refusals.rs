// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the stub refuses before any fixture answers, as the server does: a
//! call with no access token, and a write that names no reason or no
//! precondition.

use ferrobridge_testkit::problems::refusal;
use wiremock::http::Method;
use wiremock::matchers::path;
use wiremock::{Match, Mock, MockServer, Request};

/// The priority every refusal has over the fixtures.
const FIRST: u8 = 1;

/// Whether `request` carries a header `name`.
fn has(request: &Request, name: &str) -> bool {
    request.headers.contains_key(name)
}

/// Whether `request` saves a mapping file or applies a revision.
fn writes_the_set(request: &Request) -> bool {
    let at = request.url.path();
    (request.method == Method::PUT && at.starts_with("/operator/mappings/"))
        || (request.method == Method::POST
            && at.starts_with("/operator/revisions/")
            && at.ends_with("/apply"))
}

/// Whether `request` replaces what an entity tag names.
fn replaces(request: &Request) -> bool {
    writes_the_set(request)
        || (request.method == Method::PUT && request.url.path().starts_with("/operator/registers/"))
}

/// A call of a guarded route with no access token.
struct Anonymous;

impl Match for Anonymous {
    fn matches(&self, request: &Request) -> bool {
        request.url.path().starts_with("/operator/") && !has(request, "authorization")
    }
}

/// A save, an apply or an import that names no reason.
struct Unreasoned;

impl Match for Unreasoned {
    fn matches(&self, request: &Request) -> bool {
        (writes_the_set(request) || request.url.path() == "/operator/revisions/import")
            && !has(request, "ferrobridge-reason")
    }
}

/// A write that names neither the version it replaces nor that there is none.
struct Unconditional;

impl Match for Unconditional {
    fn matches(&self, request: &Request) -> bool {
        replaces(request) && !has(request, "if-match") && !has(request, "if-none-match")
    }
}

/// The failure whose read the stub answers as it does a token that was revoked.
const REVOKED: &str = "/operator/failures/401";

/// Mounts the refusals on `bridge`, the first that matches answering.
pub(super) async fn mount(bridge: &MockServer) {
    Mock::given(path(REVOKED))
        .respond_with(refusal(401, "unauthenticated"))
        .with_priority(FIRST)
        .mount(bridge)
        .await;
    Mock::given(Anonymous)
        .respond_with(refusal(401, "unauthenticated"))
        .with_priority(FIRST)
        .mount(bridge)
        .await;
    Mock::given(Unreasoned)
        .respond_with(refusal(400, "reason-required"))
        .with_priority(FIRST)
        .mount(bridge)
        .await;
    Mock::given(Unconditional)
        .respond_with(refusal(428, "precondition-required"))
        .with_priority(FIRST)
        .mount(bridge)
        .await;
}
