// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The props every page shares, and the Inertia settings that keep a page's
//! data out of the browser's history.

use ferrohealth_session::record::Held;
use laravel::inertia::{self, Props, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::config::Site;
use crate::views::operator::{Operator, token};
use crate::views::preferences::{Locale, Preferences};
use crate::views::status::Status;

/// The session key of the notice a page shows once, such as an expired form.
pub const NOTICE: &str = "notice";

/// The session key of the number a notice names, such as the failures a
/// retry reached.
pub const NOTICE_COUNT: &str = "notice_count";

/// What the session has left, for the page's session watch.
#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionReport {
    /// The seconds before the idle or the absolute lifetime ends, whichever is first.
    pub seconds_left: u32,
}

/// The console's Inertia middleware.
#[derive(Debug, Clone)]
pub struct HandleInertiaRequests {
    /// What the frame names.
    pub site: Site,
    /// The bridge the status pill reads.
    pub bridge: Bridge,
}

impl inertia::Middleware for HandleInertiaRequests {
    fn share(&self, request: &Request) -> impl Future<Output = laravel::Result<Props>> + Send {
        let held = request.extension::<Held>();
        let operator = held.and_then(Operator::of);
        let left = match held {
            Some(Held::SignedIn(session)) => Some(session.left()),
            _ => None,
        };
        let bridge = self.bridge.clone();
        let token = held.and_then(token);
        let counted = (self.bridge.clone(), token.clone());
        // NOTE: laravel-rust 0.5 inertia.md, "Shared data": a lazy prop resolves when the
        // page renders, so a redirect or a refused request never reads the bridge.
        let status = inertia::lazy(move || async move {
            match token {
                Some(token) => Some(
                    bridge
                        .readiness(&token)
                        .await
                        .map_or(Status::Unreachable, |readiness| Status::from(&readiness)),
                ),
                None => None,
            }
        });
        // NOTE: the sidebar's count is a hint beside the Failures page, so a queue that
        // cannot be read shows no count and the page itself answers the refusal.
        let failures = inertia::lazy(move || async move {
            let (bridge, token) = counted;
            match token {
                Some(token) => bridge
                    .open_failures(&token)
                    .await
                    .ok()
                    .flatten()
                    .map(|failures| failures.open),
                None => None,
            }
        });
        std::future::ready(Ok(props! {
            locale => Locale::of(request),
            preferences => Preferences::of(request),
            site => self.site.clone(),
            operator => operator,
            session => left.map(|left| SessionReport { seconds_left: left.idle.min(left.absolute) }),
            status => status,
            failures => failures,
            notice => request.session().ok().and_then(|session| session.get::<String>(NOTICE)),
            noticeCount => request.session().ok().and_then(|session| session.get::<u64>(NOTICE_COUNT)),
            requestId => request.id().map(str::to_owned),
        }))
    }

    // NOTE: laravel-rust 0.5 inertia.md, "History encryption": a page's props reach the
    // browser's history encrypted, and the sign-out clears the key.
    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
