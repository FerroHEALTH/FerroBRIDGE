// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console app as its tests build it: the files under this crate, no
//! SSR, no span export and Laravel's session in memory.

use ferrohealth_session::routes::SignIn;
use laravel::foundation::ApplicationBuilder;

use crate::bridge::Bridge;
use crate::config::Site;
use crate::sign_in::ConsolePages;

/// The console over `site`, `sign_in` and `bridge`, configured for a test.
pub fn configure(site: Site, sign_in: SignIn<ConsolePages>, bridge: Bridge) -> ApplicationBuilder {
    crate::console::configure(site, sign_in, bridge)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "false"),
            ("APP_URL", "https://console.example.org"),
            ("CACHE_STORE", "memory"),
            ("INERTIA_SSR", "false"),
            ("OTEL_SDK_DISABLED", "true"),
            ("SESSION_DRIVER", "memory"),
        ])
}
