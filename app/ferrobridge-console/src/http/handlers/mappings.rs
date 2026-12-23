// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The mappings: the running set's tabs, one file's source, compiled
//! program and flow, the editor with its check and its save, and the reload.
//!
//! `GET /mappings` and its tabs read `GET /operator/mappings`, the last load
//! of `GET /operator/state` and the running revision. A file's pages read
//! its text from `GET /operator/mappings/{path}`, its program from
//! `GET /operator/programs/{path}` and its graph from
//! `GET /operator/programs/{path}/graph`. A check posts the draft to
//! `POST /operator/mappings/check` and writes nothing; a save puts it with
//! its reason and the digest it was opened at, and the bridge records it in
//! its audit trail. A provisioned file is read-only: the console offers no
//! edit of one and the editor refuses it.
//!
//! Every route here sits behind the `signed_in` group of `crate::routes`.

use ferrobridge_operator_api::operator::{EngineState, Listed, LoadReport, YAML, media_type};
use ferrobridge_operator_api::programs::{Graph, Program};
use http::{Method, StatusCode};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::Valid;

use crate::bridge::{AccessToken, Bridge, BridgeError, REASON, Upload};
use crate::http::handlers::versions::revisions;
use crate::http::handlers::{Empty, refused};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::mappings::{
    Draft, Load, MappingFlow, MappingProgram, MappingSource, MappingsPage, Tab,
};
use crate::views::operator::OperatorToken;

/// The session key of the report a check or a refused save leaves for the
/// editor.
pub const CHECK: &str = "check";

/// A draft to check against the running set.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Checking {
    /// The wire path the draft stands for.
    #[validate(required, max_length(512))]
    pub path: String,
    /// The draft's text.
    #[validate(required, max_length(1_048_576))]
    pub draft: String,
}

/// A draft to save as a console file of the running set.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Saving {
    /// The wire path the draft is saved at.
    #[validate(required, max_length(512))]
    pub path: String,
    /// The draft's text.
    #[validate(required, max_length(1_048_576))]
    pub draft: String,
    /// Why, in one short line.
    #[validate(required, max_length(200))]
    pub reason: String,
    /// The digest of the file the editor opened, none for a new file.
    #[validate(max_length(64))]
    pub sha256: Option<String>,
}

/// Whether `path` is a wire path of a mapping file: under a mapping root,
/// with the extension of its root, and with no empty, `.` or `..` step.
#[must_use]
pub fn is_wire_path(path: &str) -> bool {
    media_type(path).is_some()
        && path
            .split('/')
            .all(|step| !step.is_empty() && step != "." && step != "..")
}

/// The wire path of the address.
///
/// # Errors
/// Fails with `404` for a path that names no mapping file.
fn wire_path(request: &Request) -> laravel::Result<String> {
    request
        .route("path")
        .filter(|path| is_wire_path(path))
        .map(str::to_owned)
        .or_abort(404)
}

/// The address of `path` under `segments`, each step its own segment.
fn under<'a>(segments: &[&'a str], path: &'a str) -> Vec<&'a str> {
    segments.iter().copied().chain(path.split('/')).collect()
}

/// Every mapping file of the running set.
async fn listing(bridge: &Bridge, token: &AccessToken) -> Result<Vec<Listed>, BridgeError> {
    bridge.read(token, &["operator", "mappings"], &[]).await
}

/// The file at `path` as the listing names it.
///
/// # Errors
/// Fails with the status of a refused read, and with `404` for a path the
/// listing does not hold.
async fn listed(bridge: &Bridge, token: &AccessToken, path: &str) -> laravel::Result<Listed> {
    listing(bridge, token)
        .await
        .map_err(|error| refused(&error))?
        .into_iter()
        .find(|file| file.path == path)
        .or_abort(404)
}

/// The text of `bytes`, a mapping file the bridge served.
///
/// # Errors
/// Fails with `503` for a file that is no UTF-8 text.
fn utf8(bytes: Vec<u8>) -> laravel::Result<String> {
    String::from_utf8(bytes).map_err(|_not_text| {
        tracing::warn!("a mapping file the bridge served is no UTF-8 text");
        laravel::abort(StatusCode::SERVICE_UNAVAILABLE)
    })
}

/// The text of the mapping file at `path`.
///
/// # Errors
/// Fails with the status of a refused read, and as [`utf8`] does.
async fn text(bridge: &Bridge, token: &AccessToken, path: &str) -> laravel::Result<String> {
    let bytes = bridge
        .read_bytes(token, &under(&["operator", "mappings"], path), &[])
        .await
        .map_err(|error| refused(&error))?;
    utf8(bytes)
}

