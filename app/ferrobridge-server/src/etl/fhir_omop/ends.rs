// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The end a visit or a drug exposure gets when its resource states none
//! (`docs/architecture.md` §5.6): CDM v5.4 requires both dates and names how
//! each is reached, and the guide's maps leave them empty.
//!
//! A resource no rule fits keeps its empty column, so the writer's row check
//! refuses it. The run report counts each derived end by its rule.

#![expect(
    clippy::disallowed_types,
    reason = "a map's columns are read as the JSON the engine writes"
)]

use jiff::ToSpan;
use jiff::civil::Date;
use serde_json::{Map, Value};

use super::rows::{Clock, day};

/// The CDM concept "Still patient", which marks a visit as incomplete (CDM
/// v5.4 `visit_detail_end_date`; the guide's "Encounter to
/// `visit_occurrence`").
const STILL_PATIENT: i32 = 32220;

/// The codes of a v3 `ActCode` inpatient encounter, with its two kinds
/// (<https://terminology.hl7.org/CodeSystem-v3-ActCode.html>, `IMP`).
const INPATIENT: [&str; 3] = ["IMP", "ACUTE", "NONAC"];

/// Fills the end `columns` of `table` lacks from `resource`, and returns the
/// rule that gave it, `None` when the row has an end or no rule fits.
pub(super) fn derive(
    resource: &Value,
    table: &str,
    columns: &mut Map<String, Value>,
    clock: Clock<'_>,
) -> Option<&'static str> {
    match table {
        "visit_occurrence" => visit(resource, columns, clock),
        "drug_exposure" => drug(resource, columns, clock),
        _ => None,
    }
}

/// Fills the end of a visit.
///
/// NOTE: CDM v5.4 `visit_end_date`: an inpatient visit "ongoing at the date of ETL" ends on that
/// day, and an outpatient or emergency visit with no end ends when it starts.
fn visit(
    encounter: &Value,
    columns: &mut Map<String, Value>,
    clock: Clock<'_>,
) -> Option<&'static str> {
    if columns.contains_key("visit_end_date") {
        return None;
    }
    let start = start(columns, "visit_start", clock)?;
    let class = encounter.pointer("/class/code").and_then(Value::as_str)?;
    if !INPATIENT.contains(&class) {
        if let Some(time) = columns.get("visit_start_datetime").cloned() {
            columns.insert(String::from("visit_end_datetime"), time);
        }
        columns.insert(String::from("visit_end_date"), text(start));
        return Some("a visit that is no admission ends when it starts");
    }
    let begun = matches!(
        encounter.get("status").and_then(Value::as_str),
        Some("arrived" | "triaged" | "in-progress")
    );
    if !begun || clock.extracted < start {
        return None;
    }
    columns.insert(String::from("visit_end_date"), text(clock.extracted));
    columns.insert(
        String::from("visit_type_concept_id"),
        Value::from(STILL_PATIENT),
    );
    Some("a patient still admitted is written up to the day of the extract")
}

/// Fills the end of the drug exposure a `MedicationStatement` or a `Procedure`
/// writes.
///
/// A drug given in a procedure at one time is an administration, which the THEMIS
/// convention ends on the day it starts.
///
/// The THEMIS convention starts with the duration
/// (<https://ohdsi.github.io/Themis/drug_end_date_not_in_data.html>) and has no
/// step for a statement that gives none. FHIR R4 fills that silence: a
/// `dateTime` asserts one moment, a `Period` with no end "is ongoing", and an
/// `active` medication "is still being taken".
fn drug(
    resource: &Value,
    columns: &mut Map<String, Value>,
    clock: Clock<'_>,
) -> Option<&'static str> {
    if columns.contains_key("drug_exposure_end_date") {
        return None;
    }
    let start = start(columns, "drug_exposure_start", clock)?;
    match resource.get("resourceType").and_then(Value::as_str) {
        Some("Procedure") if resource.get("performedDateTime").is_some() => {
            columns.insert(String::from("drug_exposure_end_date"), text(start));
            return Some("a drug given in a procedure ends on that day");
        }
        Some("MedicationStatement") => {}
        _ => return None,
    }
    let (end, rule) = if let Some(days) = supply(resource) {
        let end = start.checked_add(days.checked_sub(1)?.days()).ok()?;
        (
            end,
            "a medication ends after the duration its dosage states",
        )
    } else if resource.get("effectiveDateTime").is_some() {
        (start, "a medication stated for one moment ends on that day")
    } else if resource.get("status").and_then(Value::as_str) == Some("active")
        && start <= clock.extracted
    {
        (
            clock.extracted,
            "a medication still taken is written up to the day of the extract",
        )
    } else {
        return None;
    };
    columns.insert(String::from("drug_exposure_end_date"), text(end));
    Some(rule)
}

