// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator's display choices, kept in this browser.
//!
//! The console holds no store of its own, so the choices live in one
//! cookie that Laravel encrypts and signs on the `web` routes. They outlive
//! a sign-out, as a browser's settings do, and hold nothing about a patient
//! or a token. The theme stays with `@ferrohealth/ui`'s `ThemeProvider`,
//! which keeps it in the browser's local storage. No specification governs
//! this: our own design, as the family's consoles keep it.

use laravel::cookie::Cookie;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// The cookie the choices live in.
pub const COOKIE: &str = "ferrobridge_console_preferences";

/// A language the console has every word of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    /// English.
    #[default]
    En,
    /// Dutch.
    Nl,
}

impl Locale {
    /// The language of `request`: the operator's choice, else English.
    #[must_use]
    pub fn of(request: &Request) -> Self {
        Preferences::of(request).language.unwrap_or_default()
    }
}

/// How dense lists are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    /// Room around each row.
    #[default]
    Comfortable,
    /// More rows on a screen.
    Compact,
}

/// How a date is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum DateFormat {
    /// The month as a word, `18 Dec 2026`.
    #[default]
    Medium,
    /// ISO 8601, `2026-12-18`.
    Iso,
    /// Digits in the language's order, `18-12-2026`.
    Short,
}

/// A time zone of the bundled IANA database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Newtype)]
#[serde(try_from = "String", into = "String")]
pub struct TimeZoneName(String);

/// A time zone name the IANA database does not hold.
#[derive(Debug, thiserror::Error)]
#[error("no time zone of the IANA database has this name")]
pub struct UnknownTimeZone;

impl TryFrom<String> for TimeZoneName {
    type Error = UnknownTimeZone;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        match jiff::tz::db().get(&name) {
            Ok(_) => Ok(Self(name)),
            Err(_) => Err(UnknownTimeZone),
        }
    }
}

impl From<TimeZoneName> for String {
    fn from(name: TimeZoneName) -> Self {
        name.0
    }
}

/// The operator's choices, each with its default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Preferences {
    /// The language the operator chose, else English.
    pub language: Option<Locale>,
    /// How dense lists are drawn.
    pub density: Density,
    /// How dates are written.
    pub date_format: DateFormat,
    /// The time zone dates are shown in, else the browser's.
    pub time_zone: Option<TimeZoneName>,
    /// Whether a single key, `?` or `G` then a letter, acts as a shortcut.
    pub single_key_shortcuts: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: None,
            density: Density::Comfortable,
            date_format: DateFormat::Medium,
            time_zone: None,
            single_key_shortcuts: true,
        }
    }
}

impl Preferences {
    /// The choices `request` carries, or the defaults.
    #[must_use]
    pub fn of(request: &Request) -> Self {
        // NOTE: an unreadable cookie keeps no choice: the browser may hold one this build
        // cannot read, or one that was altered, and the defaults are the answer.
        request
            .cookie(COOKIE)
            .and_then(|value| serde_json::from_str(&value).ok())
            .unwrap_or_default()
    }

    /// The cookie that keeps these choices, for 400 days.
    ///
    /// # Errors
    /// Fails when the choices do not encode, which a plain record of enums
    /// and strings never does.
    pub fn cookie(&self) -> Result<Cookie, serde_json::Error> {
        Ok(Cookie::new(COOKIE, serde_json::to_string(self)?).forever())
    }
}

#[cfg(test)]
mod tests {
    use super::{DateFormat, Density, Locale, Preferences, TimeZoneName};

    #[test]
    fn the_choices_read_back_as_they_were_written() {
        let chosen = Preferences {
            language: Some(Locale::Nl),
            density: Density::Compact,
            date_format: DateFormat::Iso,
            time_zone: Some(
                TimeZoneName::try_from(String::from("Europe/Amsterdam")).expect("a zone"),
            ),
            single_key_shortcuts: false,
        };
        let written = serde_json::to_string(&chosen).expect("encodes");
        assert_eq!(
            chosen,
            serde_json::from_str::<Preferences>(&written).expect("decodes"),
            "a cookie reads back as the choices it kept"
        );
    }

    #[test]
    fn a_cookie_with_an_unknown_field_or_zone_is_refused() {
        assert!(serde_json::from_str::<Preferences>(r#"{"colour":"red"}"#).is_err());
        assert!(serde_json::from_str::<Preferences>(r#"{"timeZone":"Europe/Atlantis"}"#).is_err());
    }
}
