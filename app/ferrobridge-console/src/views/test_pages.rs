// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The test pages' props: the targets a tab maps through, the saved test
//! cases of its direction, the sample a tab opened with, and what the last
//! run answered.
//!
//! A sample is synthetic: a template's generated example, a saved test
//! case or text the operator pasted, and a run commits and keeps nothing.
//! A sample and an answer travel as the JSON text the bridge sent, so the
//! page shows them in the bridge's own key order. No specification governs
//! the shape: our own design.

use ferrobridge_operator_api::samples::{DryRun, Outcome};
use ferrobridge_operator_api::test_cases::{Direction, Summary};
use serde::{Deserialize, Serialize};

/// The sample a tab opened with: a test case with its expected output, or
/// a template's example composition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sample {
    /// The test case, for a sample loaded from one.
    pub case: Option<String>,
    /// The template id or profile URL it maps through or is validated
    /// against.
    pub target: String,
    /// The sample, as JSON text.
    pub text: String,
    /// The output the test case expects, as JSON text.
    pub expected: Option<String>,
}

/// What a run answered, as the page draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "detail")]
pub enum Answer {
    /// The mapping gave its output: a `Bundle` or a composition.
    Mapped,
    /// The OMOP dry run's rows and refusals.
    DryRun(DryRun),
    /// The validation's `OperationOutcome`.
    Validated(Outcome),
    /// The mapping refused the sample, with its `OperationOutcome`.
    Refused(Outcome),
    /// The bridge cannot read the sample as the direction needs it.
    BadSample,
    /// The bridge serves no such operation, dry run or profile.
    NotServed,
}

/// The last run of a tab, left in the session for one page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ran {
    /// The direction it ran in.
    pub direction: Direction,
    /// The template id or profile URL.
    pub target: String,
    /// The test case it ran, for a run of a saved case.
    pub case: Option<String>,
    /// What it answered.
    pub answer: Answer,
    /// The output as the bridge sent it, as JSON text; `None` when the
    /// bridge answered no document.
    pub output: Option<String>,
    /// Whether the output equals the test case's expected output, for a
    /// run of a saved case, as the bridge compared them.
    pub matches: Option<bool>,
}

/// One test page: a tab of the four directions.
#[derive(Debug, Clone, Serialize)]
pub struct TestPage {
    /// The direction the tab runs.
    pub tab: Direction,
    /// The template ids, or for a validation the profile URLs, the tab
    /// offers.
    pub targets: Vec<String>,
    /// The saved test cases of the direction, newest first; `None` on a
    /// bridge that keeps none.
    pub cases: Option<Vec<Summary>>,
    /// The sample the tab opened with.
    pub sample: Option<Sample>,
    /// The template the tab was opened for, when it has no example
    /// composition.
    pub no_example: Option<String>,
    /// What the last run of this tab answered.
    pub ran: Option<Ran>,
}
