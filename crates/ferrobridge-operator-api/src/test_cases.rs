// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/test-cases`, one test case, the body that saves one and
//! what a run of one answers.
//!
//! A test case is a synthetic sample with the output a mapping or a profile
//! is expected to give for it, in one of four directions. Its `target` is the
//! template the sample is mapped through, or the profile it is validated
//! against. A run maps or validates the sample again and compares the output
//! with the expected one. No specification governs the operator surface: our
//! own design.

#![expect(
    clippy::disallowed_types,
    reason = "a test case carries its sample and its expected output as JSON of any shape"
)]

use serde::{Deserialize, Serialize};

/// The direction a test case runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    /// A composition to FHIR, `$tofhir`.
    ToFhir,
    /// FHIR to a composition, `$toopenehr`.
    ToOpenehr,
    /// A composition to OMOP CDM rows, the OMOCL dry run.
    ToOmop,
    /// A FHIR resource validated against a profile.
    Validate,
}

impl Direction {
    /// Returns the direction as the store and the API write it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ToFhir => "to-fhir",
            Self::ToOpenehr => "to-openehr",
            Self::ToOmop => "to-omop",
            Self::Validate => "validate",
        }
    }
}

/// The body that saves a test case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Write {
    /// The name the console lists it by.
    pub name: String,
    /// The direction.
    pub direction: Direction,
    /// The template id, or the profile URL of a validation.
    pub target: String,
    /// The synthetic sample.
    pub sample: serde_json::Value,
    /// The output the sample is expected to give.
    pub expected: serde_json::Value,
}

/// One test case as the listing names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    /// The id.
    pub id: String,
    /// The name.
    pub name: String,
    /// The direction.
    pub direction: Direction,
    /// The template id, or the profile URL of a validation.
    pub target: String,
    /// Who saved it: the subject of the operator's token.
    pub author: String,
    /// When, RFC 3339 UTC.
    pub created: String,
}

/// `GET /operator/test-cases`: every test case, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestCases {
    /// The test cases.
    pub cases: Vec<Summary>,
}

/// `GET /operator/test-cases/{id}`: one test case whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestCase {
    /// What the listing names.
    #[serde(flatten)]
    pub summary: Summary,
    /// The synthetic sample.
    pub sample: serde_json::Value,
    /// The output the sample is expected to give.
    pub expected: serde_json::Value,
}

/// `POST /operator/test-cases/{id}/run`: the output the sample gives now
/// and whether it is the expected one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    /// The output: the `Bundle`, the composition, the dry run or the
    /// `OperationOutcome`, or the `OperationOutcome` of a refused mapping.
    pub output: serde_json::Value,
    /// Whether the output equals the expected output.
    pub matches: bool,
}
