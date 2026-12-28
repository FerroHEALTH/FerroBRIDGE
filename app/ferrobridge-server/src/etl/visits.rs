// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The derived visits: the rows of the configured visit query, grouped by
//! EHR and source, each spanning the earliest start to the latest end.
//!
//! A start or an end is an ISO 8601 date or date and time as openEHR writes
//! a `DV_DATE_TIME` value. The CDM `datetime` carries no zone, so each is read
//! as the wall clock of `[etl] time_zone` ([`in_zone`]), and the earliest and
//! latest are compared on that clock. A value
//! without a full calendar date refuses its row: a required date is never
//! filled in, and neither is a start the bridge filled itself, when the query
//! selects the `visit_audit` that says so. No specification governs the grouping or the reading: our own
//! design (the CDM leaves visits to the ETL,
//! <https://ohdsi.github.io/CommonDataModel/cdm54.html#visit_occurrence>).

#![expect(
    clippy::disallowed_types,
    reason = "the ETL reads openEHR result sets and canonical JSON from the CDR"
)]

use crate::aql::CheckedQuery;
use jiff::tz::TimeZone;
use omocl::engine::clock::in_zone;
use omop_cdm::graph::{
    key::MappingName, key::Visit, key::VisitKey, key::VisitSource, report::Refusal,
};
use omop_cdm::value::{CdmDate, CdmDatetime};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_mapping_core::composition::audit::names_filled;
use openehr_mapping_core::composition::filled::START;
use std::collections::BTreeMap;

/// The mapping name the report files visit refusals under.
pub const VISIT_MAPPING: &str = "visits";

/// What an operator is told of a visit query that cannot see a filled start.
pub const FILLED_STARTS: &str = "etl.visits.aql reads the start of the composition and does not select `c/feeder_audit AS visit_audit`, so a start the bridge filled in opens a visit as if somebody had stated it";

/// One end of a visit as the source wrote it, read into CDM forms.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Moment {
    /// The wall-clock form, `YYYY-MM-DD` or `YYYY-MM-DDThh:mm:ss[.f]`, which
    /// orders the moments.
    local: String,
    /// The date.
    date: CdmDate,
    /// The date and time, when the value carries a time.
    datetime: Option<CdmDatetime>,
}

/// Reads `text` as a moment of `zone`, or `None` when it carries no full date.
fn moment(text: &str, zone: &TimeZone) -> Option<Moment> {
    let local = in_zone(text, zone)?;
    let date = CdmDate::new(local.get(..10)?).ok()?;
    // NOTE: no specification governs this: our own design; a value that is no
    // CDM datetime after its date is refused whole rather than cut to its date.
    let datetime = if local.len() > 10 {
        Some(CdmDatetime::new(&local).ok()?)
    } else {
        None
    };
    Some(Moment {
        local,
        date,
        datetime,
    })
}

/// The visits one query answered, and the rows it refused.
#[derive(Debug, Default)]
pub struct Visits {
    /// The visits, by key.
    pub visits: Vec<Visit>,
    /// The rows refused, and why.
    pub refusals: Vec<Refusal>,
}

/// Returns a refusal of a visit row.
fn refused(reason: String) -> Refusal {
    let refusal = Refusal::new(reason);
    match MappingName::new(VISIT_MAPPING) {
        Ok(mapping) => refusal.with_mapping(mapping),
        Err(_) => refusal,
    }
}

/// Returns the refusal of a visit whose person has no `PERSON` row when the run ends.
#[must_use]
pub fn without_person() -> Refusal {
    refused(String::from(
        "a visit is not written: its person has no PERSON row, and no composition of the run wrote one",
    ))
    .with_element("ehr_id")
}

/// Returns the text of cell `projection` of `row`.
fn text<'r>(
    query: &CheckedQuery,
    row: &'r [serde_json::Value],
    projection: &'static str,
) -> Result<&'r str, Refusal> {
    query
        .column(projection)
        .and_then(|position| row.get(position))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| refused(format!("the visit row carries no text `{projection}`")))
}

