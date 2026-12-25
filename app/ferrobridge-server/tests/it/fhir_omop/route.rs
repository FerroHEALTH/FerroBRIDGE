// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every conformance case through the route's guide (`docs/architecture.md`
//! §5.6): the maps its type runs through, each `translate` answered from the
//! testkit's synthetic OHDSI vocabulary, into the rows the CDM writer
//! commits. The snapshot is each case's expected rows, every column with its
//! value, its concept id or the row it names, or the reason a case with no
//! required date is refused.

use super::reading;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::Write as _;

use ferrobridge_server::etl::fhir_omop::guide::Guide;
use ferrobridge_server::etl::fhir_omop::keys::System;
use ferrobridge_server::etl::fhir_omop::priority::Hierarchy;
use ferrobridge_server::etl::fhir_omop::rows::Clock;
use ferrobridge_server::etl::fhir_omop::screen::{Verdict, screen};
use ferrobridge_server::etl::fhir_omop::{keys, medicine, rows};
use jiff::civil::date;
use jiff::tz::TimeZone;
use omocl::engine::concept::{ConceptSource, LookupError, Operator};
use omocl::model::ast::ConceptId;
use omop_cdm::generated::concept::Concept;
use omop_cdm::graph::row::{Cell, Reference, Value};
use omop_cdm::value::{CdmDate, Varchar};
use omop_cdm::vocabulary::{Resolution, ResolveError, SourceKey};

use super::bounded::observation;
use super::read_cases;
use super::values::Package;
use crate::structuremap::omop_guide::patched;

/// The cases the route refuses; the snapshot holds each reason. The ground of
/// each, from the CDM v5.4 field definitions and sections 5.1 and 5.3:
///
/// - `drug_exposure_start_date` is required, and a free-text occurrence is no
///   date.
/// - `drug_exposure_end_date` and `visit_end_date` are required, and no rule
///   reaches the end of a completed medication or of a discharge the source
///   leaves out (#2966, #2971).
/// - A medicine named by a reference the input does not hold has no code to
///   write (§f2o-033).
/// - `year_of_birth` is required, and a person without one is to be dropped.
/// - Codings that name two different Standard concepts are ambiguous, which
///   section 5.3 refuses.
/// - `isSubpotent` and `Patient.link` `replaced-by` are R4 modifiers that change
///   what the row would say (#2973).
const REFUSED: [&str; 8] = [
    "ConditionMapV4/two-standard-codes.json",
    "EncounterVisitMapV4/discharged-no-end.json",
    "ImmunizationMapV4/occurrence-string.json",
    "ImmunizationMapV4/subpotent.json",
    "MedicationMapV4/completed-no-end.json",
    "MedicationMapV4/reference-datetime.json",
    "PersonMapV4/no-birth-date.json",
    "PersonMapV4/replaced-by.json",
];

/// The testkit's synthetic vocabulary: its valid concepts by their vocabulary
/// and code, the `Maps to` targets of each, and the hierarchy.
pub(super) struct Fixture {
    concepts: BTreeMap<(String, String), Concept>,
    maps_to: BTreeMap<i32, Vec<i32>>,
    ancestors: BTreeSet<(i32, i32)>,
}

/// Returns the fields of each row of the testkit's vocabulary file `name`.
fn table(name: &str) -> Result<Vec<Vec<String>>, Box<dyn Error>> {
    let path = ferrobridge_testkit::vocabulary::directory().join(name);
    Ok(std::fs::read_to_string(path)?
        .lines()
        .skip(1)
        .map(|line| line.split('\t').map(str::to_owned).collect())
        .collect())
}

impl Fixture {
    /// Reads the valid concepts, their mappings and their ancestors.
    pub(super) fn load() -> Result<Self, Box<dyn Error>> {
        let date = |text: &str| -> Result<CdmDate, Box<dyn Error>> {
            let (year, rest) = text.split_at(4);
            let (month, day) = rest.split_at(2);
            Ok(CdmDate::new(format!("{year}-{month}-{day}"))?)
        };
        let mut concepts = BTreeMap::new();
        for row in table("CONCEPT.csv")? {
            let fields: Vec<&str> = row.iter().map(String::as_str).collect();
            let [
                id,
                name,
                domain,
                vocabulary,
                class,
                standard,
                code,
                start,
                end,
                invalid,
            ] = fields[..]
            else {
                return Err(format!("CONCEPT.csv holds a row of {} fields", fields.len()).into());
            };
            if !invalid.is_empty() {
                continue;
            }
            let concept = Concept {
                concept_id: id.parse()?,
                concept_name: Varchar::new(name)?,
                domain_id: Varchar::new(domain)?,
                vocabulary_id: Varchar::new(vocabulary)?,
                concept_class_id: Varchar::new(class)?,
                standard_concept: (standard == "S")
                    .then(|| Varchar::new(standard))
                    .transpose()?,
                concept_code: Varchar::new(code)?,
                valid_start_date: date(start)?,
                valid_end_date: date(end)?,
                invalid_reason: None,
            };
            concepts.insert((vocabulary.to_owned(), code.to_owned()), concept);
        }
        let mut maps_to: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
        for row in table("CONCEPT_RELATIONSHIP.csv")? {
            let [from, to, relationship, _start, _end, invalid] = &*row else {
                return Err("CONCEPT_RELATIONSHIP.csv holds a row of another width".into());
            };
            if relationship == "Maps to" && invalid.is_empty() {
                maps_to.entry(from.parse()?).or_default().push(to.parse()?);
            }
        }
        let mut ancestors = BTreeSet::new();
        for row in table("CONCEPT_ANCESTOR.csv")? {
            let [ancestor, descendant, ..] = &*row else {
                return Err("CONCEPT_ANCESTOR.csv holds a row of another width".into());
            };
            ancestors.insert((ancestor.parse()?, descendant.parse()?));
        }
        Ok(Self {
            concepts,
            maps_to,
            ancestors,
        })
    }

