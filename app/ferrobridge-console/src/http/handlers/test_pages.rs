// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The test pages: a mapping or a validation run on a synthetic sample, in
//! one of four directions, and a run saved as a test case.
//!
//! `GET /test` and `GET /test/{tab}` read the targets the tab offers (the
//! templates of `GET /operator/templates` that a context or an OMOCL file
//! maps, or the profiles the contexts of `GET /operator/state` write), the
//! saved test cases of `GET /operator/test-cases`, and the sample the tab
//! opens with: a case of `GET /operator/test-cases/{id}` or a template's
//! example of `GET /operator/templates/{id}/example`. `POST /test/run`
//! posts the sample to the direct form of `$tofhir` or `$toopenehr`, to
//! `POST /operator/omop/transform` or to `POST /operator/validate`, or runs
//! a saved case with `POST /operator/test-cases/{id}/run`; each writes and
//! commits nothing. `POST /test/cases` saves the sample with its output as
//! a test case, and `DELETE /test/{tab}/cases/{case}` removes one with
//! `DELETE /operator/test-cases/{id}`. The HL7 v2 to FHIR tab is
//! `test_hl7v2`. No specification governs the
//! console's pages: our own design.

use ferrobridge_operator_api::operator::EngineState;
use ferrobridge_operator_api::samples::{DryRun, Outcome};
use ferrobridge_operator_api::templates::{OperationalTemplate, TemplateState};
use ferrobridge_operator_api::test_cases::{Direction, Summary, TestCases, Write};
use http::{Method, StatusCode};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::Valid;
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::bridge::{AccessToken, Bridge, BridgeError, Upload};
use crate::http::handlers::{Empty, filter_word, refused};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::operator::OperatorToken;
use crate::views::test_pages::{Answer, Ran, Sample, TestPage};

/// The session key of the run a tab shows once.
pub const RAN: &str = "ran";

/// The media type of a canonical or a FLAT composition the direct form of
/// `$tofhir` reads (FHIRconnect `engine/rest-api.adoc`, Direct payload
/// invocation).
const OPENEHR_JSON: &str = "application/openehr+json";

/// The FHIR JSON media type (FHIR R4 `http.html#mime-type`).
const FHIR_JSON: &str = "application/fhir+json";

/// The statuses whose answer a tab draws: a sample the bridge cannot read
/// or a mapping that refused it, and an operation the bridge does not serve.
const DRAWN: [StatusCode; 3] = [
    StatusCode::BAD_REQUEST,
    StatusCode::NOT_FOUND,
    StatusCode::UNPROCESSABLE_ENTITY,
];

/// The sample a tab opens with, from the address.
#[laravel::query]
#[derive(Debug)]
pub struct TestQuery {
    /// A saved test case of the tab's direction, by id.
    pub case: Option<String>,
    /// A template whose example composition the tab opens with.
    pub template: Option<String>,
}

/// A sample to run.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Running {
    /// The direction, as the operator API spells it.
    #[validate(required, max_length(16))]
    pub direction: String,
    /// The template id, or the profile URL of a validation.
    #[validate(required, max_length(512))]
    pub target: String,
    /// The sample, as JSON text.
    #[validate(required, max_length(1_048_576))]
    pub sample: String,
    /// The saved test case to run instead of the sample.
    #[validate(max_length(64))]
    pub case: Option<String>,
    /// The serialization `$toopenehr` answers: `canonical` or `flat`.
    #[validate(max_length(16))]
    pub format: Option<String>,
}

/// A run to keep as a test case.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Keeping {
    /// The name the list shows it by.
    #[validate(required, max_length(200))]
    pub name: String,
    /// The direction, as the operator API spells it.
    #[validate(required, max_length(16))]
    pub direction: String,
    /// The template id, or the profile URL of a validation.
    #[validate(required, max_length(512))]
    pub target: String,
    /// The sample, as JSON text.
    #[validate(required, max_length(1_048_576))]
    pub sample: String,
    /// The output the sample gave, as JSON text.
    #[validate(required, max_length(1_048_576))]
    pub expected: String,
}