/// Returns the days the one dosage of `statement` lasts, when it states a
/// whole number of days or weeks.
fn supply(statement: &Value) -> Option<i64> {
    let [dosage] = statement.get("dosage")?.as_array()?.as_slice() else {
        return None;
    };
    let bounds = dosage.pointer("/timing/repeat/boundsDuration")?;
    if bounds.get("comparator").is_some()
        || bounds.get("system").and_then(Value::as_str) != Some("http://unitsofmeasure.org")
    {
        return None;
    }
    let count = bounds
        .get("value")?
        .as_i64()
        .filter(|count| (1..=36_500).contains(count))?;
    match bounds.get("code")?.as_str()? {
        "d" => Some(count),
        "wk" => count.checked_mul(7),
        _ => None,
    }
}

/// Returns the day the row starts on, from the columns `prefix` names.
fn start(columns: &Map<String, Value>, prefix: &str, clock: Clock<'_>) -> Option<Date> {
    let stated = |name: &str| {
        columns
            .get(&format!("{prefix}_{name}"))
            .and_then(Value::as_str)
    };
    let text = stated("datetime")
        .filter(|text| text.contains('T'))
        .or_else(|| stated("date"))?;
    day(text, clock.zone)?.as_str().parse().ok()
}

/// Returns `date` as a map writes one.
fn text(date: Date) -> Value {
    Value::String(date.to_string())
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "the resources are FHIR JSON written for the case"
)]
mod tests {
    use jiff::civil::date;
    use jiff::tz::TimeZone;
    use serde_json::{Value, json};

    use super::derive;
    use crate::etl::fhir_omop::rows::Clock;

    /// The columns `resource` writes into `table` from `columns` in Amsterdam,
    /// for an extract of 10 April 2026, and whether a rule gave an end.
    fn derived(resource: &Value, table: &str, columns: &Value) -> (Value, bool) {
        let zone = TimeZone::get("Europe/Amsterdam").expect("a zone of the IANA database");
        let mut columns = columns.as_object().expect("the columns").clone();
        let clock = Clock {
            zone: &zone,
            extracted: date(2026, 4, 10),
            visited: None,
        };
        let rule = derive(resource, table, &mut columns, clock);
        (Value::Object(columns), rule.is_some())
    }

    /// The end day of an exposure `statement` starts on 1 April 2026.
    fn exposure(statement: &Value) -> Option<String> {
        let mut statement = statement.clone();
        statement["resourceType"] = json!("MedicationStatement");
        let columns = json!({"drug_exposure_start_date": "2026-04-01"});
        let (columns, _) = derived(&statement, "drug_exposure", &columns);
        columns["drug_exposure_end_date"]
            .as_str()
            .map(str::to_owned)
    }

    fn encounter(status: &str, class: &str) -> Value {
        json!({"resourceType": "Encounter", "status": status, "class": {"code": class}})
    }

    #[test]
    fn a_patient_still_admitted_is_written_up_to_the_extract() {
        let start = json!({"visit_start_date": "2026-04-01", "visit_type_concept_id": 32817});
        for class in ["IMP", "ACUTE", "NONAC"] {
            for status in ["arrived", "triaged", "in-progress"] {
                assert_eq!(
                    (
                        json!({"visit_start_date": "2026-04-01",
                               "visit_end_date": "2026-04-10",
                               "visit_type_concept_id": 32220}),
                        true
                    ),
                    derived(&encounter(status, class), "visit_occurrence", &start),
                    "{class} {status}"
                );
            }
        }
    }