    /// Gives the concept of `code` in `vocabulary` the id `id`.
    pub(super) fn renumber(
        &mut self,
        (vocabulary, code): (&str, &str),
        id: i32,
    ) -> Result<(), Box<dyn Error>> {
        let key = (vocabulary.to_owned(), code.to_owned());
        self.concepts
            .get_mut(&key)
            .ok_or("a concept of the vocabulary")?
            .concept_id = id;
        Ok(())
    }

    /// Drops the concept of `code` in `vocabulary`.
    pub(super) fn forget(&mut self, (vocabulary, code): (&str, &str)) {
        self.concepts
            .remove(&(vocabulary.to_owned(), code.to_owned()));
    }

    /// Adds the concept `id` of `code` below the concept of `broader`.
    pub(super) fn narrower(
        &mut self,
        (vocabulary, broader): (&str, &str),
        code: &str,
        id: i32,
    ) -> Result<(), Box<dyn Error>> {
        let above = self
            .concepts
            .get(&(vocabulary.to_owned(), broader.to_owned()))
            .ok_or("a concept of the vocabulary")?;
        let below = Concept {
            concept_id: id,
            concept_code: Varchar::new(code)?,
            ..above.clone()
        };
        self.ancestors.insert((above.concept_id, id));
        self.concepts
            .insert((vocabulary.to_owned(), code.to_owned()), below);
        Ok(())
    }
}

impl Hierarchy for Fixture {
    fn descends(
        &self,
        descendant: i32,
        ancestor: i32,
    ) -> impl Future<Output = Result<bool, omop_cdm::vocabulary::LookupError>> + Send {
        std::future::ready(Ok(
            descendant != ancestor && self.ancestors.contains(&(ancestor, descendant))
        ))
    }
}

impl ConceptSource for Fixture {
    fn resolve(
        &self,
        key: &SourceKey,
        _date: &CdmDate,
    ) -> impl Future<Output = Result<Resolution, ResolveError>> + Send {
        let unmapped = |source| Resolution::Unmapped {
            key: key.clone(),
            source,
        };
        let found = self.concepts.get(&(
            key.vocabulary().as_str().to_owned(),
            key.code().as_str().to_owned(),
        ));
        std::future::ready(Ok(match found {
            Some(concept) if concept.standard_concept.is_some() => Resolution::Standard {
                concept: concept.clone(),
            },
            Some(source) => {
                let targets = self.maps_to.get(&source.concept_id);
                let standard: Vec<Concept> = self
                    .concepts
                    .values()
                    .filter(|concept| {
                        targets.is_some_and(|targets| targets.contains(&concept.concept_id))
                    })
                    .cloned()
                    .collect();
                if standard.is_empty() {
                    unmapped(Some(source.clone()))
                } else {
                    Resolution::Mapped {
                        source: source.clone(),
                        standard,
                    }
                }
            }
            None => unmapped(None),
        }))
    }

    fn operator(
        &self,
        operator: Operator,
    ) -> impl Future<Output = Result<Option<ConceptId>, LookupError>> + Send {
        let named = self.concepts.values().find(|concept| {
            concept.domain_id.as_str() == "Meas Value Operator"
                && concept.concept_name.as_str() == operator.symbol()
        });
        std::future::ready(Ok(named.map(|concept| ConceptId::new(concept.concept_id))))
    }

    fn domain_concept(
        &self,
        _domain: &str,
    ) -> impl Future<Output = Result<Option<ConceptId>, LookupError>> + Send {
        std::future::ready(Ok(None))
    }
}

