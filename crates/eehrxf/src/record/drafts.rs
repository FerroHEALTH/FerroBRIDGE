// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a record holds in versions their authors have not finished: an entry
//! only a draft holds, and a finished document a draft is about to replace.

#![expect(
    clippy::disallowed_types,
    reason = "a composition of any template is read as canonical JSON, which no one model types"
)]

use std::collections::BTreeSet;

use serde_json::Value;

use super::{EXCLUSION, Gathered, Unplaced, Why, gather, stated};

impl Gathered {
    /// Names every entry of `drafts`, compositions their authors have not
    /// finished, as not listed: none of it is mapped, and each section says how
    /// many it leaves out.
    pub fn leave_out(&mut self, drafts: &[Value]) {
        self.unplaced.extend(
            drafts
                .iter()
                .flat_map(held_in)
                .map(|(slice, archetype)| Unplaced {
                    slice,
                    archetype,
                    why: Why::Draft,
                }),
        );
    }

    /// Counts each of `documents`, a finished composition and the later draft
    /// of it, in every section one of the two holds an entry of, so an entry
    /// the draft adds, changes or takes away is told of where it stands.
    pub fn being_rewritten(&mut self, documents: &[Vec<Value>]) {
        for versions in documents {
            let slices: BTreeSet<&'static str> = versions
                .iter()
                .flat_map(held_in)
                .map(|(slice, _)| slice)
                .collect();
            for slice in slices {
                let count = self.rewritten.entry(slice).or_default();
                *count = count.saturating_add(1);
            }
        }
    }

    /// The narrative line that counts the documents of the section `slice` with
    /// a later version that is not finished; `None` when there is none.
    #[must_use]
    pub fn rewritten_line(&self, slice: &str) -> Option<String> {
        let count = self
            .rewritten
            .get(slice)
            .copied()
            .filter(|held| *held > 0)?;
        let documents = if count == 1 {
            "document of the record has"
        } else {
            "documents of the record have"
        };
        Some(format!(
            "{count} {documents} a newer version that is not finished, and may change what this \
             section says. This summary is of the last finished version."
        ))
    }
}

/// The section and the archetype of each entry `composition` holds that a
/// summary would list, name or quote.
fn held_in(composition: &Value) -> Vec<(&'static str, String)> {
    let held = gather(std::slice::from_ref(composition));
    let listed = held
        .runs
        .into_iter()
        .flat_map(|run| run.entries)
        .map(|(home, archetype)| (home.slice, archetype));
    let unplaced = held
        .unplaced
        .into_iter()
        .map(|entry| (entry.slice, entry.archetype));
    let excluded = held
        .exclusions
        .into_iter()
        .map(|stated| (stated.slice, EXCLUSION.to_owned()));
    let quoted = held
        .quoted
        .into_iter()
        .map(|quoted| (quoted.slice, stated::ALLERGY.to_owned()));
    listed
        .chain(unplaced)
        .chain(excluded)
        .chain(quoted)
        .collect()
}
