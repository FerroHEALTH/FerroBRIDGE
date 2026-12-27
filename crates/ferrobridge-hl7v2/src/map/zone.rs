// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The time zone a message's times are read in.
//!
//! A v2 time names its zone or leaves it out, and a FHIR `dateTime` with a
//! time needs one. A time without its own offset takes the one of MSH-7: "If
//! the time zone is specified, it will be used throughout the message as the
//! default time zone" (HL7 v2.4 §2.16.9.7). Without either, "the timezone
//! defaults to that of the local time zone of the sender" (§2.9.47), which the
//! message does not name, so the caller gives it as a [`LocalZone`].

use std::borrow::Cow;
use std::fmt;

use crate::parse::{Location, Message, Parsed};

/// Whether a local time occurs once in its zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Occurrence {
    /// It occurs once.
    Once,
    /// The clock was set back over it, so it occurs twice.
    Twice,
    /// The clock was set forward over it, so it does not occur.
    Never,
}

/// A local time the clock of its zone was changed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockChange {
    /// Where the time stands.
    pub at: Location,
    /// Whether it occurs twice or never.
    pub occurrence: Occurrence,
}

/// The offset a zone gives a local time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalOffset {
    /// The offset from UTC, as v2 writes one: `+0100`.
    pub offset: String,
    /// Whether the local time occurs once.
    pub occurrence: Occurrence,
}

/// The local time zone of a sender.
pub trait LocalZone: fmt::Debug + Send + Sync {
    /// Returns the offset in force at the local time `digits`, as v2 writes
    /// one from the year to the hour, minute or second: `YYYYMMDDHH[MM[SS]]`;
    /// `None` when the digits name no date and time.
    fn offset(&self, digits: &str) -> Option<LocalOffset>;
}

/// The zones the times of one message are read in.
#[derive(Debug, Clone, Copy, Default)]
pub struct Zones<'a> {
    /// The offset of MSH-7.
    header: Option<&'a str>,
    /// The zone of the sender.
    local: Option<&'a dyn LocalZone>,
}

impl<'a> Zones<'a> {
    /// Returns the zones of `message`, whose sender is in `local`.
    #[must_use]
    pub fn of(message: &'a Message, local: Option<&'a dyn LocalZone>) -> Self {
        let header = message
            .header()
            .and_then(|header| header.text(7))
            .and_then(|text| text.get(text.find(['+', '-'])?..))
            .filter(|offset| offset.len() == 5);
        Self { header, local }
    }

    /// Returns `text`, a v2 time stamp, with the offset it is read in, and
    /// whether that local time occurs once.
    ///
    /// A time stamp with its own offset, one without a time of the day, and
    /// one no zone is known for come back as they are.
    #[must_use]
    pub fn complete<'t>(&self, text: &'t str) -> (Cow<'t, str>, Occurrence) {
        let kept = (Cow::Borrowed(text), Occurrence::Once);
        let digits = text.split_once('.').map_or(text, |(digits, _)| digits);
        if digits.len() <= 8 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return kept;
        }
        if text.contains(['+', '-']) {
            return kept;
        }
        if let Some(offset) = self.header {
            return (Cow::Owned(format!("{text}{offset}")), Occurrence::Once);
        }
        match self.local.and_then(|zone| zone.offset(digits)) {
            Some(found) => (
                Cow::Owned(format!("{text}{}", found.offset)),
                found.occurrence,
            ),
            None => kept,
        }
    }
}

/// A parsed message with the zone its sender is in.
#[derive(Debug, Clone, Copy)]
pub struct Reading<'a> {
    /// The message.
    parsed: &'a Parsed,
    /// The zone of the sender.
    local: Option<&'a dyn LocalZone>,
}

impl<'a> Reading<'a> {
    /// Returns this reading with its sender in `local`.
    #[must_use]
    pub const fn in_zone(mut self, local: Option<&'a dyn LocalZone>) -> Self {
        self.local = local;
        self
    }

    /// Returns the message.
    pub(super) const fn parsed(&self) -> &'a Parsed {
        self.parsed
    }

    /// Returns the zones its times are read in.
    pub(super) fn zones(&self) -> Zones<'a> {
        Zones::of(self.parsed.message(), self.local)
    }
}

impl<'a> From<&'a Parsed> for Reading<'a> {
    fn from(parsed: &'a Parsed) -> Self {
        Self {
            parsed,
            local: None,
        }
    }
}