/// Renders `cell` as the snapshot shows it.
fn rendered(cell: &Cell) -> String {
    match cell {
        Cell::Value(Value::Integer(value)) => value.to_string(),
        Cell::Value(Value::Float(value)) => value.to_string(),
        Cell::Value(Value::Text(value)) => format!("{value:?}"),
        Cell::Value(Value::Date(value)) => value.as_str().to_owned(),
        Cell::Value(Value::Datetime(value)) => value.as_str().to_owned(),
        Cell::Reference(Reference::Row(key)) => {
            format!("row {} {}", key.archetype_root_path(), key.discriminator())
        }
        Cell::Reference(Reference::Event(table, key)) => {
            format!(
                "{table} {} {}",
                key.archetype_root_path(),
                key.discriminator()
            )
        }
        Cell::Reference(Reference::Provider(source)) => format!("provider {}", source.as_str()),
        Cell::Reference(other) => format!("{other:?}"),
    }
}

#[expect(
    clippy::disallowed_types,
    reason = "the cases are FHIR JSON read at the test seam"
)]
#[tokio::test]
async fn every_case_writes_its_expected_rows() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let vocabulary = Fixture::load()?;
    let values = Package::load()?;
    let zone = TimeZone::get("Europe/Amsterdam")?;
    let clock = Clock {
        zone: &zone,
        extracted: date(2026, 4, 10),
        visited: Some(date(2024, 11, 3)),
    };
    let system = System::new("clinic-a");
    let mut outcomes = String::new();
    let mut refused = Vec::new();
    for ((group, file), case) in read_cases()? {
        let bundle = case.get("resourceType").and_then(serde_json::Value::as_str) == Some("Bundle");
        let entries: Vec<serde_json::Value> =
            match case.get("entry").and_then(serde_json::Value::as_array) {
                Some(entries) if bundle => entries
                    .iter()
                    .filter_map(|entry| entry.get("resource").cloned())
                    .collect(),
                _ => vec![case],
            };
        for resource in medicine::named(&entries) {
            let resource = resource.into_owned();
            let kind = resource
                .get("resourceType")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if guide.routes(kind).is_empty() {
                assert!(
                    group == "unmapped" || group == "RecordSetMapV4",
                    "{group}/{file} reaches no map"
                );
                writeln!(outcomes, "{group}/{file}: no map reads a {kind}")?;
                continue;
            }
            match screen(&resource, kind) {
                Verdict::Admitted => {}
                Verdict::Excluded(reason) => {
                    writeln!(outcomes, "{group}/{file}: excluded: {reason}")?;
                    continue;
                }
                Verdict::Refused(reason) => {
                    writeln!(outcomes, "{group}/{file}: refused: {reason}")?;
                    refused.push(format!("{group}/{file}"));
                    continue;
                }
            }
            let source = keys::source_of(&system, &resource, kind)?;
            let graph = match rows::graph(
                &guide,
                (&vocabulary, &values),
                (&resource, kind),
                (&system, &source),
                clock,
            )
            .await
            {
                Ok(mapped) => mapped.graph,
                Err(reason) => {
                    writeln!(outcomes, "{group}/{file}: refused: {reason}")?;
                    refused.push(format!("{group}/{file}"));
                    continue;
                }
            };
            if graph.rows().is_empty() {
                writeln!(outcomes, "{group}/{file}: no row")?;
            }
            for row in graph.rows() {
                assert!(
                    group == "unmapped"
                        || group == "RecordSetMapV4"
                        || row.mapping().as_str() == group,
                    "{group}/{file} is written by {}",
                    row.mapping()
                );
                writeln!(
                    outcomes,
                    "{group}/{file}: {} {}",
                    row.mapping(),
                    row.table().name
                )?;
                for (column, cell) in row.cells() {
                    writeln!(outcomes, "    {column} = {}", rendered(cell))?;
                }
            }
        }
    }
    insta::assert_snapshot!(outcomes);
    assert_eq!(
        REFUSED.to_vec(),
        refused,
        "only the cases with a ground are refused"
    );
    Ok(())
}

#[tokio::test]
async fn a_map_that_writes_two_values_into_one_column_is_refused() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let directory = patched(scratch.path())?;
    // The guide's own performer rule, which writes the provider of each performer.
    let path = directory.join("MeasurementV4.fml");
    let map = std::fs::read_to_string(&path)?;
    let (before, rest) = map
        .split_once("src.performer as performer where")
        .ok_or("the patched performer rule")?;
    let (_condition, after) = rest.split_once("-> tgt").ok_or("the rule's target")?;
    std::fs::write(
        &path,
        format!("{before}src.performer as performer -> tgt{after}"),
    )?;
    let guide = Guide::load(&directory)?;
    let cases = read_cases()?;
    let system = System::new("clinic-a");
    let case = cases
        .get(&(
            String::from("MeasurementMapV4"),
            String::from("two-practitioners.json"),
        ))
        .ok_or("the case of two practitioners")?;
    let source = keys::source_of(&system, case, "Observation")?;
    let refused = rows::graph(
        &guide,
        (&Fixture::load()?, &Package::load()?),
        (case, "Observation"),
        (&system, &source),
        Clock {
            zone: &TimeZone::UTC,
            extracted: date(2026, 4, 10),
            visited: None,
        },
    )
    .await
    .err()
    .ok_or("the resource is refused")?;
    assert_eq!(
        "MeasurementMapV4 writes two different values into provider_id",
        refused.to_string()
    );
    Ok(())
}

