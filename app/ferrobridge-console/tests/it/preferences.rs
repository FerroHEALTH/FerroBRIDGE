// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator's choices: the Preferences page, its save into the
//! preferences cookie, the language the user menu switches, and Help with
//! and without the bridge's own facts.

use std::collections::BTreeMap;

use ferrobridge_operator_api::health::{Build, Info, Pin};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::ResponseTemplate;

use crate::mappings::mount;
use crate::support::{Console, SESSION_COOKIE};

/// The cookie the console keeps the operator's choices in.
pub(crate) const PREFERENCES_COOKIE: &str = "ferrobridge_console_preferences";

#[tokio::test]
async fn the_preferences_page_is_behind_the_sign_in() {
    let console = Console::start().await.expect("the console starts");
    console
        .app
        .get("/preferences")
        .await
        .assert_redirect_to("/sign-in");
}

#[tokio::test]
async fn a_saved_choice_is_kept_and_the_operator_goes_back() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let saved = console
        .app
        .put("/preferences")
        .form(BTreeMap::from([
            ("language", "nl"),
            ("density", "compact"),
            ("dateFormat", "iso"),
            ("timeZone", "Europe/Amsterdam"),
            ("singleKeyShortcuts", "false"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    saved.assert_status(303);
    let kept = saved
        .cookie(PREFERENCES_COOKIE)
        .expect("a preferences cookie");
    assert!(kept.contains("\"density\":\"compact\""), "{kept}");
    let page = console
        .app
        .get("/preferences")
        .cookie(SESSION_COOKIE, &session)
        .cookie(PREFERENCES_COOKIE, &kept)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Preferences")
        .equals("locale", "nl")
        .equals("preferences.density", "compact")
        .equals("preferences.dateFormat", "iso")
        .equals("preferences.timeZone", "Europe/Amsterdam")
        .equals("preferences.singleKeyShortcuts", false);
}

#[tokio::test]
async fn a_time_zone_the_database_does_not_hold_is_refused() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let saved = console
        .app
        .put("/preferences")
        .form(BTreeMap::from([
            ("language", "en"),
            ("density", "comfortable"),
            ("dateFormat", "medium"),
            ("timeZone", "Europe/Atlantis"),
            ("singleKeyShortcuts", "true"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    saved.assert_cookie_missing(PREFERENCES_COOKIE);
}

#[tokio::test]
async fn the_language_switch_keeps_the_language_alone() {
    let console = Console::start().await.expect("the console starts");
    let switched = console
        .app
        .put("/language")
        .form(BTreeMap::from([("locale", "nl")]))
        .await;
    switched.assert_status(303);
    let kept = switched
        .cookie(PREFERENCES_COOKIE)
        .expect("a preferences cookie");
    assert!(kept.contains("\"language\":\"nl\""), "{kept}");
}

#[tokio::test]
async fn a_language_the_console_does_not_have_is_refused() {
    let console = Console::start().await.expect("the console starts");
    console
        .app
        .put("/language")
        .form(BTreeMap::from([("locale", "fr")]))
        .await
        .assert_cookie_missing(PREFERENCES_COOKIE);
}

#[tokio::test]
async fn help_states_the_console_and_the_bridges_own_facts() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let info = Info {
        product: String::from("FerroBRIDGE"),
        version: String::from("0.0.37"),
        build: Build {
            commit: String::from("0123456789abcdef"),
            commit_short: String::from("0123456"),
            built_at: String::from("2026-12-19T09:00:00Z"),
            rustc: String::from("rustc 1.92.0"),
        },
        pins: vec![Pin {
            name: String::from("FHIRconnect"),
            version: String::from("1.0.0"),
        }],
        lanes: Vec::new(),
    };
    mount(
        &console.bridge,
        "GET",
        "/health/info",
        ResponseTemplate::new(200).set_body_json(info),
    )
    .await;
    let shown = console
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Help")
        .equals("console", env!("CARGO_PKG_VERSION"))
        .equals("bridge.version", "0.0.37")
        .equals("bridge.build.commit_short", "0123456")
        .equals("bridge.pins.0.name", "FHIRconnect");
}

#[tokio::test]
async fn help_draws_without_the_bridge_when_it_does_not_answer() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/health/info",
        refusal(503, "about:blank"),
    )
    .await;
    let shown = console
        .app
        .get("/help")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Help")
        .equals("bridge", serde_json::Value::Null);
}

#[tokio::test]
async fn a_refused_form_goes_back_to_the_page_the_script_names() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let refused = console
        .app
        .put("/preferences")
        .header("x-inertia", "true")
        .header("console-page", "/preferences")
        .form(BTreeMap::from([
            ("language", "en"),
            ("density", "invented"),
            ("dateFormat", "medium"),
            ("singleKeyShortcuts", "true"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    refused.assert_redirect_to("/preferences");
}

/// The page a browser names as the one a form came from.
const PAGE: (&str, &str) = ("referer", "https://console.example.org/preferences");

/// Where a refused form lands: sent from `peer` over plain `http` with the
/// headers of a proxy that ends TLS and `name`, to a console that trusts
/// `10.0.0.0/8`.
async fn refused_form_from(peer: [u8; 4], (name, value): (&str, &str)) -> String {
    let console = Console::start_with("[server]\ntrusted_proxies = [\"10.0.0.0/8\"]\n")
        .await
        .expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let answer = console
        .app
        .put("http://console.example.org/preferences")
        .with_ip(peer)
        .header("x-forwarded-proto", "https")
        .header("x-forwarded-for", "203.0.113.7")
        .header("sec-fetch-site", "same-origin")
        .header("x-inertia", "true")
        .header(name, value)
        .form(BTreeMap::from([
            ("language", "en"),
            ("density", "invented"),
            ("dateFormat", "medium"),
            ("singleKeyShortcuts", "true"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answer.assert_status(303);
    answer.header("location").expect("a location").to_owned()
}

#[tokio::test]
async fn a_refused_form_behind_a_trusted_proxy_goes_back_to_its_page_over_https() {
    assert_eq!(
        "https://console.example.org/preferences",
        refused_form_from([10, 0, 0, 5], PAGE).await
    );
}

// NOTE: laravel-rust 0.6 middleware.md, "Trusting proxies": a proxy may pass a client's
// `X-Forwarded-Host` along, and a redirect with no page to go back to is built from the host.
#[tokio::test]
async fn a_forged_forwarded_host_reaches_no_redirect() {
    assert_eq!(
        "https://console.example.org/",
        refused_form_from([10, 0, 0, 5], ("x-forwarded-host", "evil.example.org")).await
    );
}

// NOTE: RFC 7239 §8.1: a forwarded header anybody can send says nothing about the browser.
#[tokio::test]
async fn the_forwarded_headers_of_any_other_sender_are_ignored() {
    assert_eq!(
        "http://console.example.org/",
        refused_form_from([192, 0, 2, 9], PAGE).await,
        "the console takes the request as it came, over http"
    );
}
