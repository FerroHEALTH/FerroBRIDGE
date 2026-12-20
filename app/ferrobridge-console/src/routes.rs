// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console's routes. A path holds no identifier but the person id and
//! the other ids FerroBRIDGE mints, so no request line, span or log line
//! carries a name, a birth date or an identifier value.

use ferrohealth_session::paths::{CALLBACK, LAUNCH, LOGIN, LOGOUT, SESSION};
use ferrohealth_session::routes::{callback, launch, login, logout, watch};
use http::Method;
use laravel::routing::Router;

use crate::http::handlers::{
    auth, connections, errors, failures, fhir, hl7v2, language, omop, overview, runs,
};
use crate::http::middleware::signed_in::signed_in;
use crate::sign_in::{ConsolePages, EXPIRED, SIGN_IN, SIGNED_OUT};

/// The `web` routes: the sign-in, the pages behind a live session, and the
/// fallback that answers every other path with the not-found page.
pub fn web(route: &mut Router) {
    route.get(LOGIN, login::<ConsolePages>);
    route.get(LAUNCH, launch::<ConsolePages>);
    route.get(CALLBACK, callback::<ConsolePages>);
    route.post(LOGOUT, logout::<ConsolePages>);
    route.on(&[Method::GET, Method::POST], SESSION, watch::<ConsolePages>);
    route.get(SIGN_IN, auth::sign_in);
    route.get(SIGNED_OUT, auth::ended);
    route.get(EXPIRED, auth::ended);
    route.put("/language", language::update);
    route.middleware(signed_in).group(|route| {
        route.get("/", overview::show);
        route.get("/connections", connections::index);
        route.post("/connections/check", connections::check_all);
        route.get("/connections/fhir", fhir::overview);
        route.get("/connections/fhir/capability", fhir::capability);
        route.get("/connections/fhir/security", fhir::security);
        route.get("/connections/omop", omop::overview);
        route.get("/connections/omop/tables", omop::tables);
        route.get("/connections/omop/vocabulary", omop::vocabulary);
        route.get("/connections/hl7v2", hl7v2::show);
        route.get("/connections/{connection}", connections::show);
        route.post("/connections/{connection}/check", connections::check);
        route.get("/runs", runs::index);
        route.post("/runs", runs::start);
        route.get("/runs/{run}", runs::show);
        route.get("/runs/{run}/report", runs::report);
        route.post("/runs/{run}/retry", runs::retry);
        route.get("/failures", failures::index);
        route.post("/failures/retry", failures::retry);
        route.post("/failures/dismiss", failures::dismiss);
        route.post("/failures/assign", failures::assign);
        route.get("/failures/{failure}", failures::show);
        route.post("/failures/{failure}/notes", failures::note);
    });
    route.fallback(errors::not_found);
}
