// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Race and ethnicity of a `Patient`, which no R4 map of the guide reads
//! (`docs/architecture.md` §5.6).
//!
//! The guide gives the rules on its page "Populating Race and Ethnicity"
//! (<https://hl7.org/fhir/uv/omop/2.0.0/en/RaceAndEthnicity.html>): one value
//! fills the column of `PERSON`, several fill `OBSERVATION` rows, and a value
//! that says "unknown" fills neither. The route reads the two US Core
//! extensions that page names.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are read as the JSON the input holds"
)]

use std::collections::BTreeMap;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use omop_cdm::vocabulary::ConceptId;
use serde_json::{Map, Value};

use super::input::resource_type;
use super::rows::{Stop, day};
use super::screen::{Verdict, screen};
use super::tally::Untranslated;
use super::values::{Answer, ETHNICITY, RACE, ValueMap, ValueSource};

/// The concept "Race" of the rows that split several races or ethnicities;
/// "Themis uses this single observation concept to split both".
const SPLIT: ConceptId = ConceptId::new(4_013_886);

/// The concept "More than one race" of `PERSON.race_concept_id`. The Ethnicity
/// domain has no such concept.
const SEVERAL_RACES: ConceptId = ConceptId::new(1_546_847);

/// The EHR type concept the guide's maps write.
const EHR: i32 = 32817;

/// The characters a `*_source_value` column holds, `varchar(50)` in CDM v5.4.
const WIDTH: usize = 50;

/// One attribute of a person.
struct Attribute {
    /// The US Core extension that states it.
    url: &'static str,
    /// What the names of its columns begin with.
    prefix: &'static str,
    /// The map of its category codes.
    map: &'static ValueMap,
    /// The concept of a person with several values, when there is one.
    several: Option<ConceptId>,
}

/// The attributes the route reads.
static ATTRIBUTES: [Attribute; 2] = [
    Attribute {
        url: "http://hl7.org/fhir/us/core/StructureDefinition/us-core-race",
        prefix: "race",
        map: &RACE,
        several: Some(SEVERAL_RACES),
    },
    Attribute {
        url: "http://hl7.org/fhir/us/core/StructureDefinition/us-core-ethnicity",
        prefix: "ethnicity",
        map: &ETHNICITY,
        several: None,
    },
];

/// What a `Patient` states beside its `PERSON` row.
#[derive(Debug, Default)]
pub(super) struct Stated {
    /// The columns of an `OBSERVATION` for each of several values.
    pub(super) observations: Vec<Map<String, Value>>,
    /// The codes that no concept answered.
    pub(super) untranslated: Vec<Untranslated>,
    /// How many of several values were left out, since no visit dates them.
    pub(super) undated: u64,
}

/// Fills the race and the ethnicity of `columns` from `patient`, whose last
/// visit was on `visited`.
///
/// # Errors
///
/// Returns [`Stop::Value`] when the terminology server or the vocabulary does
/// not answer.
pub(super) async fn fill<V: ValueSource>(
    values: &V,
    patient: &Value,
    visited: Option<Date>,
    columns: &mut Map<String, Value>,
) -> Result<Stated, Stop> {
    let mut stated = Stated::default();
    let id = patient.get("id").cloned().unwrap_or_default();
    for attribute in &ATTRIBUTES {
        let Some(extension) = extension(patient, attribute.url) else {
            continue;
        };
        let mut concepts: BTreeMap<ConceptId, &str> = BTreeMap::new();
        for code in codes(extension, "ombCategory", attribute.map.system()) {
            match values
                .concept(attribute.map, code)
                .await
                .map_err(Stop::Value)?
            {
                Answer::Concept(concept) => {
                    concepts.entry(concept).or_insert(code);
                }
                answer => stated.untranslated.push(Untranslated {
                    map: attribute.map,
                    code: code.to_owned(),
                    not_standard: answer == Answer::NotStandard,
                }),
            }
        }
        let concept = match (concepts.len(), attribute.several) {
            (1, _) => concepts.keys().next().copied(),
            (0, _) | (_, None) => None,
            (_, Some(several)) => standard(values, several).await?,
        };
        let prefix = attribute.prefix;
        let written = concept.unwrap_or(ConceptId::NO_MATCHING_CONCEPT).get();
        columns.insert(format!("{prefix}_concept_id"), Value::from(written));
        columns.insert(format!("{prefix}_source_concept_id"), Value::from(0));
        if let Some(source) = source_value(extension) {
            columns.insert(format!("{prefix}_source_value"), Value::String(source));
        }
        if concepts.len() < 2 {
            continue;
        }
        let Some(date) = visited else {
            let left = u64::try_from(concepts.len()).unwrap_or(u64::MAX);
            stated.undated = stated.undated.saturating_add(left);
            continue;
        };
        let split = standard(values, SPLIT)
            .await?
            .unwrap_or(ConceptId::NO_MATCHING_CONCEPT);
        for (concept, code) in concepts {
            stated.observations.push(Map::from_iter([
                (String::from("person_id"), id.clone()),
                (
                    String::from("observation_concept_id"),
                    Value::from(split.get()),
                ),
                (
                    String::from("observation_date"),
                    Value::String(date.to_string()),
                ),
                (
                    String::from("observation_type_concept_id"),
                    Value::from(EHR),
                ),
                (
                    String::from("value_as_concept_id"),
                    Value::from(concept.get()),
                ),
                (String::from("value_source_value"), Value::from(code)),
            ]));
        }
    }
    Ok(stated)
}