    #[test]
    fn an_admission_with_an_unknown_end_gets_none() {
        let start = json!({"visit_start_date": "2026-04-01"});
        assert_eq!(
            (start.clone(), false),
            derived(&encounter("finished", "IMP"), "visit_occurrence", &start),
            "an admission that ended on a day the source leaves out"
        );
        let later = json!({"visit_start_date": "2026-04-11"});
        assert_eq!(
            (later.clone(), false),
            derived(&encounter("arrived", "IMP"), "visit_occurrence", &later),
            "an admission that starts after the extract"
        );
    }

    #[test]
    fn another_visit_ends_when_it_starts_on_the_day_of_the_zone() {
        let columns = json!({"visit_start_date": "2026-04-01",
                             "visit_start_datetime": "2026-04-01T22:30:00Z"});
        for (status, class) in [("in-progress", "EMER"), ("finished", "AMB")] {
            assert_eq!(
                (
                    json!({"visit_start_date": "2026-04-01",
                           "visit_start_datetime": "2026-04-01T22:30:00Z",
                           "visit_end_date": "2026-04-02",
                           "visit_end_datetime": "2026-04-01T22:30:00Z"}),
                    true
                ),
                derived(&encounter(status, class), "visit_occurrence", &columns)
            );
        }
    }

    #[test]
    fn a_stated_end_stays() {
        let visit = json!({"visit_start_date": "2026-04-01", "visit_end_date": "2026-04-03"});
        assert_eq!(
            (visit.clone(), false),
            derived(&encounter("in-progress", "IMP"), "visit_occurrence", &visit)
        );
        let drug = json!({"drug_exposure_start_date": "2026-04-01",
                          "drug_exposure_end_date": "2026-04-03"});
        let statement = json!({"resourceType": "MedicationStatement", "status": "active"});
        assert_eq!(
            (drug.clone(), false),
            derived(&statement, "drug_exposure", &drug)
        );
    }

    #[test]
    fn a_medication_ends_by_its_duration_then_its_moment_then_the_extract() {
        let lasting = |value: Value, code: &str| {
            json!({"status": "active", "effectiveDateTime": "2026-04-01",
                   "dosage": [{"timing": {"repeat": {"boundsDuration": {
                       "value": value, "system": "http://unitsofmeasure.org", "code": code}}}}]})
        };
        for (expected, statement) in [
            (Some("2026-04-07"), lasting(json!(7), "d")),
            (Some("2026-04-14"), lasting(json!(2), "wk")),
            (Some("2026-04-01"), lasting(json!(2.5), "d")),
            (Some("2026-04-01"), lasting(json!(1), "mo")),
            (
                Some("2026-04-01"),
                json!({"status": "active", "effectiveDateTime": "2026-04-01"}),
            ),
            (
                Some("2026-04-10"),
                json!({"status": "active", "effectivePeriod": {"start": "2026-04-01"}}),
            ),
            (
                None,
                json!({"status": "completed", "effectivePeriod": {"start": "2026-04-01"}}),
            ),
        ] {
            assert_eq!(expected, exposure(&statement).as_deref(), "{statement}");
        }
    }

    #[test]
    fn a_vaccination_gets_no_end_of_a_medication() {
        let columns = json!({"drug_exposure_start_date": "2026-04-01"});
        let vaccination = json!({"resourceType": "Immunization", "status": "active"});
        assert_eq!(
            (columns.clone(), false),
            derived(&vaccination, "drug_exposure", &columns)
        );
    }

    #[test]
    fn a_drug_given_in_a_procedure_ends_on_that_day() {
        let columns = json!({"drug_exposure_start_date": "2026-04-01"});
        let at = json!({"resourceType": "Procedure", "status": "completed",
                        "performedDateTime": "2026-04-01"});
        assert_eq!(
            (
                json!({"drug_exposure_start_date": "2026-04-01",
                       "drug_exposure_end_date": "2026-04-01"}),
                true
            ),
            derived(&at, "drug_exposure", &columns)
        );
        let open = json!({"resourceType": "Procedure", "status": "completed",
                          "performedPeriod": {"start": "2026-04-01"}});
        assert_eq!(
            (columns.clone(), false),
            derived(&open, "drug_exposure", &columns),
            "a period whose end the source leaves out"
        );
    }
}
