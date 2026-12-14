// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one integration-test binary for `fhir-codegen`; one module per topic.
//!
//! The tests read the vendored `hl7.fhir.r4b.core` 4.3.0 package, so every
//! expectation below is a fact of that package.
#![allow(
    clippy::panic_in_result_fn,
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "test assertions"
)]

use std::path::PathBuf;
use std::sync::LazyLock;

use fhir_codegen::package::Package;

mod closure;
mod codec;
mod definition;
mod element_table;
mod emit;
mod layout;
mod lexical_forms;
mod member;
mod minimum;
mod operations;
mod package;
mod precision;
mod public_checks;
mod roots;
mod search;
mod serialize;
mod snapshot;
mod stu3;
mod terminology;
mod terminology_read;
mod unknown_resource;
mod v2;
mod v2_legacy;
mod value_conversion;
mod xml;

/// The gate of the tests that emit a whole generated crate.
///
/// A full emit of `fhir-types` or `hl7v2-types` takes minutes in a debug build
/// and longer under coverage instrumentation, so those tests run only when
/// `FERROBRIDGE_CODEGEN_EMIT` is exactly `1`, which the `codegen-emit-tests`
/// job sets over the optimised `emit` profile. Elsewhere they return early and
/// pass, as the `FERROBRIDGE_E2E` gate of the testkit does.
#[expect(
    clippy::disallowed_methods,
    reason = "a test-run switch is an environment variable of the test runner, which is no configuration"
)]
pub(crate) fn full_emit() -> bool {
    std::env::var("FERROBRIDGE_CODEGEN_EMIT").as_deref() == Ok("1")
}

/// The vendored R4B core package, loaded once for every test.
static R4B: LazyLock<Package> = LazyLock::new(|| {
    Package::open(r4b_dir()).expect("the vendored hl7.fhir.r4b.core package should load")
});

fn vendor_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor")
}

fn r4b_dir() -> PathBuf {
    vendor_dir().join("hl7.fhir.r4b.core")
}

/// The vendored R4 core package, loaded once for every test.
static R4: LazyLock<Package> = LazyLock::new(|| {
    Package::open(vendor_dir().join("hl7.fhir.r4.core"))
        .expect("the vendored hl7.fhir.r4.core package should load")
});

/// The vendored R6 package, loaded once for every test.
static R6: LazyLock<Package> = LazyLock::new(|| {
    Package::open(vendor_dir().join("hl7.fhir.r6.core"))
        .expect("the vendored hl7.fhir.r6.core package should load")
});

/// The vendored R5 core package, loaded once for every test.
static R5: LazyLock<Package> = LazyLock::new(|| {
    Package::open(vendor_dir().join("hl7.fhir.r5.core"))
        .expect("the vendored hl7.fhir.r5.core package should load")
});

/// The vendored STU3 core package, loaded once for every test.
static STU3: LazyLock<Package> = LazyLock::new(|| {
    Package::open(vendor_dir().join("hl7.fhir.r3.core"))
        .expect("the vendored hl7.fhir.r3.core package should load")
});

/// Every vendored package: the version module name, its directory, and the
/// loaded package.
fn packages() -> [(&'static str, PathBuf, &'static Package); 5] {
    [
        ("stu3", vendor_dir().join("hl7.fhir.r3.core"), &STU3),
        ("r4", vendor_dir().join("hl7.fhir.r4.core"), &R4),
        ("r4b", r4b_dir(), &R4B),
        ("r5", vendor_dir().join("hl7.fhir.r5.core"), &R5),
        ("r6", vendor_dir().join("hl7.fhir.r6.core"), &R6),
    ]
}

/// The directory of the generated crate.
fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../crates/fhir-types")
}