/// The text of the mapping file at `path` with the digest of that very text,
/// both of one answer, so a save never names a digest the draft was not
/// started from.
///
/// # Errors
/// As [`text`], and with `503` for an answer that names no digest.
async fn opened(
    bridge: &Bridge,
    token: &AccessToken,
    path: &str,
) -> laravel::Result<(String, String)> {
    let read = Upload {
        method: Method::GET,
        segments: &under(&["operator", "mappings"], path),
        query: &[],
        headers: &[],
        body: None,
    };
    let answered = bridge
        .upload_bytes(token, read, &[])
        .await
        .map_err(|error| refused(&error))?;
    let digest = answered.etag.ok_or_else(|| {
        tracing::warn!("a mapping file the bridge served names no digest");
        laravel::abort(StatusCode::SERVICE_UNAVAILABLE)
    })?;
    Ok((utf8(answered.document)?, digest))
}

/// The running revision's id, `None` on a bridge that keeps no revisions.
async fn running(bridge: &Bridge, token: &AccessToken) -> laravel::Result<Option<String>> {
    Ok(revisions(bridge, token)
        .await
        .map_err(|error| refused(&error))?
        .and_then(|revisions| revisions.running))
}

/// `GET /mappings` and `GET /mappings/{tab}`: one tab over the running
/// set's files and its last load.
///
/// # Errors
/// Fails with `404` for an unknown tab, and with the status of a refused
/// read.
pub async fn index(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let tab = match request.route("tab") {
        None => Tab::Mappings,
        Some("omocl") => Tab::Omocl,
        Some("files") => Tab::Files,
        Some("diagnostics") => Tab::Diagnostics,
        Some(_) => return Err(laravel::abort(404)),
    };
    let (files, state, revision) = tokio::try_join!(
        async {
            listing(&bridge, &token)
                .await
                .map_err(|error| refused(&error))
        },
        async {
            bridge
                .read::<EngineState>(&token, &["operator", "state"], &[])
                .await
                .map_err(|error| refused(&error))
        },
        running(&bridge, &token),
    )?;
    let clean = !state.diagnostics.iter().any(|diagnostic| {
        diagnostic.severity() == openehr_mapping_core::diagnostic::Severity::Error
    });
    let page = MappingsPage {
        tab,
        files,
        load: Load {
            clean,
            counts: state.counts,
            diagnostics: state.diagnostics,
            revision,
        },
    };
    Ok(inertia::render("Mappings/Index", props! { mappings => page }).into_response())
}

/// `GET /mappings/source/{path}`: one file's text with its facts and
/// diagnostics.
///
/// # Errors
/// Fails with `404` for a path that names no file of the set, and with the
/// status of a refused read.
pub async fn source(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let path = wire_path(&request)?;
    let (file, source, revision) = tokio::try_join!(
        listed(&bridge, &token, &path),
        text(&bridge, &token, &path),
        running(&bridge, &token),
    )?;
    let page = MappingSource {
        file,
        source,
        revision,
    };
    Ok(inertia::render("Mappings/Source", props! { mapping => page }).into_response())
}

/// `GET /mappings/program/{path}`: what the running load compiled one file
/// to, step by step.
///
/// # Errors
/// Fails with `404` for a path that names no file of the set, and with the
/// status of a refused read.
pub async fn program(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let path = wire_path(&request)?;
    let (file, program, revision) = tokio::try_join!(
        listed(&bridge, &token, &path),
        async {
            bridge
                .read_kept::<Program>(&token, &under(&["operator", "programs"], &path), &[])
                .await
                .map_err(|error| refused(&error))
        },
        running(&bridge, &token),
    )?;
    let page = MappingProgram {
        file,
        program,
        revision,
    };
    Ok(inertia::render("Mappings/Program", props! { mapping => page }).into_response())
}

/// `GET /mappings/flow/{path}`: one file's program as the graph the bridge
/// derives from it, from its source to its targets.
///
/// # Errors
/// Fails with `404` for a path that names no file of the set, and with the
/// status of a refused read.
pub async fn flow(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let path = wire_path(&request)?;
    let mut graph_at = under(&["operator", "programs"], &path);
    graph_at.push("graph");
    let (file, graph) = tokio::try_join!(listed(&bridge, &token, &path), async {
        bridge
            .read_kept::<Graph>(&token, &graph_at, &[])
            .await
            .map_err(|error| refused(&error))
    },)?;
    let page = MappingFlow { file, graph };
    Ok(inertia::render("Mappings/Flow", props! { mapping => page }).into_response())
}

/// The report a check or a refused save left for the editor.
fn checked(request: &Request) -> Option<LoadReport> {
    request
        .session()
        .ok()
        .and_then(|session| session.get::<LoadReport>(CHECK))
}

