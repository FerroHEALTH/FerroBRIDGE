// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `general` register: the name the bridge is shown by, and which of
//! the lanes the configuration file runs take work.
//!
//! The file decides that a lane runs; the register switches it off and on
//! without a restart. A facade switched off answers `503` with an
//! `OperationOutcome`, the HL7 v2 face answers `AR` so the sender resends
//! the message later, and a change-feed follower stops reading with its
//! cursor where it was, so no event is lost. A register the state store
//! cannot answer counts as off, so a switch never fails open. No
//! specification governs the switches: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a register's file values are JSON values of any type at the operator API's wire"
)]

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use super::{Register, RegisterError, Registers, read};

/// The general settings the configuration file owns, shown beside the
/// document.
///
/// They are the facade's public base, how often the change feed and the
/// inbound intake try an event before they park it, and the usage report.
pub const FILE_KEYS: [&str; 4] = [
    "bridge_url",
    "change_feed_max_attempts",
    "inbound_max_attempts",
    "usage_report",
];

/// The most characters a display name holds.
const DISPLAY_NAME_MOST: usize = 80;

/// The `general` document.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    /// The name the console and each notification show the bridge by,
    /// empty for the product's own name.
    pub display_name: String,
    /// Whether each lane the file runs takes work.
    pub lanes: Lanes,
}

/// Whether each lane the configuration file runs takes work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Lanes {
    /// The FHIR facade.
    pub facade: bool,
    /// The HL7 v2 face.
    pub hl7v2: bool,
    /// Every change-feed follower.
    pub change_feed: bool,
}

impl Default for Lanes {
    fn default() -> Self {
        Self {
            facade: true,
            hl7v2: true,
            change_feed: true,
        }
    }
}

/// A lane the `general` register switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// The FHIR facade.
    Facade,
    /// The HL7 v2 face.
    Hl7v2,
    /// Every change-feed follower.
    ChangeFeed,
}

impl Lane {
    /// Returns the name the document keys the lane by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Facade => "facade",
            Self::Hl7v2 => "hl7v2",
            Self::ChangeFeed => "change_feed",
        }
    }
}

impl Lanes {
    /// Returns whether `lane` takes work.
    #[must_use]
    pub const fn is_on(self, lane: Lane) -> bool {
        match lane {
            Lane::Facade => self.facade,
            Lane::Hl7v2 => self.hl7v2,
            Lane::ChangeFeed => self.change_feed,
        }
    }
}

impl General {
    /// Reads a `general` document and checks its rules.
    ///
    /// # Errors
    ///
    /// Returns [`RegisterError::Shape`] for a document of another shape and
    /// [`RegisterError::Rule`] for a display name that is not one line of
    /// at most 80 characters.
    pub fn of(document: &Value) -> Result<Self, RegisterError> {
        let general: Self = read(document)?;
        if general.display_name.chars().count() > DISPLAY_NAME_MOST
            || general.display_name.chars().any(char::is_control)
        {
            return Err(RegisterError::Rule(
                "the display name is one line of at most 80 characters",
            ));
        }
        Ok(general)
    }
}

/// Returns what `settings` set of [`FILE_KEYS`], `null` for a lane that is
/// off.
pub(super) fn file_values(settings: &crate::config::Settings) -> BTreeMap<&'static str, Value> {
    BTreeMap::from([
        (
            "bridge_url",
            settings.facade.as_ref().map_or(Value::Null, |facade| {
                Value::from(facade.settings.base_url.as_str())
            }),
        ),
        (
            "change_feed_max_attempts",
            settings
                .change_feed
                .as_ref()
                .map_or(Value::Null, |feed| Value::from(feed.max_attempts.get())),
        ),
        (
            "inbound_max_attempts",
            settings.inbound.as_ref().map_or(Value::Null, |inbound| {
                Value::from(inbound.workers.policy.max_attempts)
            }),
        ),
        ("usage_report", Value::from(settings.usage_report.enabled)),
    ])
}

/// The lane switches, read from the `general` register at each decision.
#[derive(Debug, Clone)]
pub struct Switches(Arc<Registers>);

impl Switches {
    /// Returns the switches `registers` hold.
    #[must_use]
    pub const fn new(registers: Arc<Registers>) -> Self {
        Self(registers)
    }

    /// Returns whether `lane` takes work now; `false` when the register
    /// cannot be read, which is logged.
    pub async fn is_on(&self, lane: Lane) -> bool {
        let general = self
            .0
            .current(Register::General)
            .await
            .and_then(|version| General::of(&version.document));
        match general {
            Ok(general) => general.lanes.is_on(lane),
            Err(error) => {
                tracing::warn!(
                    lane = lane.name(),
                    error = ferrohealth_server::run::chain(&error),
                    "the general register could not be read, so the lane takes no work"
                );
                false
            }
        }
    }

    /// Returns the name the bridge is shown by, `FerroBRIDGE` while the
    /// register names none or cannot be read.
    pub async fn display_name(&self) -> String {
        // NOTE: no specification governs this: our own design; the name only labels a message,
        // so a register that cannot be read shows the product's name and logs nothing.
        self.0
            .current(Register::General)
            .await
            .and_then(|version| General::of(&version.document))
            .ok()
            .map(|general| general.display_name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| String::from(PRODUCT))
    }
}

/// The name a bridge is shown by while its register names none.
pub const PRODUCT: &str = "FerroBRIDGE";

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{General, Lane, Lanes};
    use crate::settings::RegisterError;

    #[test]
    fn every_lane_is_on_by_default_and_each_switches_alone() {
        let lanes = Lanes::default();
        for lane in [Lane::Facade, Lane::Hl7v2, Lane::ChangeFeed] {
            assert!(lanes.is_on(lane), "{}", lane.name());
        }
        let general = General::of(&json!({"lanes": {"hl7v2": false}})).expect("a document");
        assert!(!general.lanes.is_on(Lane::Hl7v2));
        assert!(general.lanes.is_on(Lane::Facade));
        assert!(general.lanes.is_on(Lane::ChangeFeed));
    }

    #[test]
    fn a_display_name_over_80_characters_or_of_two_lines_is_refused() {
        for name in ["x".repeat(81), String::from("Acme\nHospital")] {
            let refused = General::of(&json!({"display_name": name}));
            assert!(
                matches!(refused, Err(RegisterError::Rule(_))),
                "{refused:?}"
            );
        }
        let kept = General::of(&json!({"display_name": "Ziekenhuis Één"})).expect("a name");
        assert_eq!("Ziekenhuis Één", kept.display_name);
    }

    #[test]
    fn a_lane_the_register_does_not_know_is_refused() {
        let refused = General::of(&json!({"lanes": {"usage_report": false}}));
        assert!(
            matches!(refused, Err(RegisterError::Shape(_))),
            "{refused:?}"
        );
    }
}
