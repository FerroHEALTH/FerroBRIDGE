// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What became of the orders a read or a page of a search answers.
//!
//! A mapping that writes a status from what became of its order
//! ([`fhirconnect::engine::library::request`]) needs the later `ACTION`s of
//! the record. They are asked for once for everything one answer holds, and a
//! program that uses no such function asks for nothing. The matching is
//! [`openehr_mapping_core::steps`]. No specification governs the asking: our
//! own design.

#![expect(
    clippy::disallowed_types,
    reason = "the CDR answers a query in canonical JSON"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhirconnect::engine::library::request;
use fhirconnect::engine::library::request::Standing;
use fhirconnect::resolve::program::Program;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::query::AdhocQueryExecute;
use openehr_its::rest::generated::query::ResultSetRow;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::steps::Act;
use openehr_mapping_core::steps::Acts;
use openehr_mapping_core::steps::Request;
use openehr_mapping_core::steps::Source;
use openehr_mapping_core::steps::Unreadable;
use serde_json::Value;

use crate::cdr::CdrClient;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::engine::entry::Entry;

/// The most steps one answer reads, the newest first. An order whose newest
/// step is older than all of them is one nobody knows of.
const MOST: i64 = 1000;

/// What the record says became of the orders of one answer.
#[derive(Debug)]
pub(crate) struct Orders<'a> {
    /// The system the bridge writes as.
    system: &'a str,
    /// The steps; `None` for a program that asks for none.
    acts: Option<Acts>,
}

impl<'a> Orders<'a> {
    /// Asks the record of each of `held`, a composition version and the EHR it
    /// is in, for the steps `program` needs, in one query.
    ///
    /// A record that does not answer is no refusal: the mapping then writes
    /// that the status is not known.
    pub(crate) async fn of(
        system: &'a str,
        client: &CdrClient,
        program: &Program,
        held: &[(&EhrId, &ObjectVersionId)],
    ) -> Self {
        if held.is_empty() || !request::reads_standing(program) {
            return Self { system, acts: None };
        }
        let acts = match client.query_aql_result(&asked(held)).await {
            Ok(rows) => read(&rows).unwrap_or_else(|error| {
                tracing::warn!(%error, "a step that names an order could not be read, so no order of this answer has a known status");
                Acts::NotAsked
            }),
            Err(error) => {
                tracing::warn!(
                    reason = %crate::indicators::reason(&error),
                    "the CDR did not say what became of the orders of this answer, so their status is not known"
                );
                Acts::NotAsked
            }
        };
        Self {
            system,
            acts: Some(acts),
        }
    }

    /// Returns what became of the order `entry` is in `composition`, read as
    /// `version`.
    pub(crate) fn standing(
        &self,
        composition: &CanonicalComposition,
        version: &ObjectVersionId,
        entry: &Entry,
    ) -> Standing {
        let (Some(acts), Some(entry)) = (self.acts.as_ref(), entry.item(composition)) else {
            return Standing::default();
        };
        Standing {
            own: originated(composition.value()) == Some(self.system),
            later: Request {
                composition: composition.value(),
                uid: version.value(),
                entry,
            }
            .later(acts),
        }
    }
}

/// Returns what became of the order `entry` is in `composition`, version
/// `version` in `ehr_id`, for an answer that holds nothing else.
pub(crate) async fn standing_of(
    facade: &Facade,
    client: &CdrClient,
    program: &Program,
    (ehr_id, version): (&EhrId, &ObjectVersionId),
    composition: &CanonicalComposition,
    entry: &Entry,
) -> Standing {
    let system = &facade.settings().system_id;
    let orders = Orders::of(system, client, program, &[(ehr_id, version)]).await;
    orders.standing(composition, version, entry)
}

/// Returns the system the content of `composition` originated in
/// (`FEEDER_AUDIT.originating_system_audit`), which the bridge writes as itself
/// for a resource a client sent it.
fn originated(composition: &Value) -> Option<&str> {
    composition
        .pointer("/feeder_audit/originating_system_audit/system_id")
        .and_then(Value::as_str)
}