/// Business identifiers as sources write them: a record number with letters,
/// leading zeros and the same number without them, a UUID, a text longer than
/// any CDM column, and one value in two systems.
#[expect(
    clippy::disallowed_types,
    reason = "the identifiers are FHIR JSON written for the case"
)]
fn business_identifiers() -> Vec<serde_json::Value> {
    let one =
        |value: &str| serde_json::json!([{"system": "https://example.org/a", "value": value}]);
    vec![
        one("MRN-00001"),
        one("00123"),
        one("123"),
        one("7f3c0a52-9d1e-4b6a-8c2f-0000000000aa"),
        one(&"LONG-RECORD-NUMBER-".repeat(40)),
        serde_json::json!([
            {"system": "https://example.org/a", "value": "MRN-00001"},
            {"system": "https://example.org/b", "value": "MRN-00001"},
        ]),
    ]
}

#[expect(
    clippy::disallowed_types,
    reason = "the cases are FHIR JSON read at the test seam"
)]
#[tokio::test]
async fn a_business_identifier_changes_no_row_and_stands_in_none() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let vocabulary = Fixture::load()?;
    let values = Package::load()?;
    let clock = Clock {
        zone: &TimeZone::UTC,
        extracted: date(2026, 4, 10),
        visited: Some(date(2024, 11, 3)),
    };
    let system = System::new("clinic-a");
    let mut maps = BTreeSet::new();
    for ((group, file), mut case) in read_cases()? {
        let kind = case
            .get("resourceType")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if guide.routes(&kind).is_empty() || screen(&case, &kind) != Verdict::Admitted {
            continue;
        }
        let source = keys::source_of(&system, &case, &kind)?;
        let resource = case.as_object_mut().ok_or("a resource")?;
        resource.remove("identifier");
        // The keys and the columns, or the reason the resource is refused.
        let mut without = None;
        for identifiers in std::iter::once(None).chain(business_identifiers().into_iter().map(Some))
        {
            if let Some(identifiers) = identifiers.clone() {
                case["identifier"] = identifiers;
            }
            let outcome = rows::graph(
                &guide,
                (&vocabulary, &values),
                (&case, &kind),
                (&system, &source),
                clock,
            )
            .await
            .map(|mapped| mapped.graph.rows().to_vec())
            .map_err(|reason| reason.to_string());
            if let Ok(rows) = &outcome {
                maps.extend(rows.iter().map(|row| row.mapping().as_str().to_owned()));
            }
            let expected = without.get_or_insert_with(|| outcome.clone());
            assert_eq!(*expected, outcome, "{group}/{file} with {identifiers:?}");
        }
    }
    assert_eq!(
        11,
        maps.len(),
        "every map of a table writes a row: {maps:?}"
    );
    Ok(())
}

#[test]
fn the_guide_names_its_package_and_version() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    assert_eq!("hl7.fhir.uv.omop 2.0.0", guide.version());
    Ok(())
}

#[tokio::test]
async fn a_bound_whose_operator_the_vocabulary_lacks_is_counted() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let mut vocabulary = Fixture::load()?;
    vocabulary.forget(("FB-STANDARD", "OP-LT"));
    let system = System::new("clinic-a");
    // The first reaches MEASUREMENT through its own map, the second by the domain of its code.
    for (category, comparator, counted) in [
        ("laboratory", "<", vec!["<"]),
        ("exam", "<", vec!["<"]),
        ("exam", ">", Vec::new()),
    ] {
        let resource = observation("o-1", (category, "2339-0"), comparator);
        let source = keys::source_of(&system, &resource, "Observation")?;
        let mapped = rows::graph(
            &guide,
            (&vocabulary, &Package::load()?),
            (&resource, "Observation"),
            (&system, &source),
            Clock {
                zone: &TimeZone::UTC,
                extracted: date(2026, 10, 2),
                visited: None,
            },
        )
        .await?;
        assert_eq!(counted, mapped.no_operator, "{category} {comparator}");
        let tables: Vec<&str> = mapped
            .graph
            .rows()
            .iter()
            .map(|row| row.table().name)
            .collect();
        assert_eq!(vec!["measurement"], tables, "{category} {comparator}");
    }
    Ok(())
}
