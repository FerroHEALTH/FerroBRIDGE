// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The inbound intake's parked work of one source, how an operator settles
//! it, and what a replay runs again.
//!
//! A parked item carries a fixed reason that names no value of the record.
//! A settlement records who decided and why.

use serde::{Deserialize, Serialize};

/// `GET /operator/sources/{id}/parked`: the parked items, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParkedItems {
    /// The items.
    pub items: Vec<ParkedItem>,
}

/// One parked item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParkedItem {
    /// The tenant as the source document names it.
    pub tenant: String,
    /// The entity as the source names it.
    pub entity: String,
    /// The fixed reason it parked.
    pub reason: String,
    /// The attempts made.
    pub attempts: u32,
    /// When it parked, RFC 3339 UTC.
    pub since: String,
}

/// `POST /operator/sources/{id}/settle`: the body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settle {
    /// The tenant of the parked item.
    pub tenant: String,
    /// Its entity.
    pub entity: String,
    /// How it is settled.
    pub settlement: crate::events::Decision,
    /// Why, recorded with the operator who decided.
    pub reason: String,
    /// The merge its failure shows, as it was read, when a retry needs that confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<crate::failures::Merge>,
}

/// `POST /operator/sources/{id}/replay`: the body, one entity or a time
/// range of received events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Replay {
    /// One entity.
    Entity {
        /// The tenant.
        tenant: String,
        /// The entity.
        entity: String,
    },
    /// Every entity an event received in `[from, to)` named.
    Received {
        /// The first instant, RFC 3339, inclusive.
        from: String,
        /// The last instant, RFC 3339, exclusive.
        to: String,
    },
}

/// The answer to a replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replayed {
    /// The work items that run again.
    pub items: u64,
}

/// Why a registered patient is one to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoticeKind {
    /// The source stated another given name than the identity source had.
    GivenName,
    /// The source stated another birth date than the identity source had.
    BirthDate,
    /// The identity source warned about the patient as a whole, or about the number the
    /// source knows them by.
    Patient,
    /// The identity source does not find the patient by a number the source stated.
    Number,
    /// The identity source does not keep a link the source stated.
    Link,
    /// The last day the source stated of the patient's number is over, and the identity source
    /// names nobody by it any more.
    LastDay,
}

impl NoticeKind {
    /// Every kind.
    pub const ALL: [Self; 6] = [
        Self::GivenName,
        Self::BirthDate,
        Self::Patient,
        Self::Number,
        Self::Link,
        Self::LastDay,
    ];

    /// Returns the kind as the store and the API write it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GivenName => "given-name",
            Self::BirthDate => "birth-date",
            Self::Patient => "patient",
            Self::Number => "number",
            Self::Link => "link",
            Self::LastDay => "last-day",
        }
    }

    /// Whether it can mean that the number was given to another person.
    #[must_use]
    pub const fn can_be_another_person(self) -> bool {
        matches!(self, Self::GivenName | Self::BirthDate | Self::Patient)
    }
}

/// `GET /operator/patients-to-look-at`: how many patients there are of each kind, and the
/// newest of them. It names no value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatientsToLookAt {
    /// The patients of each source and kind; a source and kind without one is absent.
    pub counts: Vec<NoticeCount>,
    /// The patients of the kinds asked for, newest first, 200 at most.
    pub patients: Vec<NoticedPatient>,
}

/// How many patients of one source are of one kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticeCount {
    /// The name of the source.
    pub source: String,
    /// The kind.
    pub kind: NoticeKind,
    /// The patients.
    pub patients: u64,
}

/// One patient to look at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticedPatient {
    /// The name of the source.
    pub source: String,
    /// The tenant as the source document names it, for HL7 v2 the domain of the number.
    pub tenant: String,
    /// The patient as the source names them.
    pub entity: String,
    /// Why, of the kinds asked for.
    pub kinds: Vec<NoticeKind>,
    /// When the newest of them was seen, RFC 3339 UTC.
    pub seen_at: String,
}