/// A saved test case as the page reads it: the sample and the expected
/// output kept as the JSON text the bridge sent.
#[derive(Debug, Deserialize)]
struct StoredCase {
    direction: Direction,
    target: String,
    sample: Box<RawValue>,
    expected: Box<RawValue>,
}

/// What a run of a saved case answered, its output kept as the JSON text
/// the bridge sent.
#[derive(Debug, Deserialize)]
struct CaseRun {
    output: Box<RawValue>,
    matches: bool,
}

/// The address of the tab of `direction`.
fn tab_path(direction: Direction) -> String {
    match direction {
        Direction::ToFhir => String::from("/test"),
        other => format!("/test/{}", other.as_str()),
    }
}

/// The direction `word` names.
///
/// # Errors
/// Fails with `422` for a word that names no direction.
fn direction_of(word: &str) -> laravel::Result<Direction> {
    filter_word::<Direction>(Some(word))?.or_abort(422)
}

/// Whether `id` can be a test case id the bridge minted, so it may stand
/// in an address.
fn is_case_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The template ids, or for a validation the profile URLs, the tab of
/// `direction` offers.
async fn targets(
    bridge: &Bridge,
    token: &AccessToken,
    direction: Direction,
) -> Result<Vec<String>, BridgeError> {
    if direction == Direction::Validate {
        let state: EngineState = bridge.read(token, &["operator", "state"], &[]).await?;
        let mut profiles: Vec<String> = state
            .contexts
            .into_iter()
            .map(|program| program.profile)
            .collect();
        profiles.sort();
        profiles.dedup();
        return Ok(profiles);
    }
    let templates: Vec<OperationalTemplate> =
        bridge.read(token, &["operator", "templates"], &[]).await?;
    Ok(templates
        .into_iter()
        .filter(|template| {
            template.state != TemplateState::Unavailable
                && if direction == Direction::ToOmop {
                    !template.mappings.is_empty()
                } else {
                    !template.contexts.is_empty()
                }
        })
        .map(|template| template.id)
        .collect())
}

/// The saved test cases of `direction`, newest first; `None` on a bridge
/// that keeps none, which answers `409`.
async fn cases(
    bridge: &Bridge,
    token: &AccessToken,
    direction: Direction,
) -> Result<Option<Vec<Summary>>, BridgeError> {
    match bridge
        .read::<TestCases>(token, &["operator", "test-cases"], &[])
        .await
    {
        Ok(listed) => Ok(Some(
            listed
                .cases
                .into_iter()
                .filter(|case| case.direction == direction)
                .collect(),
        )),
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::CONFLICT => Ok(None),
        Err(error) => Err(error),
    }
}

/// `GET /test` and `GET /test/{tab}`: one tab, with the sample the address
/// names and the last run of the tab.
///
/// # Errors
/// Fails with `404` for a tab, a test case or a template the bridge does
/// not offer here, and with the status of a refused read.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let tab = match request.route("tab") {
        None => Direction::ToFhir,
        Some(word) => match filter_word::<Direction>(Some(word)) {
            Ok(Some(direction)) if direction != Direction::ToFhir => direction,
            _ => return Err(laravel::abort(404)),
        },
    };
    let query: TestQuery = request.query().await?;
    let (targets, cases) =
        tokio::try_join!(targets(&bridge, &token, tab), cases(&bridge, &token, tab))
            .map_err(|error| refused(&error))?;
    let mut no_example = None;
    let sample = if let Some(case) = query.case.filter(|case| !case.is_empty()) {
        let listed = cases
            .as_deref()
            .is_some_and(|listed| listed.iter().any(|each| each.id == case));
        if !listed || !is_case_id(&case) {
            return Err(laravel::abort(404));
        }
        let stored: StoredCase = bridge
            .read(&token, &["operator", "test-cases", &case], &[])
            .await
            .map_err(|error| refused(&error))?;
        if stored.direction != tab {
            return Err(laravel::abort(404));
        }
        Some(Sample {
            case: Some(case),
            target: stored.target,
            text: stored.sample.get().to_owned(),
            expected: Some(stored.expected.get().to_owned()),
        })
    } else if let Some(template) = query.template.filter(|template| !template.is_empty()) {
        if !matches!(tab, Direction::ToFhir | Direction::ToOmop) || !targets.contains(&template) {
            return Err(laravel::abort(404));
        }
        match bridge
            .read_bytes(
                &token,
                &["operator", "templates", &template, "example"],
                &[],
            )
            .await
        {
            Ok(example) => Some(Sample {
                case: None,
                text: String::from_utf8(example).map_err(|_not_text| laravel::abort(503))?,
                target: template,
                expected: None,
            }),
            Err(BridgeError::Refused { status, .. })
                if status == StatusCode::UNPROCESSABLE_ENTITY =>
            {
                no_example = Some(template);
                None
            }
            Err(error) => return Err(refused(&error)),
        }
    } else {
        None
    };
    let ran = request
        .session()
        .ok()
        .and_then(|session| session.get::<Ran>(RAN))
        .filter(|ran| ran.direction == tab);
    let page = TestPage {
        tab,
        targets,
        cases,
        sample,
        no_example,
        ran,
    };
    Ok(inertia::render("Test/Show", props! { test => page }).into_response())
}

