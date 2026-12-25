// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `fhir-omop-suite` conformance corpus: the R4 assertions of the
//! reference test suite the HL7 FHIR to OMOP guide points to (§f2o-120), over
//! the route (`docs/specs/fhir-to-omop-suite/PROVENANCE.md`).
//!
//! The suite drives its own maps over HTTP. Here each input goes through the
//! route's own guide, and each assertion is stated once in [`GROUPS`] against
//! the rows the route commits. An assertion about an id holds when the row
//! stands: the writer assigns every id, and the suite's maps write a
//! placeholder. The suite splits a blood pressure over three maps, and the
//! guide's one map writes the same three rows. The inputs and the names of
//! the assertions are read from the suite's own file, so an assertion the
//! table lacks fails the test.

#![expect(
    clippy::disallowed_types,
    reason = "the suite's inputs are FHIR JSON read at the test seam"
)]

use crate::fhir_omop::reading;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::PathBuf;

use ferrobridge_server::etl::fhir_omop::guide::Guide;
use ferrobridge_server::etl::fhir_omop::keys::{self, System};
use ferrobridge_server::etl::fhir_omop::rows::{self, Clock};
use ferrobridge_server::etl::fhir_omop::screen::{Verdict, screen};
use ferrobridge_testkit::conformance::{Case, Corpus, record};
use jiff::civil::date;
use jiff::tz::TimeZone;
use omop_cdm::graph::row::{Cell, Reference, Row, Value};

use self::assertions::GROUPS;
use super::route::Fixture;
use super::values::Package;
use super::workspace;
use crate::structuremap::omop_guide::patched;

mod assertions;

/// What an assertion of the suite requires of a row.
#[derive(Debug, Clone, Copy)]
enum Expect {
    /// The map writes the row, whose id the writer assigns.
    Row,
    /// The column holds a value.
    Held(&'static str),
    /// The column holds this value, or names this resource.
    Is(&'static str, &'static str),
    /// The column is absent or holds an integer.
    IntegerOrAbsent(&'static str),
    /// The systolic and the diastolic pressure are two rows.
    TwoRows,
}

/// The assertions one class of the suite makes on one input.
struct Group {
    class: &'static str,
    input: &'static str,
    /// The guide's map that writes the row.
    map: &'static str,
    /// The source code of the row, for a map that writes several.
    code: Option<&'static str>,
    tests: &'static [(&'static str, Expect)],
}

/// The class of the suite whose assertions do not apply: the guide has no map
/// for a `MedicationRequest`, and the suite skips the class for that reason.
const NOT_APPLICABLE: &str = "TestMedicationRequestMap";

/// Returns the vendored suite's directory.
fn directory() -> PathBuf {
    workspace().join("docs/specs/fhir-to-omop-suite")
}

/// Returns the inputs of the suite's test file by name, each the JSON of a
/// Python literal: its comment lines and trailing commas left out.
fn inputs(file: &str) -> BTreeMap<String, String> {
    let mut inputs = BTreeMap::new();
    let mut open: Option<(String, String)> = None;
    for line in file.lines() {
        if let Some((name, mut text)) = open.take() {
            let part = line.trim();
            if line == "}" {
                inputs.insert(name, without_trailing_comma(text) + "}");
                continue;
            }
            if !part.starts_with('#') {
                if part.starts_with(['}', ']']) {
                    text = without_trailing_comma(text);
                }
                text.push_str(part);
            }
            open = Some((name, text));
        } else if let Some(name) = line.strip_suffix(" = {") {
            open = Some((name.to_owned(), String::from("{")));
        }
    }
    inputs
}

/// Returns `text` with no comma at its end.
fn without_trailing_comma(mut text: String) -> String {
    if text.ends_with(',') {
        text.pop();
    }
    text
}

/// Returns the assertions of the suite's test file, each as its class and
/// name.
fn assertions(file: &str) -> BTreeSet<String> {
    let mut class = "";
    let mut found = BTreeSet::new();
    for line in file.lines() {
        if let Some(rest) = line.strip_prefix("class ") {
            class = rest.split([':', '(']).next().unwrap_or_default();
        } else if let Some(rest) = line.strip_prefix("    def test_") {
            let name = rest.split('(').next().unwrap_or_default();
            found.insert(format!("{class}.test_{name}"));
        }
    }
    found
}

/// The route as the suite runs it.
struct Route {
    guide: Guide,
    vocabulary: Fixture,
    values: Package,
    _patched: tempfile::TempDir,
}

