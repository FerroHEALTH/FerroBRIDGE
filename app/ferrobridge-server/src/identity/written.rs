// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What messages told of before in the store a test drives, as the table of the state
//! store holds it: each write names the revision it follows, and each row has an age.

use std::collections::BTreeMap;
use std::time::Duration;

use tokio::time::Instant;

use crate::identity::placed::{Key, Row};

/// A row, as it was written.
#[derive(Debug)]
struct Written {
    /// Its revision.
    revision: i64,
    /// The record, as JSON.
    state: String,
    /// When it was written.
    at: Instant,
    /// What a test made it older by.
    older: Duration,
}

/// The rows, by the kind and number digest of what a message told of.
#[derive(Debug, Default)]
pub(super) struct Table(BTreeMap<Key, Written>);

impl Table {
    /// Returns the row `key` names.
    pub(super) fn row(&self, key: &Key) -> Option<Row> {
        self.0.get(key).map(|written| Row {
            revision: written.revision,
            state: written.state.clone(),
            age: written.at.elapsed().saturating_add(written.older),
        })
    }

    /// Writes `state` for `key` in place of the row at the revision `after`. Answers
    /// `false`, and writes nothing, when the row is at another one.
    pub(super) fn write(&mut self, key: &Key, state: &str, after: Option<i64>) -> bool {
        if self.0.get(key).map(|written| written.revision) != after {
            return false;
        }
        let written = Written {
            revision: after.unwrap_or_default().saturating_add(1),
            state: state.to_owned(),
            at: Instant::now(),
            older: Duration::ZERO,
        };
        self.0.insert(key.clone(), written);
        true
    }

    /// Makes each row older by `older`.
    pub(super) fn grow_older(&mut self, older: Duration) {
        for written in self.0.values_mut() {
            written.older = written.older.saturating_add(older);
        }
    }
}
