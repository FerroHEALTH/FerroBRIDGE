// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The templates: the operational templates the running set compiled
//! against.
//!
//! `GET /templates` reads `GET /operator/templates` and the listing of
//! `GET /operator/mappings`, which gives each context and OMOCL file that
//! names a template its page. Fetch from CDR is the mappings' reload
//! (`POST /mappings/reload`): a reload reads every template a context
//! names afresh.

use ferrobridge_operator_api::operator::Listed;
use ferrobridge_operator_api::templates::OperationalTemplate;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::http::handlers::refused;
use crate::views::operator::OperatorToken;
use crate::views::templates::Template;

/// `GET /templates`: every template of the running set, each with the
/// mapping files that name it.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn index(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let (templates, files) = tokio::try_join!(
        bridge.read::<Vec<OperationalTemplate>>(&token, &["operator", "templates"], &[]),
        bridge.read::<Vec<Listed>>(&token, &["operator", "mappings"], &[]),
    )
    .map_err(|error| refused(&error))?;
    let templates: Vec<Template> = templates
        .into_iter()
        .map(|template| Template::of(template, &files))
        .collect();
    Ok(inertia::render("Templates/Index", props! { templates => templates }).into_response())
}