/// Groups `rows` of `query` into visits, each written in `zone`.
#[must_use]
pub fn group(query: &CheckedQuery, rows: &[Vec<serde_json::Value>], zone: &TimeZone) -> Visits {
    let mut spans: BTreeMap<VisitKey, (Moment, Moment)> = BTreeMap::new();
    let mut refusals = Vec::new();
    for row in rows {
        let read = || -> Result<(VisitKey, Moment, Moment), Refusal> {
            let ehr = HierObjectId::new(text(query, row, "ehr_id")?)
                .map_err(|error| refused(format!("the visit row's ehr_id: {error}")))?;
            let source = VisitSource::new(text(query, row, "visit_source")?)
                .map_err(|error| refused(format!("the visit row's visit_source: {error}")))?;
            let audit = query
                .column("visit_audit")
                .filter(|_| query.starts_at_context())
                .and_then(|position| row.get(position));
            let begin = text(query, row, "visit_start")?;
            if audit.is_some_and(|audit| names_filled(audit, START, begin)) {
                return Err(refused(String::from(
                    "visit_start is a time the bridge filled in, and nobody stated a start",
                ))
                .with_element("visit_start"));
            }
            let start = moment(begin, zone).ok_or_else(|| {
                refused(String::from("visit_start carries no date the CDM can hold"))
                    .with_element("visit_start")
            })?;
            let end = moment(text(query, row, "visit_end")?, zone).ok_or_else(|| {
                refused(String::from("visit_end carries no date the CDM can hold"))
                    .with_element("visit_end")
            })?;
            Ok((VisitKey::new(ehr, source), start, end))
        };
        match read() {
            Ok((key, start, end)) => {
                let span = spans
                    .entry(key)
                    .or_insert_with(|| (start.clone(), end.clone()));
                if start < span.0 {
                    span.0 = start;
                }
                if end > span.1 {
                    span.1 = end;
                }
            }
            Err(refusal) => refusals.push(refusal),
        }
    }
    let mut visits = Vec::with_capacity(spans.len());
    for (key, (start, end)) in spans {
        match Visit::new(key, (start.date, start.datetime), (end.date, end.datetime)) {
            Ok(visit) => visits.push(visit),
            Err(error) => refusals.push(refused(error.to_string())),
        }
    }
    Visits { visits, refusals }
}

#[cfg(test)]
mod tests {
    use super::{group, moment};
    use crate::aql::{CheckedQuery, Query};
    use jiff::tz::Offset;
    use jiff::tz::TimeZone;
    use omop_cdm::value::{CdmDate, CdmDatetime};
    use serde_json::json;

    /// A visit query with the four projections.
    const VISITS: &str = "SELECT e/ehr_id/value AS ehr_id, c/context/other_context/items[at0001]/value/value AS visit_source, \
        c/context/start_time/value AS visit_start, c/context/end_time/value AS visit_end, \
        v/uid/value AS visit_version \
        FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c ORDER BY c/context/start_time/value, v/uid/value";

    #[test]
    fn a_moment_reads_in_the_zone_and_a_partial_date_as_nothing() {
        let zone = TimeZone::fixed(Offset::constant(2));
        let read = |text: &str| moment(text, &zone).map(|at| (at.date, at.datetime));
        let expected = (
            CdmDate::new("2026-06-15").expect("a date"),
            Some(CdmDatetime::new("2026-06-15T00:30:00").expect("a datetime")),
        );
        assert_eq!(Some(expected.clone()), read("2026-06-14T22:30:00Z"));
        assert_eq!(Some(expected), read("2026-06-15T00:30:00+02:00"));
        assert!(
            moment("2026-06", &zone).is_none(),
            "a partial date is no CDM date"
        );
    }

