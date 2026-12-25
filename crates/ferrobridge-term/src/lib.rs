// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The FerroBRIDGE FHIR terminology client for `$lookup`, `$translate`,
//! `$validate-code`, `$expand` and `$subsumes`.
//!
//! Five operations on one configured server: [`client::Client::lookup`] resolves a
//! code's display, [`client::Client::translate`] maps a code into another system,
//! [`client::Client::validate_code`] tests membership of a value set,
//! [`client::Client::expand`] lists the codes of a value set, and
//! [`client::Client::subsumes`] tests how two codes relate in their code system.
//! [`client::Client::code_system_count`] asks whether the server serves a code
//! system at all, [`client::Client::concept_map_count`] whether it holds a map, and [`client::Client::value_sets`] lists its value sets a page
//! at a time.
//! [`client::Client::batch`] sends several of them as one `batch` `Bundle` and answers
//! them by position. [`client::Client::send`] sends any [`request::Request`],
//! `CodeSystem/$validate-code` and the instance-level forms included, and
//! [`invocation`] writes and reads the same requests for a caller with a
//! transport of its own.
//!
//! A negative answer an operation states in its own `out` parameters is an
//! outcome ([`outcome`]); an answer the server refused is a typed error
//! carrying the upstream status, the body, and any `tx-issue-type` coding the
//! `OperationOutcome` holds. A missing display is
//! [`LookupOutcome::NotFound`](outcome::LookupOutcome::NotFound), never an
//! empty string.
//!
//! The request and response contracts come from the generated `fhir-types`
//! operation modules; this crate models no FHIR of its own. The release is
//! configured ([`WireVersion`](config::WireVersion)) because a server that
//! serves several releases side by side puts the release in the base path.
#![doc(test(attr(deny(warnings))))]

#[cfg(not(any(
    feature = "stu3",
    feature = "r4",
    feature = "r4b",
    feature = "r5",
    feature = "r6"
)))]
compile_error!("ferrobridge-term needs at least one release feature: stu3, r4, r4b, r5 or r6");

#[cfg(feature = "client")]
pub mod client;
pub mod concept;
pub mod config;
mod decode;
pub mod error;
pub mod freshness;
pub mod invocation;
pub mod outcome;
pub mod request;
#[cfg(feature = "smart")]
pub mod smart;
mod wire;

/// The HL7 FHIR release this crate targets.
///
/// The release is published at <https://hl7.org/fhir/R4/>. STU3, R4B, R5 and
/// R6 are accepted on the wire as well
/// ([`WireVersion`](config::WireVersion)), each behind the feature of its name.
pub const FHIR_VERSION: &str = "R4";

/// `CodeSystem/$lookup`, as the operation is invoked
/// (<https://hl7.org/fhir/R4/codesystem-operation-lookup.html>).
pub const LOOKUP: &str = "CodeSystem/$lookup";

/// `ConceptMap/$translate`
/// (<https://hl7.org/fhir/R4/conceptmap-operation-translate.html>).
pub const TRANSLATE: &str = "ConceptMap/$translate";

/// `ValueSet/$validate-code`
/// (<https://hl7.org/fhir/R4/valueset-operation-validate-code.html>).
pub const VALIDATE_CODE: &str = "ValueSet/$validate-code";

/// `CodeSystem/$validate-code`
/// (<https://hl7.org/fhir/R4/codesystem-operation-validate-code.html>).
pub const CODE_SYSTEM_VALIDATE_CODE: &str = "CodeSystem/$validate-code";

/// The batch interaction, a `POST` of a `Bundle` to the service base
/// (<https://hl7.org/fhir/R4/http.html#transaction>).
pub const BATCH: &str = "batch";

/// `ValueSet/$expand`
/// (<https://hl7.org/fhir/R4/valueset-operation-expand.html>).
pub const EXPAND: &str = "ValueSet/$expand";

/// `CodeSystem/$subsumes`
/// (<https://hl7.org/fhir/R4/codesystem-operation-subsumes.html>).
pub const SUBSUMES: &str = "CodeSystem/$subsumes";

/// The `CodeSystem` search by canonical URL that asks only for the count of
/// matches (<https://hl7.org/fhir/R4/search.html#summary>).
pub const CODE_SYSTEM_SEARCH: &str = "CodeSystem?_summary=count";

/// The `ConceptMap` search by canonical URL that asks only for the count of
/// matches (<https://hl7.org/fhir/R4/search.html#summary>).
pub const CONCEPT_MAP_SEARCH: &str = "ConceptMap?_summary=count";

/// The `NamingSystem` search for the code systems registered under a unique id
/// that asks only for the count of matches
/// (<https://hl7.org/fhir/R4/namingsystem.html#search>).
pub const CODE_SYSTEM_REGISTRY_SEARCH: &str = "NamingSystem?kind=codesystem&_summary=count";

/// The `NamingSystem` search for the identifier systems registered under a
/// unique id (<https://hl7.org/fhir/R4/namingsystem.html#search>).
pub const NAMING_SYSTEM_SEARCH: &str = "NamingSystem?kind=identifier";

/// The `NamingSystem` search for the code systems registered under a unique id
/// (<https://hl7.org/fhir/R4/namingsystem.html#search>).
pub const CODE_SYSTEM_NAME_SEARCH: &str = "NamingSystem?kind=codesystem";

/// The `ValueSet` search that lists a server's value sets a page at a time
/// (<https://hl7.org/fhir/R4/valueset.html#search>).
pub const VALUE_SET_SEARCH: &str = "ValueSet?_elements";
