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

use std::sync::Arc;

use ferrobridge_operator_api::registers::{General, GeneralFile, Lanes};
use serde_json::Value;

use super::{Register, RegisterError, Registers, read};

/// The general settings the configuration file owns, shown beside the
/// document as a [`GeneralFile`].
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

    /// Returns whether the lane takes work under `lanes`.
    #[must_use]
    pub const fn is_on(self, lanes: Lanes) -> bool {
        match self {
            Self::Facade => lanes.facade,
            Self::Hl7v2 => lanes.hl7v2,
            Self::ChangeFeed => lanes.change_feed,
        }
    }
}

/// Reads a `general` document and checks its rules.
///
/// # Errors
///
/// Returns [`RegisterError::Shape`] for a document of another shape and
/// [`RegisterError::Rule`] for a display name that is not one line of at
/// most 80 characters.
pub fn checked(document: &Value) -> Result<General, RegisterError> {
    let general: General = read(document)?;
    if general.display_name.chars().count() > DISPLAY_NAME_MOST
        || general.display_name.chars().any(char::is_control)
    {
        return Err(RegisterError::Rule(
            "the display name is one line of at most 80 characters",
        ));
    }
    Ok(general)
}

/// Returns what `settings` set of [`FILE_KEYS`], absent for a lane that is
/// off.
pub(super) fn file_values(settings: &crate::config::Settings) -> GeneralFile {
    GeneralFile {
        bridge_url: settings
            .facade
            .as_ref()
            .map(|facade| facade.settings.base_url.as_str().to_owned()),
        change_feed_max_attempts: settings
            .change_feed
            .as_ref()
            .map(|feed| feed.max_attempts.get()),
        inbound_max_attempts: settings
            .inbound
            .as_ref()
            .map(|inbound| inbound.workers.policy.max_attempts),
        usage_report: settings.usage_report.enabled,
    }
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
            .and_then(|version| checked(&version.document));
        match general {
            Ok(general) => lane.is_on(general.lanes),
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
            .and_then(|version| checked(&version.document))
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

    use super::{FILE_KEYS, GeneralFile, Lane, Lanes, checked};
    use crate::settings::RegisterError;

    #[test]
    fn every_lane_is_on_by_default_and_each_switches_alone() {
        let lanes = Lanes::default();
        for lane in [Lane::Facade, Lane::Hl7v2, Lane::ChangeFeed] {
            assert!(lane.is_on(lanes), "{}", lane.name());
        }
        let general = checked(&json!({"lanes": {"hl7v2": false}})).expect("a document");
        assert!(!Lane::Hl7v2.is_on(general.lanes));
        assert!(Lane::Facade.is_on(general.lanes));
        assert!(Lane::ChangeFeed.is_on(general.lanes));
    }

    #[test]
    fn a_display_name_over_80_characters_or_of_two_lines_is_refused() {
        for name in ["x".repeat(81), String::from("Acme\nHospital")] {
            let refused = checked(&json!({"display_name": name}));
            assert!(
                matches!(refused, Err(RegisterError::Rule(_))),
                "{refused:?}"
            );
        }
        let kept = checked(&json!({"display_name": "Ziekenhuis Één"})).expect("a name");
        assert_eq!("Ziekenhuis Één", kept.display_name);
    }

    #[test]
    fn a_lane_the_register_does_not_know_is_refused() {
        let refused = checked(&json!({"lanes": {"usage_report": false}}));
        assert!(
            matches!(refused, Err(RegisterError::Shape(_))),
            "{refused:?}"
        );
    }

    #[test]
    fn the_file_keys_are_the_keys_of_what_the_file_sets() {
        let file = GeneralFile {
            bridge_url: None,
            change_feed_max_attempts: None,
            inbound_max_attempts: None,
            usage_report: false,
        };
        let document = crate::settings::as_document(&file);
        let keys: Vec<&str> = document
            .as_object()
            .expect("what the file sets is an object")
            .keys()
            .map(String::as_str)
            .collect();
        let mut owned = FILE_KEYS.to_vec();
        owned.sort_unstable();
        assert_eq!(owned, keys, "the object's keys come in order");
    }
}