    #[test]
    fn a_start_the_bridge_filled_opens_no_visit() {
        let text = VISITS.replace(
            "v/uid/value AS visit_version",
            "c/feeder_audit AS visit_audit, v/uid/value AS visit_version",
        );
        let query = CheckedQuery::new(Query::Visits, &text).expect("the query checks");
        let start = "2026-06-14T10:00:00Z";
        let named = |with: serde_json::Value| {
            json!({
                "feeder_system_item_ids": [{"id": "/context/start_time", "type": "defaulted"}],
                "feeder_system_audit": {
                    "system_id": "bridge",
                    "time": {"value": "2026-06-14T12:00:00Z"},
                    "other_details": {"items": [{
                        "archetype_node_id": "at0002",
                        "name": {"value": "/context/start_time"},
                        "value": with
                    }]}
                }
            })
        };
        let row = |audit: serde_json::Value| {
            vec![
                json!("ehr-1"),
                json!("enc-1"),
                json!(start),
                json!("2026-06-15T10:00:00Z"),
                audit,
            ]
        };
        let zone = TimeZone::fixed(Offset::constant(0));
        let earlier = json!({
            "feeder_system_item_ids": [{"id": "/context/start_time", "type": "defaulted"}],
            "feeder_system_audit": {"system_id": "bridge"}
        });
        for audit in [named(json!({"value": start})), earlier] {
            let filled = group(&query, &[row(audit)], &zone);
            assert_eq!((0, 1), (filled.visits.len(), filled.refusals.len()));
        }
        let corrected = named(json!({"value": "2026-06-14T11:00:00Z"}));
        for audit in [corrected, serde_json::Value::Null] {
            let stated = group(&query, &[row(audit)], &zone);
            assert_eq!((1, 0), (stated.visits.len(), stated.refusals.len()));
        }
    }

    #[test]
    fn a_query_that_cannot_see_a_filled_start_says_so() {
        let checked = |text: &str| CheckedQuery::new(Query::Visits, text).expect("the query");
        assert!(checked(VISITS).trusts_filled_starts());
        let seen = VISITS.replace(
            "v/uid/value AS visit_version",
            "c/feeder_audit AS visit_audit, v/uid/value AS visit_version",
        );
        assert!(!checked(&seen).trusts_filled_starts());
        let elsewhere = VISITS.replace(
            "c/context/start_time/value AS visit_start",
            "c/context/other_context/items[at0002]/value/value AS visit_start, c/context/start_time/value AS begun",
        );
        assert!(!checked(&elsewhere).trusts_filled_starts());
    }

    #[test]
    fn rows_group_by_ehr_and_source_from_the_first_start_to_the_last_end() {
        let query = CheckedQuery::new(Query::Visits, VISITS).expect("the query checks");
        let rows = vec![
            vec![
                json!("ehr-1"),
                json!("enc-1"),
                json!("2026-06-14T10:00:00+02:00"),
                json!("2026-06-14T11:00:00+02:00"),
            ],
            vec![
                json!("ehr-1"),
                json!("enc-1"),
                json!("2026-06-13T09:00:00+02:00"),
                json!("2026-06-15T08:00:00+02:00"),
            ],
            vec![
                json!("ehr-1"),
                json!("enc-2"),
                json!("2026-06-20"),
                json!("2026-06-21"),
            ],
            vec![
                json!("ehr-1"),
                json!("enc-3"),
                json!("2026-06-20"),
                serde_json::Value::Null,
            ],
        ];
        let visits = group(&query, &rows, &TimeZone::fixed(Offset::constant(2)));
        assert_eq!(2, visits.visits.len());
        let first = visits.visits.first().expect("one visit");
        assert_eq!("2026-06-13", first.start().as_str());
        assert_eq!("2026-06-15", first.end().as_str());
        assert_eq!(
            Some("2026-06-15T08:00:00"),
            first.end_datetime().map(CdmDatetime::as_str)
        );
        assert_eq!(
            1,
            visits.refusals.len(),
            "the visit without an end is refused"
        );
    }
}
