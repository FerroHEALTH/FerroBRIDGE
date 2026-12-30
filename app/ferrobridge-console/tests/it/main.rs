// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console's integration suite: the sign-in at a test OpenID Provider,
//! the privacy guarantees every response keeps, and each page over a
//! `wiremock` bridge.
//!
//! The modules carry `#[cfg(test)]`, which an integration test always has, so
//! the test-scoped relaxations of `clippy.toml` reach their helpers too.

#[cfg(test)]
mod audit;
#[cfg(test)]
mod book;
#[cfg(test)]
mod boundary;
#[cfg(test)]
mod change_feed;
#[cfg(test)]
mod connections;
#[cfg(test)]
mod failures;
#[cfg(test)]
mod held;
#[cfg(test)]
mod hl7v2;
#[cfg(test)]
mod log;
#[cfg(test)]
mod mapping_flow;
#[cfg(test)]
mod mappings;
#[cfg(test)]
mod overview;
mod patients;
#[cfg(test)]
mod preferences;
#[cfg(test)]
mod privacy;
#[cfg(test)]
mod runs;
#[cfg(test)]
mod settings;
#[cfg(test)]
mod sign_in;
#[cfg(test)]
mod support;
#[cfg(test)]
mod templates;
#[cfg(test)]
mod test_hl7v2;
#[cfg(test)]
mod test_pages;
#[cfg(test)]
mod versions;
