// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console's routes. A path holds no identifier but the person id and
//! the other ids FerroBRIDGE mints, so no request line, span or log line
//! carries a name, a birth date or an identifier value.

use ferrohealth_session::paths::{CALLBACK, LAUNCH, LOGIN, LOGOUT, SESSION};
use ferrohealth_session::routes::{launch, login, logout, watch};
use http::Method;
use laravel::routing::Router;

use crate::http::handlers::{
    audit, auth, change_feed, connections, errors, failures, fhir, help, hl7v2, mappings, omop,
    overview, preferences, runs, settings, templates, test_hl7v2, test_pages, versions,
};
use crate::http::middleware::signed_in::signed_in;
use crate::sign_in::{self, ConsolePages, EXPIRED, SIGN_IN, SIGNED_OUT};

/// The `web` routes: the sign-in, the pages behind a live session, and the
/// fallback that answers every other path with the not-found page.
pub fn web(route: &mut Router) {
    route.get(LOGIN, login::<ConsolePages>);
    route.get(LAUNCH, launch::<ConsolePages>);
    route.get(CALLBACK, sign_in::callback);
    route.post(LOGOUT, logout::<ConsolePages>);
    route.on(&[Method::GET, Method::POST], SESSION, watch::<ConsolePages>);
    route.get(SIGN_IN, auth::sign_in);
    route.get(SIGNED_OUT, auth::ended);
    route.get(EXPIRED, auth::ended);
    route.put("/language", preferences::language);
    route.middleware(signed_in).group(|route| {
        route.get("/", overview::show);
        route.get("/preferences", preferences::show);
        route.put("/preferences", preferences::save);
        route.get("/help", help::show);
        route.get("/connections", connections::index);
        route.post("/connections/check", connections::check_all);
        route.get("/connections/fhir", fhir::overview);
        route.get("/connections/fhir/capability", fhir::capability);
        route.get("/connections/fhir/security", fhir::security);
        route.get("/connections/omop", omop::overview);
        route.get("/connections/omop/tables", omop::tables);
        route.get("/connections/omop/vocabulary", omop::vocabulary);
        route.get("/connections/hl7v2", hl7v2::show);
        route.get("/connections/change-feed", change_feed::show);
        route.post(
            "/connections/change-feed/{consumer}/parked/{id}/replay",
            change_feed::replay,
        );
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
        route.post("/failures/same-patient", failures::same_patient);
        route.post("/failures/one-patient-now", failures::one_patient_now);
        route.post("/failures/assign", failures::assign);
        route.get("/failures/patients", failures::patients);
        route.get("/failures/{failure}", failures::show);
        route.get("/failures/{failure}/merge", failures::merge);
        route.post("/failures/{failure}/notes", failures::note);
        route.post("/failures/{failure}/move", failures::carry);
        route.post("/failures/{failure}/answer", failures::answer);
        route.get("/mappings", mappings::index);
        route.get("/mappings/new", mappings::create);
        route.post("/mappings/check", mappings::check);
        route.post("/mappings/save", mappings::save);
        route.post("/mappings/reload", mappings::reload);
        route.get("/mappings/source/{*path}", mappings::source);
        route.get("/mappings/program/{*path}", mappings::program);
        route.get("/mappings/flow/{*path}", mappings::flow);
        route.get("/mappings/edit/{*path}", mappings::edit);
        route.get("/mappings/{tab}", mappings::index);
        route.get("/templates", templates::index);
        route.get("/audit", audit::index);
        route.get("/audit/export", audit::export);
        route.get("/settings", settings::general);
        route.put("/settings/general", settings::save_general);
        route.get("/settings/users", settings::users);
        route.get("/settings/notifications", settings::notifications);
        route.put("/settings/notifications", settings::save_notifications);
        route.post("/settings/notifications/test", settings::test);
        route.get("/settings/logging", settings::logging);
        route.put("/settings/logging", settings::save_logging);
        route.get("/test", test_pages::show);
        route.post("/test/run", test_pages::run);
        route.post("/test/cases", test_pages::keep);
        route.delete("/test/{tab}/cases/{case}", test_pages::remove);
        route.get("/test/hl7v2", test_hl7v2::show);
        route.post("/test/hl7v2", test_hl7v2::run);
        route.get("/test/{tab}", test_pages::show);
        route.get("/versions", versions::show);
        route.post("/versions/import", versions::import);
        route.get("/versions/{revision}", versions::show);
        route.get("/versions/{revision}/export", versions::export);
        route.post("/versions/{revision}/apply", versions::apply);
    });
    route.fallback(errors::not_found);
}
