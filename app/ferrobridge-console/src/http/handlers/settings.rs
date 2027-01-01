// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The bridge's settings: General, Users and roles, Notifications and
//! Logging.
//!
//! Each tab but Users draws one runtime settings register of the bridge
//! (`GET /operator/registers/{register}`) with what the configuration file
//! sets beside it, and saves the whole document back with the version it
//! read in `If-Match`, so a save over a newer version is refused. The
//! bridge records each save in its audit trail. Users and roles lists who
//! signed in (`GET /operator/operators`). A bridge without a state store
//! keeps no register, and the page says so. No specification governs these
//! pages: our own design.

use ferrobridge_operator_api::notifications::TestSent;
use ferrobridge_operator_api::operators::Operators;
use ferrobridge_operator_api::problem::Problem;
use ferrobridge_operator_api::registers::{
    Events, General, GeneralFile, Lanes, Level, Logging, LoggingFile, Notifications,
    NotificationsFile, RegisterVersion,
};
use http::{Method, StatusCode};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::bridge::{AccessToken, Bridge, BridgeError, Upload};
use crate::http::handlers::{filter_word, refused};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::operator::OperatorToken;

/// The `general` document as the form sends it.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct GeneralInput {
    /// The version the page read.
    #[validate(required)]
    pub version: i64,
    /// The name the bridge is shown by; none for the product's own.
    #[validate(max_length(80))]
    pub display_name: Option<String>,
    /// Whether the FHIR facade takes work.
    #[validate(required)]
    pub facade: bool,
    /// Whether the HL7 v2 face takes work.
    #[validate(required)]
    pub hl7v2: bool,
    /// Whether the change-feed followers take work.
    #[validate(required)]
    pub change_feed: bool,
}

/// The `notifications` document as the form sends it.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each field is one event's switch the form sends"
)]
pub struct NotificationsInput {
    /// The version the page read.
    #[validate(required)]
    pub version: i64,
    /// Whether a mapping that refuses many records is told.
    #[validate(required)]
    pub mapping_refusals: bool,
    /// Whether a parked event or item is told.
    #[validate(required)]
    pub parked: bool,
    /// Whether an ETL run that ended with refusals is told.
    #[validate(required)]
    pub run_refusals: bool,
    /// Whether a connection that went down is told.
    #[validate(required)]
    pub connection_down: bool,
    /// Whether a refused message after which a withdrawn result can still stand is told.
    #[validate(required)]
    pub withdrawal_refused: bool,
    /// The addresses each message is mailed to.
    #[validate(max_items(20))]
    pub email: Vec<String>,
    /// The URL each message is posted to; none posts nothing.
    #[validate(max_length(2000))]
    pub webhook: Option<String>,
}

/// The `logging` document as the form sends it.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct LoggingInput {
    /// The version the page read.
    #[validate(required)]
    pub version: i64,
    /// The level as the register names it; none for the file's filter
    /// alone.
    #[validate(max_length(10))]
    pub level: Option<String>,
}

/// The version of the register `name` in force, `None` on a bridge that
/// keeps no register, which answers `409`.
///
/// # Errors
/// Returns the [`BridgeError`] of any other refusal.
async fn register<D: DeserializeOwned, F: DeserializeOwned>(
    bridge: &Bridge,
    token: &AccessToken,
    name: &str,
) -> Result<Option<RegisterVersion<D, F>>, BridgeError> {
    match bridge
        .read::<RegisterVersion<D, F>>(token, &["operator", "registers", name], &[])
        .await
    {
        Ok(version) => Ok(Some(version)),
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::CONFLICT => Ok(None),
        Err(error) => Err(error),
    }
}

/// `GET /settings`: the General tab.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn general(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let register = register::<General, GeneralFile>(&bridge, &token, "general")
        .await
        .map_err(|error| refused(&error))?;
    Ok(inertia::render("Settings/General", props! { register => register }).into_response())
}

/// `GET /settings/notifications`: the Notifications tab.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn notifications(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let register = register::<Notifications, NotificationsFile>(&bridge, &token, "notifications")
        .await
        .map_err(|error| refused(&error))?;
    Ok(inertia::render("Settings/Notifications", props! { register => register }).into_response())
}

/// `GET /settings/logging`: the Logging tab.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn logging(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let register = register::<Logging, LoggingFile>(&bridge, &token, "logging")
        .await
        .map_err(|error| refused(&error))?;
    Ok(inertia::render("Settings/Logging", props! { register => register }).into_response())
}

/// `GET /settings/users`: who signed in, the most recent first, with the
/// roles their token carried. A bridge that keeps no record lists no one.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn users(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let operators = bridge
        .read_kept::<Operators>(&token, &["operator", "operators"], &[])
        .await
        .map_err(|error| refused(&error))?
        .map(|operators| operators.operators);
    Ok(inertia::render("Settings/Users", props! { operators => operators }).into_response())
}