/// What the bridge's answer to a run in `direction` with `status` is, with
/// its document as JSON text when it sent one.
///
/// # Errors
/// Fails with `503` for an answer the console cannot read.
fn answered(
    direction: Direction,
    status: StatusCode,
    body: Vec<u8>,
) -> laravel::Result<(Answer, Option<String>)> {
    let unreadable = |_error| {
        tracing::warn!(
            direction = direction.as_str(),
            "a test run answered a document the console cannot read"
        );
        laravel::abort(503)
    };
    // NOTE: FHIR R4 `operationoutcome.html`: a mapping that refuses answers an OperationOutcome,
    // which a run of a saved case gives as its output with 200.
    let outcome = serde_json::from_slice::<Outcome>(&body)
        .ok()
        .filter(|outcome| outcome.resource_type == "OperationOutcome");
    if status == StatusCode::NOT_FOUND {
        return Ok((Answer::NotServed, None));
    }
    if !status.is_success() {
        return Ok(match outcome {
            Some(outcome) => (
                Answer::Refused(outcome),
                Some(String::from_utf8(body).map_err(|_not_text| laravel::abort(503))?),
            ),
            None => (Answer::BadSample, None),
        });
    }
    let answer = match direction {
        Direction::ToFhir | Direction::ToOpenehr => outcome.map_or(Answer::Mapped, Answer::Refused),
        Direction::ToOmop => {
            Answer::DryRun(serde_json::from_slice::<DryRun>(&body).map_err(unreadable)?)
        }
        Direction::Validate => {
            Answer::Validated(serde_json::from_slice::<Outcome>(&body).map_err(unreadable)?)
        }
    };
    let text = String::from_utf8(body).map_err(|_not_text| laravel::abort(503))?;
    Ok((answer, Some(text)))
}

