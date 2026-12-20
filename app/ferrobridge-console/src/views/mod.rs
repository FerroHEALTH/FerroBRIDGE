// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The typed view models every page's props are built from.
//!
//! A page's props reach the browser, so each view model names exactly what
//! its page shows and nothing the operator API sent beside it: a token
//! never appears, and no clinical value is ever a prop. No specification
//! governs the shape: our own design (`docs/architecture.md` section 4.10).

pub mod audit;
pub mod connections;
pub mod failures;
pub mod fhir;
pub mod mappings;
pub mod operator;
pub mod overview;
pub mod preferences;
pub mod runs;
pub mod status;
pub mod templates;
pub mod test_pages;