/// `GET /mappings/edit/{path}`: the editor over a console file's text, with
/// the digest of that text as the one a save replaces.
///
/// # Errors
/// Fails with `404` for a path that names no file of the set, with `403`
/// for a provisioned file, and with the status of a refused read.
pub async fn edit(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let path = wire_path(&request)?;
    let (mut file, (source, digest)) = tokio::try_join!(
        listed(&bridge, &token, &path),
        opened(&bridge, &token, &path),
    )?;
    if file.read_only {
        return Err(laravel::abort(403));
    }
    file.sha256 = digest;
    let draft = Draft {
        file: Some(file),
        source,
        check: checked(&request),
    };
    Ok(inertia::render("Mappings/Edit", props! { draft => draft }).into_response())
}

/// `GET /mappings/new`: the editor over an empty draft at a path the
/// operator names.
pub async fn create(request: Request) -> Response {
    let draft = Draft {
        file: None,
        source: String::new(),
        check: checked(&request),
    };
    inertia::render("Mappings/Edit", props! { draft => draft }).into_response()
}

/// `POST /mappings/check`: checks the draft against the running set and
/// goes back to the editor with the report; nothing is written.
///
/// # Errors
/// Fails with `422` for a path that names no mapping file, and with the
/// status of a refusal.
pub async fn check(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(checking): Valid<Checking>,
) -> laravel::Result<Response> {
    if !is_wire_path(&checking.path) {
        return Err(laravel::abort(422));
    }
    let upload = Upload {
        method: Method::POST,
        segments: &["operator", "mappings", "check"],
        query: &[("path", checking.path)],
        headers: &[],
        body: Some((YAML, checking.draft.into_bytes())),
    };
    let report = bridge
        .upload::<LoadReport>(&token, upload, &[])
        .await
        .map_err(|error| refused(&error))?
        .document;
    Ok(Redirect::back()
        .status(303)
        .with(CHECK, report)
        .into_response())
}

/// `POST /mappings/save`: saves the draft as the console file at its path
/// with the operator's reason, then shows the file.
///
/// A draft the set does not compile with goes back to the editor with its
/// report. A file that changed since the draft was started goes back to it
/// too, where the page shows the newest text beside the draft, and a new file
/// at a path that holds one goes back with a notice.
///
/// # Errors
/// Fails with `422` for a path that names no mapping file, and with the
/// status of any other refusal, such as `409` for a provisioned path.
pub async fn save(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(saving): Valid<Saving>,
) -> laravel::Result<Response> {
    if !is_wire_path(&saving.path) {
        return Err(laravel::abort(422));
    }
    let edits = saving.sha256.is_some();
    let precondition = match saving.sha256 {
        Some(digest) => ("if-match", format!("\"{digest}\"")),
        None => ("if-none-match", String::from("*")),
    };
    let headers = [precondition, (REASON, saving.reason.trim().to_owned())];
    let segments = under(&["operator", "mappings"], &saving.path);
    let upload = Upload {
        method: Method::PUT,
        segments: &segments,
        query: &[],
        headers: &headers,
        body: Some((YAML, saving.draft.into_bytes())),
    };
    match bridge
        .upload::<Option<LoadReport>>(&token, upload, &[StatusCode::UNPROCESSABLE_ENTITY])
        .await
    {
        Ok(answered) if answered.status == StatusCode::UNPROCESSABLE_ENTITY => Ok(Redirect::back()
            .status(303)
            .with(NOTICE, "mapping-refused")
            .with(CHECK, answered.document)
            .into_response()),
        Ok(_saved) => Ok(Redirect::to(format!("/mappings/source/{}", saving.path))
            .status(303)
            .with(NOTICE, "mapping-saved")
            .into_response()),
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::PRECONDITION_FAILED => {
            let back = Redirect::back().status(303);
            // The editor shows a file that changed beside the draft, so it needs no notice.
            Ok(if edits {
                back.into_response()
            } else {
                back.with(NOTICE, "mapping-exists").into_response()
            })
        }
        Err(error) => Err(refused(&error)),
    }
}

/// `POST /mappings/reload`: compiles the provisioned files and the running
/// revision again and swaps them in, then goes back with a notice.
///
/// # Errors
/// Fails with the status of a refusal other than a set that does not
/// compile.
pub async fn reload(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let notice = match bridge
        .send::<_, LoadReport>(Method::POST, &token, &["operator", "reload"], &Empty {})
        .await
    {
        Ok(_report) => "set-reloaded",
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::UNPROCESSABLE_ENTITY => {
            "set-refused"
        }
        Err(error) => return Err(refused(&error)),
    };
    Ok(Redirect::back()
        .status(303)
        .with(NOTICE, notice)
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::is_wire_path;

    #[test]
    fn a_wire_path_lies_under_a_root_with_its_extension_and_no_step_out() {
        assert!(is_wire_path("omocl/body_temperature.yml"));
        assert!(is_wire_path("fhirconnect/models/a.context.yaml"));
        for path in [
            "omocl/../secret.yml",
            "omocl//a.yml",
            "./omocl/a.yml",
            "other/a.yml",
            "fhirconnect/a.json",
        ] {
            assert!(!is_wire_path(path), "{path}");
        }
    }
}
