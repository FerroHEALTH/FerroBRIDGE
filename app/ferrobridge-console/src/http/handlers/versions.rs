// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The revisions of the mapping set: the list with one revision beside it,
//! its apply or roll back, its export, and the import of a set.
//!
//! `GET /versions` and `GET /versions/{revision}` read
//! `GET /operator/revisions` with the picked revision and its diff against
//! the running one. An apply posts to `POST /operator/revisions/{id}/apply`
//! with the running revision the page showed and the operator's reason; an
//! import posts the ZIP to `POST /operator/revisions/import`, then applies
//! it when the operator asked to. The bridge records each in its audit
//! trail. A bridge without a state store keeps no revisions, and the page
//! says so.
//!
//! Every route here sits behind the `signed_in` group of `crate::routes`.

use ferrobridge_operator_api::operator::LoadReport;
use ferrobridge_operator_api::revisions::{Revision, RevisionDiff, Revisions};
use http::{Method, StatusCode};
use laravel::http::UploadedFile;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::{Valid, ValidRequest};

use crate::bridge::{AccessToken, Answered, Bridge, BridgeError, REASON, Upload};
use crate::http::handlers::mappings::CHECK;
use crate::http::handlers::refused;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::mappings::{ChangedFile, Selected, VersionsPage};
use crate::views::operator::OperatorToken;

/// The media type of a mapping-set archive.
const ZIP: &str = "application/zip";

/// An apply of a revision, or a roll back to one.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Applying {
    /// Why, in one short line.
    #[validate(required, max_length(200))]
    pub reason: String,
    /// The revision that ran when the page was drawn; none when none ran.
    #[validate(max_length(20))]
    pub running: Option<String>,
}

/// An import of a mapping-set archive.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Importing {
    /// The ZIP.
    #[validate(required, extensions("zip"), max_kilobytes(16384))]
    pub archive: UploadedFile,
    /// Why, in one short line.
    #[validate(required, max_length(200))]
    pub reason: String,
    /// What follows the import: `record` keeps it for review, `apply` runs
    /// it when the set compiles with it.
    #[validate(required, one_of(["record", "apply"]))]
    pub after: String,
    /// The revision that ran when the page was drawn; none when none ran.
    #[validate(max_length(20))]
    pub running: Option<String>,
}

/// Every revision with the running one, `None` on a bridge that keeps no
/// revisions, which answers `409` with its not-configured problem.
///
/// # Errors
/// Returns the [`BridgeError`] of any other refusal.
pub async fn revisions(
    bridge: &Bridge,
    token: &AccessToken,
) -> Result<Option<Revisions>, BridgeError> {
    match bridge
        .read::<Revisions>(token, &["operator", "revisions"], &[])
        .await
    {
        Ok(revisions) => Ok(Some(revisions)),
        Err(BridgeError::Refused {
            status,
            problem: Some(problem),
        }) if status == StatusCode::CONFLICT && problem.ends_with("/not-configured") => Ok(None),
        Err(error) => Err(error),
    }
}

/// The revision number of the address.
///
/// # Errors
/// Fails with `404` for a path that is no revision number.
fn revision_id(request: &Request) -> laravel::Result<String> {
    request
        .route("revision")
        // NOTE: the bridge numbers its revisions, so other text names no revision and answers 404.
        .and_then(|id| id.parse::<u64>().ok())
        .map(|id| id.to_string())
        .or_abort(404)
}

/// `GET /versions` and `GET /versions/{revision}`: every revision, newest
/// first, with the one the address names, or the newest, beside the list.
///
/// # Errors
/// Fails with `404` for a path that is no revision number or a revision the
/// bridge does not hold, and with the status of a refused read.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let (bridge, token) = (&*bridge, &token);
    let picked = match request.route("revision") {
        Some(_) => Some(revision_id(&request)?),
        None => None,
    };
    let check = request
        .session()
        .ok()
        .and_then(|session| session.get::<LoadReport>(CHECK));
    let Some(listed) = revisions(bridge, token)
        .await
        .map_err(|error| refused(&error))?
    else {
        return Ok(inertia::render(
            "Versions/Index",
            props! { versions => None::<VersionsPage>, check => check },
        )
        .into_response());
    };
    let Some(id) = picked.or_else(|| listed.revisions.first().map(|revision| revision.id.clone()))
    else {
        let versions = VersionsPage {
            running: listed.running,
            revisions: listed.revisions,
            selected: None,
        };
        return Ok(inertia::render(
            "Versions/Index",
            props! { versions => versions, check => check },
        )
        .into_response());
    };
    let (one, differs) = (
        ["operator", "revisions", id.as_str()],
        ["operator", "revisions", id.as_str(), "diff"],
    );
    let (revision, diff) = tokio::try_join!(
        bridge.read::<Revision>(token, &one, &[]),
        bridge.read::<RevisionDiff>(token, &differs, &[]),
    )
    .map_err(|error| refused(&error))?;
    let selected = Selected {
        revision: revision.summary(),
        source: revision.source,
        changes: diff.files.iter().map(ChangedFile::from).collect(),
    };
    let versions = VersionsPage {
        running: listed.running,
        revisions: listed.revisions,
        selected: Some(selected),
    };
    Ok(inertia::render(
        "Versions/Index",
        props! { versions => versions, check => check },
    )
    .into_response())
}

