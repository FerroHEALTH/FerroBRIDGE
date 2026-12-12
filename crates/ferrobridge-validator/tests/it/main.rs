// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Integration tests: the package set, canonical resolution, each structural
//! check over a synthetic resource, the extension checks, the report and its
//! `OperationOutcome`, and a real profile of the vendored EU packages.

#![allow(
    clippy::panic_in_result_fn,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test assertions"
)]

mod agreement;
mod bindings;
mod bundles;
mod cardinality;
mod contexts;
mod eu;
mod extensions;
mod invariants;
mod outcome;
mod packages;
mod partial;
mod releases;
mod resolve;
mod scope;
mod slicing;
mod structure;
mod stu3;
mod support;
mod values;
mod versioning;