/// Returns `concept` when the loaded vocabulary holds it as a valid Standard
/// one, since a `*_concept_id` column takes no other (§f2o-031).
async fn standard<V: ValueSource>(
    values: &V,
    concept: ConceptId,
) -> Result<Option<ConceptId>, Stop> {
    let held = values.is_standard(concept).await.map_err(Stop::Value)?;
    Ok(held.then_some(concept))
}

/// Returns the extension `url` of `patient`.
fn extension<'a>(patient: &'a Value, url: &str) -> Option<&'a Value> {
    patient
        .get("extension")?
        .as_array()?
        .iter()
        .find(|extension| extension.get("url").and_then(Value::as_str) == Some(url))
}

/// Returns the parts of a complex `extension`, each with its name.
fn parts(extension: &Value) -> impl Iterator<Item = (&str, &Value)> {
    extension
        .get("extension")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|part| Some((part.get("url")?.as_str()?, part)))
}

/// Returns the codes of `system` in the parts of `extension` named `name`. A
/// null flavour is a code of another system, so it names no value.
fn codes<'a>(
    extension: &'a Value,
    name: &'a str,
    system: &'a str,
) -> impl Iterator<Item = &'a str> {
    parts(extension)
        .filter(move |(part, _)| *part == name)
        .filter_map(|(_, part)| part.get("valueCoding"))
        .filter(move |coding| coding.get("system").and_then(Value::as_str) == Some(system))
        .filter_map(|coding| coding.get("code")?.as_str())
}

/// Returns every code of `extension` in one text, null flavours included, and
/// its own text when it has no code. A code that no longer fits its column is
/// left out whole, and a text is cut to it.
fn source_value(extension: &Value) -> Option<String> {
    let mut source = String::new();
    for name in ["ombCategory", "detailed"] {
        for code in parts(extension)
            .filter(|(part, _)| *part == name)
            .filter_map(|(_, part)| part.pointer("/valueCoding/code")?.as_str())
        {
            let between = if source.is_empty() { "" } else { "; " };
            let length = [source.as_str(), between, code]
                .iter()
                .map(|text| text.chars().count())
                .sum::<usize>();
            if length <= WIDTH {
                source.push_str(between);
                source.push_str(code);
            }
        }
    }
    if !source.is_empty() {
        return Some(source);
    }
    parts(extension)
        .find(|(part, _)| *part == "text")
        .and_then(|(_, part)| part.get("valueString")?.as_str())
        .map(|text| text.trim().chars().take(WIDTH).collect())
        .filter(|text: &String| !text.is_empty())
}

/// Returns the day of the last visit of each patient in `resources`, by the
/// reference that names the patient, read in `zone`.
///
/// The guide dates the rows of several races by "the person's most recent
/// visit in the source data"; an encounter that writes no visit is none.
pub(super) fn last_visits(
    resources: &[(usize, &Value)],
    zone: &TimeZone,
) -> BTreeMap<String, Date> {
    let mut visits: BTreeMap<String, Date> = BTreeMap::new();
    for (_place, encounter) in resources {
        if resource_type(encounter) != Some("Encounter")
            || screen(encounter, "Encounter") != Verdict::Admitted
        {
            continue;
        }
        let text = |pointer: &str| encounter.pointer(pointer).and_then(Value::as_str);
        let (Some(patient), Some(start)) = (text("/subject/reference"), text("/period/start"))
        else {
            continue;
        };
        // NOTE: a start that names no day dates no visit, and its own map refuses the encounter.
        let Some(start) = day(start, zone).and_then(|day| day.as_str().parse().ok()) else {
            continue;
        };
        visits
            .entry(patient.to_owned())
            .and_modify(|last| *last = (*last).max(start))
            .or_insert(start);
    }
    visits
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use jiff::tz::TimeZone;
    use serde_json::{Value, json};

    use super::{last_visits, source_value};

    fn category(system: &str, code: &str) -> Value {
        json!({"url": "ombCategory", "valueCoding": {"system": system, "code": code}})
    }

    #[test]
    fn the_source_value_holds_every_code_and_else_the_text() {
        let cdc = "urn:oid:2.16.840.1.113883.6.238";
        let flavour = "http://terminology.hl7.org/CodeSystem/v3-NullFlavor";
        let text = json!({"url": "text", "valueString": " Declined to answer "});
        for (parts, expected) in [
            (
                json!([category(cdc, "2028-9"), category(flavour, "ASKU"), text]),
                Some("2028-9; ASKU"),
            ),
            (json!([text]), Some("Declined to answer")),
            (json!([]), None),
        ] {
            assert_eq!(
                expected,
                source_value(&json!({"extension": parts})).as_deref(),
                "{parts}"
            );
        }
        let many: Vec<Value> = (0..9).map(|_| category(cdc, "2106-3")).collect();
        let source = source_value(&json!({"extension": many})).expect("a value");
        assert_eq!(["2106-3"; 6].join("; "), source, "no code is cut in two");
    }

    #[test]
    fn the_last_visit_is_the_latest_encounter_that_began() {
        let encounter = |status: &str, start: &str| {
            json!({"resourceType": "Encounter", "status": status,
                   "subject": {"reference": "Patient/1"}, "period": {"start": start}})
        };
        let resources = [
            encounter("finished", "2024-11-02T23:30:00Z"),
            encounter("finished", "2023-01-01"),
            encounter("planned", "2030-01-01"),
        ];
        let zone = TimeZone::get("Europe/Amsterdam").expect("a zone of the IANA database");
        let visits = last_visits(&resources.iter().enumerate().collect::<Vec<_>>(), &zone);
        assert_eq!(Some(&date(2024, 11, 3)), visits.get("Patient/1"));
    }
}
