// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `NOTE` a text result goes to when its column is too narrow
//! (`docs/architecture.md` §5.6).
//!
//! A cut result can say the opposite of the whole one, so none is cut. The
//! guide has content with no representable target go to the note domain "with a
//! type concept identifying its origin, rather than discarding it silently"
//! (§f2o-081); that the width decides is our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a map's columns are read as the JSON the engine writes"
)]

use omop_cdm::meta::TableMeta;
use omop_cdm::vocabulary::ConceptId;
use serde_json::{Map, Value};

/// The EHR type concept the guide's maps write.
const EHR: i32 = 32817;

/// The encoding concept of UTF-8 (CDM v5.4 Field Level CSV,
/// `encoding_concept_id`).
const UTF_8: i32 = 32678;

/// The column of a `NOTE` that names the row it belongs to.
pub(super) const EVENT: &str = "note_event_id";

/// The column that names the table and field [`EVENT`] is the id of.
pub(super) const EVENT_FIELD: &str = "note_event_field_concept_id";

/// Takes the text result out of `columns` of `table` when it does not fit its
/// column, and returns the columns of the `NOTE` that holds it whole.
///
/// `field` is the concept of the table's key column; the note names its row in
/// the two event columns only with it, since the id alone names no table.
pub(super) fn split(
    (table, field): (&TableMeta, Option<ConceptId>),
    columns: &mut Map<String, Value>,
) -> Option<Map<String, Value>> {
    let result = match table.name {
        "observation" => "value_as_string",
        "measurement" => "value_source_value",
        _ => return None,
    };
    let width: usize = table
        .column(result)?
        .cdm_datatype
        .strip_prefix("varchar(")?
        .strip_suffix(')')?
        .parse()
        .ok()?;
    if columns.get(result)?.as_str()?.chars().count() <= width {
        return None;
    }
    let text = columns.remove(result)?;
    // NOTE: OMOP CDM v5.4; both class and language are required, and 0 is "No matching concept",
    // since the resource states neither as an OHDSI concept.
    let mut note = Map::from_iter([
        (String::from("note_text"), text),
        (String::from("note_type_concept_id"), Value::from(EHR)),
        (String::from("note_class_concept_id"), Value::from(0)),
        (String::from("encoding_concept_id"), Value::from(UTF_8)),
        (String::from("language_concept_id"), Value::from(0)),
    ]);
    if let Some(field) = field {
        note.insert(EVENT_FIELD.to_owned(), Value::from(field.get()));
    }
    let name = table.name;
    for (from, to) in [
        ("person_id", "person_id"),
        ("visit_occurrence_id", "visit_occurrence_id"),
        ("provider_id", "provider_id"),
        (&*format!("{name}_date"), "note_date"),
        (&*format!("{name}_datetime"), "note_datetime"),
        (&*format!("{name}_source_value"), "note_source_value"),
    ] {
        if let Some(value) = columns.get(from) {
            note.insert(to.to_owned(), value.clone());
        }
    }
    Some(note)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "the columns are JSON written for the case"
)]
mod tests {
    use omop_cdm::graph::row::cdm_table;
    use omop_cdm::vocabulary::ConceptId;
    use serde_json::{Value, json};

    use super::{EVENT_FIELD, split};

    /// What stays in `table` of `columns`, and the note, with no concept for the
    /// key column.
    fn parts(table: &str, columns: &Value) -> (Value, Option<Value>) {
        let mut columns = columns.as_object().expect("the columns").clone();
        let table = cdm_table(table).expect("a CDM table");
        let note = split((table, None), &mut columns).map(Value::Object);
        (Value::Object(columns), note)
    }

    #[test]
    fn a_result_as_wide_as_its_column_stays() {
        for (table, column, width) in [
            ("observation", "value_as_string", 60),
            ("measurement", "value_source_value", 50),
        ] {
            let fits = json!({column: "é".repeat(width)});
            assert_eq!((fits.clone(), None), parts(table, &fits), "{table}");
            let wide = "é".repeat(width + 1);
            let (left, note) = parts(table, &json!({column: wide}));
            assert_eq!(json!({}), left, "{table} holds no cut text");
            assert_eq!(
                Some(wide.as_str()),
                note.expect("a note")["note_text"].as_str(),
                "{table}"
            );
        }
    }

    #[test]
    fn a_note_names_the_field_of_its_row_when_the_vocabulary_does() {
        let table = cdm_table("observation").expect("a CDM table");
        for (field, expected) in [
            (Some(ConceptId::new(1_990_101)), Some(1_990_101)),
            (None, None),
        ] {
            let mut columns = json!({"value_as_string": "No sign of ".repeat(9)});
            let columns = columns.as_object_mut().expect("the columns");
            let note = split((table, field), columns).expect("a note");
            assert_eq!(expected, note.get(EVENT_FIELD).and_then(Value::as_i64));
        }
    }

    #[test]
    fn a_note_names_the_person_the_visit_and_the_time_of_its_observation() {
        let text = "No sign of ".repeat(9);
        let (left, note) = parts(
            "observation",
            &json!({"person_id": "p-1", "visit_occurrence_id": "e-1", "provider_id": "d-1",
                    "observation_concept_id": 7, "observation_date": "2026-04-01",
                    "observation_datetime": "2026-04-01T10:00:00Z",
                    "observation_source_value": "11341-5", "value_as_string": text}),
        );
        assert_eq!(Some(7), left["observation_concept_id"].as_i64());
        assert_eq!(
            Some(
                json!({"person_id": "p-1", "visit_occurrence_id": "e-1", "provider_id": "d-1",
                        "note_date": "2026-04-01", "note_datetime": "2026-04-01T10:00:00Z",
                        "note_source_value": "11341-5", "note_text": text,
                        "note_type_concept_id": 32817, "note_class_concept_id": 0,
                        "encoding_concept_id": 32678, "language_concept_id": 0})
            ),
            note
        );
    }
}
