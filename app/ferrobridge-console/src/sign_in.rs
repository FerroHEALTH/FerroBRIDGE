// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator's sign-in: `ferrohealth-session`'s code flow with PKCE, its
//! store in this process and the pages the console draws around it.
//!
//! The access, refresh and ID tokens stay in [`Sessions`]; the browser holds
//! only the `__Host-ferrobridge_console_session` cookie with an opaque id.
//! Once a sign-in establishes its session, [`callback`] reports it to the
//! bridge through `POST /operator/audit/sign-in`.

use std::future::Future;

use axum::Extension;
use ferrohealth_session::clock::Clock;
use ferrohealth_session::cookies::CookieNames;
use ferrohealth_session::routes::{self, Pages, SignIn, Stopped};
use ferrohealth_session::sessions::Sessions;
use http::Method;
use http::header::{self, HeaderMap, HeaderValue};
use http::request::Parts;
use laravel::container::Inject;
use laravel::http::IntoResponse as _;
use laravel::inertia::{self, props};

use crate::bridge::{AccessToken, Bridge};
use crate::config::Settings;
use crate::config::error::Error;
use crate::http::handlers::Empty;
use crate::views::operator::token;

/// The base name of the console's cookies.
pub const COOKIES: &str = "ferrobridge_console";

/// The console's sign-in page.
pub const SIGN_IN: &str = "/sign-in";

/// Where a sign-out lands.
pub const SIGNED_OUT: &str = "/signed-out";

/// Where a request whose session ended lands.
pub const EXPIRED: &str = "/session-expired";

/// The pages around the sign-in: a stopped sign-in is the Inertia page
/// `Auth/Stopped` whose props say why and whether to try again.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConsolePages;

impl Pages for ConsolePages {
    fn stopped(
        &self,
        _parts: Parts,
        why: Stopped,
    ) -> impl Future<Output = axum::response::Response> + Send {
        let page = inertia::render(
            "Auth/Stopped",
            props! { code => why.code(), retry => why.retry() },
        )
        .with_status(why.status());
        std::future::ready(page.into_response().into_http())
    }

    fn sign_in_page(&self) -> &'static str {
        SIGN_IN
    }

    fn signed_out(&self) -> &'static str {
        SIGNED_OUT
    }

    fn home(&self) -> &'static str {
        "/"
    }
}

/// The sign-in of `settings`, its session store counting on `clock`; the
/// relying party reads the provider's metadata first.
///
/// # Errors
/// Returns [`Error::Provider`] when the relying party cannot be built or the
/// provider cannot be read.
pub async fn sign_in(settings: &Settings, clock: Clock) -> Result<SignIn<ConsolePages>, Error> {
    let party = match &settings.oidc {
        Some(oidc) => Some(
            oidc.relying_party()
                .await
                .map_err(|source| Error::Provider(Box::new(source)))?,
        ),
        None => None,
    };
    let sessions = Sessions::with_clock(
        settings.session.clone(),
        CookieNames::for_console(COOKIES),
        clock,
    );
    Ok(SignIn::new(sessions, party, ConsolePages))
}

/// `GET /auth/callback`: the session crate's callback, then the sign-in report.
///
/// The bridge keeps the sign-in the callback established in its operator
/// action record, with the operator and the roles of their token.
///
/// A report the bridge refuses is logged by its status and the sign-in
/// stands, since the operator holds a live session either way.
pub async fn callback(
    Extension(sign_in): Extension<SignIn<ConsolePages>>,
    bridge: Inject<Bridge>,
    request: axum::extract::Request,
) -> axum::response::Response {
    let answer = routes::callback(Extension(sign_in.clone()), request).await;
    if let Some(token) = established(&sign_in, &answer) {
        let reported = bridge
            .send_empty(
                Method::POST,
                &token,
                &["operator", "audit", "sign-in"],
                &Empty {},
            )
            .await;
        if let Err(error) = reported {
            tracing::warn!(status = %error.status(), "the bridge did not record the sign-in");
        }
    }
    answer
}

/// The access token of the session `answer` established, read back from the
/// store through the cookies it sets; `None` when it set no session.
fn established(
    sign_in: &SignIn<ConsolePages>,
    answer: &axum::response::Response,
) -> Option<AccessToken> {
    let pairs: Vec<&str> = answer
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|value| value.split(';').next())
        .filter(|pair| {
            pair.split_once('=')
                .is_some_and(|(_, value)| !value.is_empty())
        })
        .collect();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::COOKIE,
        HeaderValue::from_str(&pairs.join("; ")).ok()?,
    );
    // NOTE: a stopped sign-in sets no session, so a store that holds none for these cookies
    // is the answer that there is nothing to report.
    let held = sign_in.sessions().held(&headers).ok()?.value;
    token(&held)
}
