// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The R4 modifier elements that leave a resource in the load and change what
//! its rows say, which no map of the guide reads (`docs/architecture.md`
//! §5.6): `Patient.deceased[x]`, `Patient.active` and the clinical status of a
//! condition and of an allergy.
//!
//! The guide has a transformation evaluate each modifier element (§f2o-063)
//! and gives these no row, so what each writes is our own design over the CDM
//! and the THEMIS conventions for `DEATH`
//! (<https://ohdsi.github.io/Themis/death.html>).

#![expect(
    clippy::disallowed_types,
    reason = "the resources are read as the JSON the input holds"
)]

use jiff::civil::Date;
use serde_json::{Map, Value};

/// The EHR type concept the guide's maps write.
const EHR: i32 = 32817;

/// The code system of `AllergyIntolerance.clinicalStatus` (R4
/// allergyintolerance.html).
const ALLERGY_CLINICAL: &str = "http://terminology.hl7.org/CodeSystem/allergyintolerance-clinical";

/// The code system of `Condition.clinicalStatus` (R4 condition.html).
const CONDITION_CLINICAL: &str = "http://terminology.hl7.org/CodeSystem/condition-clinical";

/// What a resource states beside the row of its map.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Stated {
    /// The columns of the `DEATH` row of a patient who died on a known date.
    pub(super) death: Option<Map<String, Value>>,
    /// What the run report counts.
    pub(super) counted: Vec<&'static str>,
}

/// Reads the modifier elements of `resource`, whose map wrote `columns` into
/// `table`, and adds the ones the row has a place for.
pub(super) fn read(resource: &Value, table: &str, columns: &mut Map<String, Value>) -> Stated {
    match table {
        "person" => patient(resource),
        "condition_occurrence" => condition(resource, columns),
        "observation" => {
            // NOTE: FHIR R4 AllergyIntolerance.clinicalStatus says if the allergy is still there;
            // CDM `qualifier_source_value` is the column of OBSERVATION that qualifies its concept.
            if let Some(code) = clinical_status(resource, ALLERGY_CLINICAL) {
                columns.insert(String::from("qualifier_concept_id"), Value::from(0));
                columns.insert(String::from("qualifier_source_value"), Value::from(code));
            }
            Stated::default()
        }
        _ => Stated::default(),
    }
}

/// Returns the death `patient` states, and what its record counts under.
fn patient(patient: &Value) -> Stated {
    let mut stated = Stated::default();
    if patient.get("active") == Some(&Value::Bool(false)) {
        stated
            .counted
            .push("a patient record no longer in use, loaded as any other");
    }
    if patient.get("deceasedBoolean") == Some(&Value::Bool(true)) {
        // NOTE: THEMIS, "How to populate the death date when it is missing from the source data":
        // with no realistic date, "do not create a record in the Death table".
        stated
            .counted
            .push("a death with no date, which writes no DEATH row");
    }
    let Some(died) = patient.get("deceasedDateTime").and_then(Value::as_str) else {
        return stated;
    };
    let date = last_day(died).unwrap_or_else(|| died.to_owned());
    if date != died {
        stated
            .counted
            .push("a death known by its month or year, written on the last day of it");
    }
    let mut columns = Map::from_iter([
        (
            String::from("person_id"),
            patient.get("id").cloned().unwrap_or_default(),
        ),
        (String::from("death_date"), Value::from(date)),
        (String::from("death_type_concept_id"), Value::from(EHR)),
    ]);
    if died.contains('T') {
        columns.insert(String::from("death_datetime"), Value::from(died));
    }
    stated.death = Some(columns);
    stated
}

/// Returns the last day of the month or the year `text` names, `None` when it
/// names neither.
///
/// THEMIS, "How to populate the death date when you only have the year or year
/// and month": "the last day of the month", and December for a year.
fn last_day(text: &str) -> Option<String> {
    let first = match text.len() {
        4 => format!("{text}-12-01"),
        7 => format!("{text}-01"),
        _ => return None,
    };
    let first: Date = first.parse().ok()?;
    Some(first.last_of_month().to_string())
}

/// Counts a condition that is over when `columns` hold no end for it.
fn condition(condition: &Value, columns: &Map<String, Value>) -> Stated {
    let over = matches!(
        clinical_status(condition, CONDITION_CLINICAL),
        Some("inactive" | "remission" | "resolved")
    );
    let mut stated = Stated::default();
    if over && !columns.contains_key("condition_end_date") {
        stated
            .counted
            .push("a condition that is over, with no end date");
    }
    stated
}

/// Returns the code of `system` in the clinical status of `resource`.
fn clinical_status<'a>(resource: &'a Value, system: &str) -> Option<&'a str> {
    resource
        .pointer("/clinicalStatus/coding")?
        .as_array()?
        .iter()
        .find(|coding| coding.get("system").and_then(Value::as_str) == Some(system))?
        .get("code")?
        .as_str()
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::{Stated, last_day, read};

    /// What `resource` states beside a row of `table` with `columns`.
    fn stated(resource: &Value, table: &str, columns: &Value) -> (Stated, Map<String, Value>) {
        let mut columns = columns.as_object().cloned().expect("columns");
        (read(resource, table, &mut columns), columns)
    }

    #[test]
    fn a_month_or_a_year_is_written_on_its_last_day() {
        for (text, expected) in [
            ("2024", Some("2024-12-31")),
            ("2024-02", Some("2024-02-29")),
            ("2026-11", Some("2026-11-30")),
            ("2024-02-03", None),
            ("2024-02-03T10:00:00Z", None),
            ("2024-13", None),
        ] {
            assert_eq!(expected, last_day(text).as_deref(), "{text}");
        }
    }

    #[test]
    fn a_death_with_no_date_writes_no_row_and_is_counted() {
        let patient = |died: bool| json!({"id": "1", "deceasedBoolean": died});
        let (read, _) = stated(&patient(true), "person", &json!({}));
        assert_eq!(None, read.death);
        assert_eq!(
            vec!["a death with no date, which writes no DEATH row"],
            read.counted
        );
        let (read, _) = stated(&patient(false), "person", &json!({}));
        assert_eq!(Stated::default(), read, "a person who is alive");
    }

    #[test]
    fn a_record_no_longer_in_use_is_counted_and_an_active_one_is_not() {
        for (active, expected) in [
            (
                false,
                vec!["a patient record no longer in use, loaded as any other"],
            ),
            (true, vec![]),
        ] {
            let (read, _) = stated(&json!({"id": "1", "active": active}), "person", &json!({}));
            assert_eq!(expected, read.counted, "active {active}");
        }
    }

    #[test]
    fn only_a_condition_that_is_over_with_no_end_is_counted() {
        let condition = |code: &str| {
            json!({"clinicalStatus": {"coding": [
                {"system": "http://terminology.hl7.org/CodeSystem/condition-clinical", "code": code}]}})
        };
        let open = json!({});
        let ended = json!({"condition_end_date": "2024-02-03"});
        for (code, columns, expected) in [
            ("inactive", &open, 1),
            ("remission", &open, 1),
            ("resolved", &open, 1),
            ("resolved", &ended, 0),
            ("active", &open, 0),
            ("recurrence", &open, 0),
            ("relapse", &open, 0),
        ] {
            let (read, _) = stated(&condition(code), "condition_occurrence", columns);
            assert_eq!(expected, read.counted.len(), "{code} with {columns}");
        }
    }

    #[test]
    fn an_observation_that_is_no_allergy_gets_no_qualifier() {
        let (_, columns) = stated(&json!({"status": "final"}), "observation", &json!({}));
        assert!(columns.is_empty(), "{columns:?}");
    }
}