/// `GET /versions/{revision}/export`: the revision's console files as the ZIP
/// the import takes, as a download.
///
/// # Errors
/// Fails with `404` for a path that is no revision number or a revision the
/// bridge does not hold, and with the status of a refused read.
pub async fn export(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let id = revision_id(&request)?;
    let archive = bridge
        .read_bytes(&token, &["operator", "revisions", &id, "export"], &[])
        .await
        .map_err(|error| refused(&error))?;
    Ok(archive
        .with_header("content-type", ZIP)
        .with_header(
            "content-disposition",
            format!("attachment; filename=\"ferrobridge-mappings-{id}.zip\""),
        )
        .with_header("cache-control", "no-store")
        .into_response())
}

/// The precondition of an apply over `running`: the running revision the
/// page showed, or none.
fn precondition(running: Option<&str>) -> (&'static str, String) {
    match running {
        Some(id) => ("if-match", format!("\"{id}\"")),
        None => ("if-none-match", String::from("*")),
    }
}

/// Applies revision `id` over `running` with `reason`.
async fn apply_revision(
    bridge: &Bridge,
    token: &AccessToken,
    id: &str,
    running: Option<&str>,
    reason: &str,
) -> Result<Answered<Option<LoadReport>>, BridgeError> {
    let headers = [precondition(running), (REASON, reason.trim().to_owned())];
    let upload = Upload {
        method: Method::POST,
        segments: &["operator", "revisions", id, "apply"],
        query: &[],
        headers: &headers,
        body: None,
    };
    bridge
        .upload(token, upload, &[StatusCode::UNPROCESSABLE_ENTITY])
        .await
}

/// The answer to an apply: the recorded revision with a notice, back with
/// the report when the set does not compile, and back with a notice when
/// another revision runs since the page was drawn.
fn applied(
    answered: Result<Answered<Option<LoadReport>>, BridgeError>,
    done: &'static str,
) -> laravel::Result<Response> {
    match answered {
        Ok(answered) if answered.status == StatusCode::UNPROCESSABLE_ENTITY => Ok(Redirect::back()
            .status(303)
            .with(NOTICE, "revision-refused")
            .with(CHECK, answered.document)
            .into_response()),
        Ok(answered) => {
            let to = answered
                .etag
                .filter(|id| id.parse::<u64>().is_ok())
                .map_or_else(|| String::from("/versions"), |id| format!("/versions/{id}"));
            Ok(Redirect::to(to)
                .status(303)
                .with(NOTICE, done)
                .into_response())
        }
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::PRECONDITION_FAILED => {
            Ok(Redirect::back()
                .status(303)
                .with(NOTICE, "revision-moved")
                .into_response())
        }
        Err(error) => Err(refused(&error)),
    }
}

/// `POST /versions/{revision}/apply`: runs the revision's files when the
/// set compiles with them, recorded as a new revision.
///
/// # Errors
/// Fails with `404` for a path that is no revision number, and with the
/// status of a refusal.
pub async fn apply(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    applying: ValidRequest<Applying>,
) -> laravel::Result<Response> {
    let (applying, request) = applying.into_parts();
    let id = revision_id(&request)?;
    let answered = apply_revision(
        &bridge,
        &token,
        &id,
        applying.running.as_deref(),
        &applying.reason,
    )
    .await;
    applied(answered, "revision-applied")
}

/// `POST /versions/import`: checks the ZIP against the running set and
/// records it as a revision, then applies it when the operator asked to.
///
/// # Errors
/// Fails with `422` for an upload that cannot be read, and with the status
/// of a refusal.
pub async fn import(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(importing): Valid<Importing>,
) -> laravel::Result<Response> {
    let archive = importing.archive.bytes().await.map_err(|_unread| {
        tracing::warn!("an uploaded archive could not be read");
        laravel::abort(422)
    })?;
    let headers = [(REASON, importing.reason.trim().to_owned())];
    let upload = Upload {
        method: Method::POST,
        segments: &["operator", "revisions", "import"],
        query: &[],
        headers: &headers,
        body: Some((ZIP, archive)),
    };
    let imported = match bridge
        .upload::<LoadReport>(&token, upload, &[StatusCode::UNPROCESSABLE_ENTITY])
        .await
    {
        Ok(answered) if answered.status == StatusCode::UNPROCESSABLE_ENTITY => {
            return Ok(Redirect::back()
                .status(303)
                .with(NOTICE, "import-refused")
                .with(CHECK, answered.document)
                .into_response());
        }
        Ok(answered) => answered,
        Err(error) => return Err(refused(&error)),
    };
    let Some(id) = imported.etag.filter(|id| id.parse::<u64>().is_ok()) else {
        return Ok(Redirect::to("/versions")
            .status(303)
            .with(NOTICE, "set-imported")
            .into_response());
    };
    if importing.after == "apply" {
        let answered = apply_revision(
            &bridge,
            &token,
            &id,
            importing.running.as_deref(),
            &importing.reason,
        )
        .await;
        return applied(answered, "set-imported-applied");
    }
    Ok(Redirect::to(format!("/versions/{id}"))
        .status(303)
        .with(NOTICE, "set-imported")
        .into_response())
}
