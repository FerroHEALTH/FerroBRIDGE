// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusals of the operator API, as a stub of the bridge answers them.
//!
//! Each is a pair of a status and a problem type that the book's problems
//! page names, so no stub leans on a refusal the bridge never sends.

use ferrobridge_operator_api::problem::{ABOUT_BLANK, BASE, MEDIA_TYPE};
use wiremock::ResponseTemplate;

/// The book's page of problem types, one row for each with its status.
const PAGE: &str = include_str!("../../../website/book/src/operate/problems.md");

/// Returns the refusal the bridge answers with `status` and the problem type
/// `slug`, or `about:blank` for a status that says all there is to say.
///
/// # Panics
///
/// Panics for a pair the book's page does not name.
#[must_use]
pub fn refusal(status: u16, slug: &str) -> ResponseTemplate {
    let kind = if slug == ABOUT_BLANK {
        slug.to_owned()
    } else {
        let row = format!("| [`{slug}`](#{slug}) | `{status}` |");
        assert!(PAGE.contains(&row), "the bridge answers no {status} {slug}");
        format!("{BASE}{slug}")
    };
    ResponseTemplate::new(status).set_body_raw(
        format!(r#"{{"type":"{kind}","title":"Refused","status":{status}}}"#),
        MEDIA_TYPE,
    )
}