/// Returns the query for the steps that name one of `held`.
///
/// A link names a version or the versioned object alone (`LOCATABLE_REF.id`),
/// and an earlier version is still the same order, so it is compared by what
/// it begins with.
fn asked(held: &[(&EhrId, &ObjectVersionId)]) -> AdhocQueryExecute {
    let ehrs: BTreeSet<&str> = held.iter().map(|(ehr, _)| ehr.as_str()).collect();
    let orders: BTreeSet<&str> = held
        .iter()
        .map(|(_, version)| container(version.value()))
        .collect();
    let mut parameters = BTreeMap::new();
    let mut named = |prefix: &str, value: String| {
        let name = format!("{prefix}{}", parameters.len());
        parameters.insert(name.clone(), Value::String(value));
        format!("${name}")
    };
    let ehrs: Vec<String> = ehrs
        .into_iter()
        .map(|ehr| named("ehr", ehr.to_owned()))
        .collect();
    let links: Vec<String> = orders
        .into_iter()
        .map(|order| {
            let name = named("order", format!("{order}*"));
            format!("a/instruction_details/instruction_id/id/value LIKE {name}")
        })
        .collect();
    AdhocQueryExecute {
        q: format!(
            "SELECT a/instruction_details, a/ism_transition, a/time, v/uid/value, \
             v/commit_audit/time_committed/value \
             FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c CONTAINS ACTION a \
             WHERE e/ehr_id/value matches {{{}}} AND ({}) ORDER BY a/time/value DESC",
            ehrs.join(", "),
            links.join(" OR ")
        ),
        offset: None,
        fetch: Some(MOST.saturating_add(1)),
        query_parameters: Some(parameters),
        additional_properties: BTreeMap::new(),
    }
}

/// Reads the steps of `rows`.
fn read(rows: &[ResultSetRow]) -> Result<Acts, Unreadable> {
    let most = usize::try_from(MOST).unwrap_or(usize::MAX);
    let acts = rows
        .iter()
        .take(most)
        .map(|row| {
            let column = |index: usize| row.get(index).unwrap_or(&Value::Null);
            Act::read(
                column(0),
                column(1),
                column(2),
                Source {
                    version: column(3).as_str().ok_or(Unreadable("version"))?,
                    committed: column(4).as_str(),
                },
            )
        })
        .collect::<Result<Vec<Act>, Unreadable>>()?;
    Ok(if rows.len() > most {
        Acts::Newest(acts)
    } else {
        Acts::All(acts)
    })
}

/// Returns the versioned object the version `uid` is of.
fn container(uid: &str) -> &str {
    uid.split_once("::")
        .map_or(uid, |(container, _version)| container)
}

#[cfg(test)]
mod tests {
    use super::asked;
    use crate::cdr::ids::EhrId;
    use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

    #[test]
    fn one_query_asks_for_every_order_of_an_answer() {
        let ehr = EhrId::new("7d44b88c-4199-4bad-97dc-d78268e01398").expect("an EHR id");
        let versions: Vec<ObjectVersionId> = [
            "0a1b2c3d-0000-4000-8000-000000000001::cdr.example.org::2",
            "0a1b2c3d-0000-4000-8000-000000000002::cdr.example.org::1",
        ]
        .into_iter()
        .map(|uid| ObjectVersionId::new(uid).expect("a version"))
        .collect();
        let held: Vec<_> = versions.iter().map(|version| (&ehr, version)).collect();
        let request = asked(&held);
        openehr_query::parser::parse_str(&request.q).expect("the query is AQL");
        assert_eq!(2, request.q.matches("LIKE").count(), "{}", request.q);
        let parameters = request.query_parameters.expect("the parameters");
        assert_eq!(3, parameters.len(), "one EHR and two orders");
        assert!(
            parameters
                .values()
                .any(|value| value == "0a1b2c3d-0000-4000-8000-000000000001*"),
            "a link to any version of the order counts"
        );
    }
}
