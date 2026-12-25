// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The compositions of a record the bridge keeps no patient number for: one
//! it stored before it kept them, and one another system or a person wrote.
//!
//! Nobody can say from the bridge whose they are, so they are named for a
//! person to look at and never moved. No specification governs this: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "an AQL parameter and a result set cell are JSON values"
)]

use std::collections::BTreeMap;

use openehr_its::rest::generated::query::AdhocQueryExecute;

use super::{CheckError, Misfiled};

/// The query of the compositions one EHR holds, the newest first.
const COMPOSITIONS: &str = "SELECT c/uid/value AS uid, c/context/start_time/value AS started \
     FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr_id \
     ORDER BY c/context/start_time/value DESC";

/// The most compositions one entry looks through.
const MOST: i64 = 1000;

/// The most compositions one entry names.
const NAMED: usize = 20;

/// What a person reads about the compositions no number is kept for.
pub(super) struct Others {
    /// Why the record is on the list, in one line.
    pub(super) reason: String,
    /// What to look at.
    pub(super) note: String,
}

impl Misfiled {
    /// Returns what a person reads about the compositions of `ehr` the bridge
    /// keeps no number for, `None` when there are none.
    ///
    /// A CDR that does not answer the query is said in the text: a person
    /// still has to look at the record.
    ///
    /// # Errors
    ///
    /// Returns [`CheckError`] when the identity map cannot be read.
    pub(super) async fn unnumbered(&self, ehr: &str) -> Result<Option<Others>, CheckError> {
        let request = AdhocQueryExecute {
            q: String::from(COMPOSITIONS),
            offset: None,
            fetch: Some(MOST),
            query_parameters: Some(BTreeMap::from([(
                String::from("ehr_id"),
                serde_json::Value::String(ehr.to_owned()),
            )])),
            additional_properties: BTreeMap::new(),
        };
        let rows = match self.facade.client().query_aql_result(&request).await {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(
                    reason = %crate::indicators::reason(&error),
                    "the compositions of a record two patients shared could not be listed"
                );
                return Ok(Some(Others {
                    reason: String::from(
                        "other compositions of this record may belong to the other patient since a merge was undone",
                    ),
                    note: String::from(
                        "The CDR did not answer which compositions this record holds. Look at them by hand.",
                    ),
                }));
            }
        };
        let numbered = self.map.numbered_in(ehr).await?;
        let others: Vec<&str> = rows
            .iter()
            .filter_map(|row| row.first().and_then(serde_json::Value::as_str))
            .map(container)
            .filter(|uid| !numbered.contains(*uid))
            .collect();
        Ok(told(&others))
    }
}

/// Returns the version container the version id `uid` names.
fn container(uid: &str) -> &str {
    uid.split_once("::")
        .map_or(uid, |(container, _version)| container)
}

/// Returns what a person reads about `others`, `None` for none.
fn told(others: &[&str]) -> Option<Others> {
    if others.is_empty() {
        return None;
    }
    let named = others
        .iter()
        .take(NAMED)
        .copied()
        .collect::<Vec<&str>>()
        .join(", ");
    let rest = others.len().saturating_sub(NAMED);
    let more = if rest == 0 {
        String::new()
    } else {
        format!(" and {rest} more")
    };
    let count = others.len();
    Some(Others {
        reason: format!(
            "no patient number was kept for {count} of the compositions of this record, which two patients shared"
        ),
        note: format!(
            "Nobody can say here whose these are, so none of them is moved. The newest first: {named}{more}."
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::{container, told};

    #[test]
    fn a_version_names_its_container() {
        assert_eq!("u-1", container("u-1::cdr.example.org::2"));
        assert_eq!("u-1", container("u-1"));
    }

    #[test]
    fn a_long_list_is_counted_whole_and_named_in_part() {
        assert!(told(&[]).is_none(), "nothing is said about nothing");
        let few = told(&["u-1", "u-2"]).expect("a text");
        assert!(few.reason.contains("for 2 of the"), "{}", few.reason);
        assert!(few.note.ends_with("u-1, u-2."), "{}", few.note);
        let many: Vec<String> = (0..25).map(|one| format!("u-{one}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let text = told(&many).expect("a text");
        assert!(text.reason.contains("for 25 of the"), "{}", text.reason);
        assert!(text.note.ends_with(" and 5 more."), "{}", text.note);
    }
}