/// Commits `document` to the register `name` as the version after
/// `version`, and goes back with what the bridge answered: saved, a newer
/// version in force, or the rule it refused, named as `settings`.
///
/// # Errors
/// Fails with the rule the bridge refused as `settings`, and with the
/// status of any other refusal.
async fn commit<D: Serialize + Sync>(
    bridge: &Bridge,
    token: &AccessToken,
    name: &str,
    version: i64,
    document: &D,
) -> laravel::Result<Response> {
    let body = serde_json::to_vec(document)?;
    let headers = [("if-match", format!("\"{version}\""))];
    let upload = Upload {
        method: Method::PUT,
        segments: &["operator", "registers", name],
        query: &[],
        headers: &headers,
        body: Some(("application/json", body)),
    };
    let answered = bridge
        .upload_bytes(
            token,
            upload,
            &[StatusCode::BAD_REQUEST, StatusCode::PRECONDITION_FAILED],
        )
        .await
        .map_err(|error| refused(&error))?;
    let notice = match answered.status {
        StatusCode::PRECONDITION_FAILED => "settings-moved",
        StatusCode::BAD_REQUEST => {
            // NOTE: the bridge's detail names the register rule a value broke and never a
            // value, so the form can say which rule it was.
            if let Ok(Problem {
                detail: Some(said), ..
            }) = serde_json::from_slice::<Problem>(&answered.document)
            {
                invalid!(settings => said);
            }
            tracing::warn!("the bridge refused a register write with no rule named");
            return Err(laravel::abort(400));
        }
        _ => "settings-saved",
    };
    Ok(Redirect::back()
        .status(303)
        .with(NOTICE, notice)
        .into_response())
}

/// `PUT /settings/general`: saves the General tab.
///
/// # Errors
/// Fails with the rule the bridge refused as `settings`, and with the
/// status of any other refusal.
pub async fn save_general(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(input): Valid<GeneralInput>,
) -> laravel::Result<Response> {
    let document = General {
        display_name: input.display_name.unwrap_or_default().trim().to_owned(),
        lanes: Lanes {
            facade: input.facade,
            hl7v2: input.hl7v2,
            change_feed: input.change_feed,
        },
    };
    commit(&bridge, &token, "general", input.version, &document).await
}

/// `PUT /settings/notifications`: saves the Notifications tab.
///
/// # Errors
/// Fails with the rule the bridge refused as `settings`, and with the
/// status of any other refusal.
pub async fn save_notifications(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(input): Valid<NotificationsInput>,
) -> laravel::Result<Response> {
    let document = Notifications {
        events: Events {
            mapping_refusals: input.mapping_refusals,
            parked: input.parked,
            run_refusals: input.run_refusals,
            connection_down: input.connection_down,
            withdrawal_refused: input.withdrawal_refused,
        },
        email: input
            .email
            .iter()
            .map(|address| address.trim().to_owned())
            .filter(|address| !address.is_empty())
            .collect(),
        webhook: input
            .webhook
            .map(|webhook| webhook.trim().to_owned())
            .filter(|webhook| !webhook.is_empty()),
    };
    commit(&bridge, &token, "notifications", input.version, &document).await
}

/// `PUT /settings/logging`: saves the Logging tab.
///
/// # Errors
/// Fails with `422` for a level the register does not know, the rule the
/// bridge refused as `settings`, and the status of any other refusal.
pub async fn save_logging(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(input): Valid<LoggingInput>,
) -> laravel::Result<Response> {
    let document = Logging {
        level: filter_word::<Level>(input.level.as_deref())?,
    };
    commit(&bridge, &token, "logging", input.version, &document).await
}

/// `POST /settings/notifications/test`: sends a test message to every
/// destination the saved register names, and goes back with the outcome.
///
/// # Errors
/// Fails with the status of a refusal other than no destination or a
/// destination that did not take the message.
pub async fn test(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let upload = Upload {
        method: Method::POST,
        segments: &["operator", "notifications", "test"],
        query: &[],
        headers: &[],
        body: None,
    };
    let answered = bridge
        .upload_bytes(
            &token,
            upload,
            &[StatusCode::CONFLICT, StatusCode::BAD_GATEWAY],
        )
        .await
        .map_err(|error| refused(&error))?;
    let notice = match answered.status {
        StatusCode::CONFLICT => "test-nowhere",
        StatusCode::BAD_GATEWAY => "test-failed",
        _ => {
            serde_json::from_slice::<TestSent>(&answered.document).map_err(|_unread| {
                tracing::warn!("the bridge answered the notification test with no document");
                laravel::abort(503)
            })?;
            "test-sent"
        }
    };
    Ok(Redirect::back()
        .status(303)
        .with(NOTICE, notice)
        .into_response())
}
