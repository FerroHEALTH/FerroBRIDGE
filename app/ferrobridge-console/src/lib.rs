// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FerroBRIDGE Console: the operator console, a Laravel for Rust app
//! whose pages are Inertia React pages over the bridge's operator API.
//!
//! The console keeps no clinical record and no database. It holds the
//! operator's session and tokens in its own process (`ferrohealth-session`),
//! calls the bridge with the operator's own token ([`bridge`]), and hands
//! each page only what a typed view model lets through ([`views`]).

pub mod bridge;
pub mod config;
pub mod console;
pub mod healthcheck;
pub mod http;
pub mod log;
pub mod routes;
pub mod sign_in;
pub mod testing;
pub mod views;
