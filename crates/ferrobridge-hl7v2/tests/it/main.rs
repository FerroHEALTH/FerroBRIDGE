// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Integration tests: MSH-18 decoding, parsing against the generated
//! structures, the acknowledgment on the wire over MLLP, the MLLP sender, and
//! the v2-to-FHIR `ConceptMap` interpreter over the vendored package, alone
//! and with the crate's shipped supplements over it.

#![allow(
    clippy::panic_in_result_fn,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test assertions"
)]

mod admission;
mod condition;
mod corpus;
mod decode;
mod documents;
mod e2e;
mod fixtures;
mod grouping;
mod map;
mod parse;
mod refusals;
mod report;
mod sender;
mod supplement;
mod support;
mod tables;
mod text_values;
mod tls;
mod tls_sender;
mod untranslated;
mod vaccination;
mod wire;
mod write;