/// `POST /test/run`: runs the sample, or a saved test case, and goes back
/// to the tab with what the bridge answered; nothing is kept or committed.
///
/// # Errors
/// Fails with `422` for a direction, a format or a test case id the bridge
/// does not take, and with the status of a refusal the tab does not draw.
pub async fn run(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(running): Valid<Running>,
) -> laravel::Result<Response> {
    let direction = direction_of(&running.direction)?;
    let case = running.case.filter(|case| !case.is_empty());
    let (answer, output, matches) = if let Some(ref case) = case {
        if !is_case_id(case) {
            return Err(laravel::abort(422));
        }
        let ran: CaseRun = bridge
            .send(
                Method::POST,
                &token,
                &["operator", "test-cases", case, "run"],
                &Empty {},
            )
            .await
            .map_err(|error| refused(&error))?;
        let body = ran.output.get().as_bytes().to_vec();
        let (answer, output) = answered(direction, StatusCode::OK, body)?;
        (answer, output, Some(ran.matches))
    } else {
        let format = match running.format.as_deref() {
            None | Some("canonical") => "canonical",
            Some("flat") => "flat",
            Some(_) => return Err(laravel::abort(422)),
        };
        let target = running.target.clone();
        let (segments, query, media_type): (&[&str], Vec<(&str, String)>, &'static str) =
            match direction {
                Direction::ToFhir => (
                    &["fhir", "tofhir"],
                    vec![("templateId", target)],
                    OPENEHR_JSON,
                ),
                Direction::ToOpenehr => (
                    &["fhir", "toopenehr"],
                    vec![("templateId", target), ("format", String::from(format))],
                    FHIR_JSON,
                ),
                Direction::ToOmop => (
                    &["operator", "omop", "transform"],
                    Vec::new(),
                    "application/json",
                ),
                Direction::Validate => (
                    &["operator", "validate"],
                    vec![("profile", target)],
                    FHIR_JSON,
                ),
            };
        let upload = Upload {
            method: Method::POST,
            segments,
            query: &query,
            headers: &[],
            body: Some((media_type, running.sample.into_bytes())),
        };
        let sent = bridge
            .upload_bytes(&token, upload, &DRAWN)
            .await
            .map_err(|error| refused(&error))?;
        let (answer, output) = answered(direction, sent.status, sent.document)?;
        (answer, output, None)
    };
    let ran = Ran {
        direction,
        target: running.target,
        case,
        answer,
        output,
        matches,
    };
    Ok(Redirect::back().status(303).with(RAN, ran).into_response())
}

/// The JSON `text` holds, for a test case's sample or expected output.
///
/// # Errors
/// Fails with `422` for text that is no JSON.
#[expect(
    clippy::disallowed_types,
    reason = "a test case carries its sample and expected output as JSON of any shape, the operator API's own seam"
)]
fn json_of(text: &str) -> laravel::Result<serde_json::Value> {
    serde_json::from_str(text).map_err(|_not_json| laravel::abort(422))
}

/// `POST /test/cases`: saves the sample with the output it gave as a test
/// case and opens the tab on it.
///
/// # Errors
/// Fails with `422` for a direction the bridge does not take or a sample or
/// output that is no JSON, and with the status of a refusal.
pub async fn keep(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(keeping): Valid<Keeping>,
) -> laravel::Result<Response> {
    let direction = direction_of(&keeping.direction)?;
    let write = Write {
        name: keeping.name,
        direction,
        target: keeping.target,
        sample: json_of(&keeping.sample)?,
        expected: json_of(&keeping.expected)?,
    };
    match bridge
        .send::<_, Summary>(Method::POST, &token, &["operator", "test-cases"], &write)
        .await
    {
        Ok(saved) => Ok(
            Redirect::to(format!("{}?case={}", tab_path(direction), saved.id))
                .status(303)
                .with(NOTICE, "test-case-saved")
                .into_response(),
        ),
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::CONFLICT => {
            Ok(Redirect::back()
                .status(303)
                .with(NOTICE, "test-cases-off")
                .into_response())
        }
        Err(error) => Err(refused(&error)),
    }
}

/// `DELETE /test/{tab}/cases/{case}`: removes a saved test case and opens
/// its tab afresh.
///
/// # Errors
/// Fails with `404` for a tab or a test case id the bridge does not offer
/// here, and with the status of a refusal.
pub async fn remove(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let Ok(Some(direction)) = filter_word::<Direction>(request.route("tab")) else {
        return Err(laravel::abort(404));
    };
    let case = request
        .route("case")
        .filter(|case| is_case_id(case))
        .or_abort(404)?;
    let notice = match bridge
        .send_empty(
            Method::DELETE,
            &token,
            &["operator", "test-cases", case],
            &Empty {},
        )
        .await
    {
        Ok(()) => "test-case-removed",
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::NOT_FOUND => {
            "test-case-gone"
        }
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::CONFLICT => {
            "test-cases-off"
        }
        Err(error) => return Err(refused(&error)),
    };
    Ok(Redirect::to(tab_path(direction))
        .status(303)
        .with(NOTICE, notice)
        .into_response())
}