impl Route {
    /// Loads the guide, the value maps and the synthetic vocabulary, with the
    /// concept ids the suite names for the two parts of a blood pressure.
    fn load() -> Result<Self, Box<dyn Error>> {
        let scratch = tempfile::tempdir()?;
        let mut vocabulary = Fixture::load()?;
        vocabulary.renumber(("LOINC", "8480-6"), 3_004_249)?;
        vocabulary.renumber(("LOINC", "8462-4"), 3_012_888)?;
        // SNOMED CT holds "Allergic asthma" below "Asthma".
        vocabulary.narrower(("SNOMED", "195967001"), "389145006", 7_190)?;
        Ok(Self {
            guide: reading(&patched(scratch.path())?)?,
            vocabulary,
            values: Package::load()?,
            _patched: scratch,
        })
    }

    /// Returns the rows the route writes for `resource`, or why it writes
    /// none.
    async fn rows(&self, resource: &serde_json::Value) -> Result<Vec<Row>, String> {
        let kind = resource["resourceType"].as_str().unwrap_or_default();
        if self.guide.routes(kind).is_empty() {
            return Err(format!("no map reads a {kind}"));
        }
        if let Verdict::Excluded(reason) | Verdict::Refused(reason) = screen(resource, kind) {
            return Err(reason.to_owned());
        }
        let system = System::new("clinic-a");
        let source = keys::source_of(&system, resource, kind)?;
        let clock = Clock {
            zone: &TimeZone::UTC,
            extracted: date(2025, 12, 31),
            visited: Some(date(2025, 6, 1)),
        };
        rows::graph(
            &self.guide,
            (&self.vocabulary, &self.values),
            (resource, kind),
            (&system, &source),
            clock,
        )
        .await
        .map(|mapped| mapped.graph.rows().to_vec())
        .map_err(|reason| reason.to_string())
    }
}

/// Returns what `column` of `row` holds: its value, or the resource whose row
/// it names.
fn held(row: &Row, column: &str) -> Option<String> {
    let cell = row.cells().get(column)?;
    Some(match cell {
        Cell::Value(Value::Integer(value)) => value.to_string(),
        Cell::Value(Value::Float(value)) => value.to_string(),
        Cell::Value(Value::Text(value)) => value.clone(),
        Cell::Value(Value::Date(value)) => value.as_str().to_owned(),
        Cell::Value(Value::Datetime(value)) => value.as_str().to_owned(),
        Cell::Reference(Reference::Row(key)) => key.archetype_root_path().to_string(),
        Cell::Reference(other) => format!("{other:?}"),
    })
}

/// Checks `expect` on the row of `group` among `rows`.
fn check(group: &Group, expect: Expect, rows: &[Row]) -> Result<(), String> {
    let coded = |code: &str| {
        rows.iter()
            .find(|row| held(row, "measurement_source_value").as_deref() == Some(code))
    };
    let row = match group.code {
        Some(code) => coded(code),
        None => rows.iter().find(|row| row.mapping().as_str() == group.map),
    }
    .filter(|row| row.mapping().as_str() == group.map)
    .ok_or_else(|| format!("{} writes no row", group.map))?;
    match expect {
        Expect::Row => Ok(()),
        Expect::Held(column) => held(row, column)
            .map(|_value| ())
            .ok_or_else(|| format!("{column} is empty")),
        Expect::Is(column, expected) => match held(row, column) {
            Some(value) if value == expected => Ok(()),
            other => Err(format!("{column} is {other:?}, not {expected}")),
        },
        Expect::IntegerOrAbsent(column) => match held(row, column) {
            Some(value) if value.parse::<i32>().is_err() => {
                Err(format!("{column} holds the text {value}"))
            }
            _ => Ok(()),
        },
        Expect::TwoRows => match (coded("8480-6"), coded("8462-4")) {
            (Some(systolic), Some(diastolic)) if systolic.key() != diastolic.key() => Ok(()),
            _ => Err(String::from("the two pressures are not two rows")),
        },
    }
}

