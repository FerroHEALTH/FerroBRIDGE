// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the bridge alone wrote a composition.
//!
//! Whoever adds something to a composition commits a version, so the versions
//! tell it, whatever they hold and whichever way they came. No specification
//! governs who may delete what several wrote: our own design.

use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use serde::{Deserialize, Serialize};

/// Who wrote a composition, as far as the bridge can tell from the versions it
/// committed itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hands {
    /// The version the last message left.
    pub version: Option<String>,
    /// Whether somebody else committed a version, now or before a later message.
    pub others: bool,
}

impl Hands {
    /// Returns those of a composition the bridge opened at `version`.
    #[must_use]
    pub fn opened(version: &ObjectVersionId) -> Self {
        Self {
            version: Some(version.value().to_owned()),
            others: false,
        }
    }

    /// Notes that the bridge committed `version`. When it does not follow the one
    /// the bridge left, somebody else came between.
    pub fn commits(&mut self, version: &ObjectVersionId) {
        if self.version.as_deref() == Some(version.value()) {
            return;
        }
        let trunk = |uid: &str| uid.rsplit("::").next()?.parse::<u64>().ok();
        let left = self.version.as_deref().and_then(trunk);
        let follows = left.and_then(|left| left.checked_add(1)) == trunk(version.value());
        self.others |= left.is_none() || !follows;
        self.version = Some(version.value().to_owned());
    }

    /// Whether nobody else wrote a composition that stands at `latest`.
    #[must_use]
    pub fn sole_at(&self, latest: &ObjectVersionId) -> bool {
        !self.others && self.version.as_deref() == Some(latest.value())
    }
}

#[cfg(test)]
mod tests {
    use super::Hands;
    use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

    /// The version `number` of one composition.
    fn version(number: u8) -> ObjectVersionId {
        ObjectVersionId::new(format!(
            "8849182c-82ad-4088-a07f-48ead4180515::cdr.example::{number}"
        ))
        .expect("a version uid")
    }

    #[test]
    fn a_version_the_bridge_did_not_commit_is_somebody_elses() {
        let mut hands = Hands::opened(&version(1));
        hands.commits(&version(1));
        hands.commits(&version(2));
        assert!(hands.sole_at(&version(2)));
        assert!(!hands.sole_at(&version(3)), "somebody wrote the third");
        hands.commits(&version(4));
        assert!(
            !hands.sole_at(&version(4)),
            "the third stays somebody else's"
        );
    }

    #[test]
    fn what_is_not_known_is_not_the_bridges_alone() {
        let mut hands = Hands::default();
        assert!(!hands.sole_at(&version(1)));
        hands.commits(&version(2));
        assert!(!hands.sole_at(&version(2)));
    }
}
