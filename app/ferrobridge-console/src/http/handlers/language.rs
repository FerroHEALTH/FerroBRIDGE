// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `PUT /language`: the language the operator reads the console in, kept in
//! the session.

use laravel::prelude::*;

use crate::views::locale::{KEY, Locale};

/// The language a operator chose.
#[laravel::input]
#[derive(Debug)]
pub struct Choice {
    /// The language, as its lowercase tag.
    pub locale: String,
}

/// Keeps `choice` in the session and goes back.
///
/// # Errors
/// Fails when the session cannot be written, and with `422` for a
/// language the console does not have.
pub async fn update(request: Request) -> laravel::Result<Response> {
    let choice: Choice = request.parse()?;
    let locale = Locale::parse(&choice.locale).or_abort(422)?;
    request.session()?.put(KEY, locale);
    Ok(Redirect::back().status(303).into_response())
}