#[tokio::test]
async fn conformance_the_fhir_to_omop_suite_holds_its_pass_list() -> Result<(), Box<dyn Error>> {
    let file = std::fs::read_to_string(directory().join("tests/test_r4_fml_transforms.py"))?;
    let inputs = inputs(&file);
    let route = Route::load()?;
    let mut cases = Vec::new();
    for group in &GROUPS {
        let input = inputs
            .get(group.input)
            .ok_or_else(|| format!("the suite holds no {}", group.input))?;
        let rows = route.rows(&serde_json::from_str(input)?).await;
        for (test, expect) in group.tests {
            let id = format!("{}.{test}", group.class);
            let verdict = rows
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|rows| check(group, *expect, rows));
            cases.push(match verdict {
                Ok(()) => Case::pass(id),
                Err(reason) => Case::fail(id, reason),
            });
        }
    }
    let applicable: BTreeSet<String> = assertions(&file)
        .into_iter()
        .filter(|id| !id.starts_with(NOT_APPLICABLE))
        .collect();
    let stated: BTreeSet<String> = cases.iter().map(|case| case.id().to_owned()).collect();
    assert_eq!(applicable, stated, "every assertion of the suite is stated");
    let outcome = record(Corpus::FhirOmopSuite, &cases)?;
    assert!(
        outcome.regressed.is_empty(),
        "assertions the {} pass list records no longer hold: {:?}",
        Corpus::FhirOmopSuite,
        outcome.regressed
    );
    Ok(())
}

/// Reads the suite's sample fixture `name`.
fn fixture(name: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let path = directory().join("sample_fixtures_r4").join(name);
    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

#[tokio::test]
async fn a_fixture_that_breaks_a_statement_writes_no_row() -> Result<(), Box<dyn Error>> {
    let route = Route::load()?;
    for (name, reason) in [
        (
            "condition_p4_missing_subject_NEG_f2o-012.json",
            "the Condition resource Condition/cneg2 names no subject",
        ),
        ("procedure_p4_notdone_NEG_f2o-060.json", "not-done"),
        (
            "medicationrequest_p4_cancelled_NEG_f2o-060.json",
            "no map reads a MedicationRequest",
        ),
    ] {
        assert_eq!(
            Err(reason.to_owned()),
            route.rows(&fixture(name)?).await,
            "{name}"
        );
    }
    let undated = route
        .rows(&fixture("observation_p4_nodate_NEG_f2o-070.json")?)
        .await;
    assert!(
        undated.as_ref().map_or(true, Vec::is_empty),
        "an observation with no date writes no row: {undated:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_fixture_named_after_a_statement_meets_it() -> Result<(), Box<dyn Error>> {
    let route = Route::load()?;
    let only = |rows: Vec<Row>| -> Result<Row, Box<dyn Error>> {
        assert_eq!(1, rows.len(), "one row: {rows:?}");
        rows.into_iter().next().ok_or_else(|| "a row".into())
    };
    let asthma = only(
        route
            .rows(&fixture("condition_p3_asthma_specificity_f2o-036.json")?)
            .await?,
    )?;
    assert_eq!(
        Some("389145006"),
        held(&asthma, "condition_source_value").as_deref(),
        "the more specific code (§f2o-036)"
    );
    let custom = only(
        route
            .rows(&fixture("procedure_p3_custom_concept_f2o-039.json")?)
            .await?,
    )?;
    for (column, expected) in [
        ("procedure_concept_id", "0"),
        ("procedure_source_value", "INST-PROC-558"),
    ] {
        assert_eq!(
            Some(expected),
            held(&custom, column).as_deref(),
            "a code of the source's own: {column}"
        );
    }
    let leak = only(
        route
            .rows(&fixture("condition_p4_identifier_leak_NEG_f2o-020.json")?)
            .await?,
    )?;
    for column in leak.cells().keys() {
        let value = held(&leak, column).unwrap_or_default();
        assert!(
            !value.contains("MRN-7783914"),
            "a record number stands in {column} (§f2o-020)"
        );
    }
    Ok(())
}

#[tokio::test]
async fn the_race_fixtures_write_the_concepts_the_guide_lists() -> Result<(), Box<dyn Error>> {
    let route = Route::load()?;
    for (name, race, ethnicity, observations) in [
        ("patient_race-single-p1.json", "8516", "38003563", 0),
        ("patient_race-multi-p2.json", "1546847", "38003564", 2),
        ("patient_race-nullflavor-p3.json", "8557", "38003563", 0),
        ("patient_race-unmapped-p4.json", "0", "38003564", 0),
    ] {
        let rows = route.rows(&fixture(name)?).await?;
        let person = rows
            .iter()
            .find(|row| row.table().name == "person")
            .ok_or("a person")?;
        assert_eq!(
            (Some(race), Some(ethnicity)),
            (
                held(person, "race_concept_id").as_deref(),
                held(person, "ethnicity_concept_id").as_deref()
            ),
            "{name}"
        );
        assert_eq!(observations, rows.len().saturating_sub(1), "{name}");
    }
    Ok(())
}
