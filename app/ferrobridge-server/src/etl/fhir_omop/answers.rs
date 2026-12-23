// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The concepts of one map's rows: each `translate` the map asked, answered
//! from the OHDSI vocabulary or the value maps on the row's record date.
//!
//! The codes of one column are answered together, whatever the order of the
//! codings, and the source code and its concept are written beside the answer.
//! One code may name several Standard concepts, each of them right; the CDM
//! conventions ("Mapping") have each write a record of its own.

use std::collections::BTreeSet;

use fhir_types::codec;
use omocl::engine::concept::{ConceptSource, LookupError, Operator};
use omop_cdm::graph::row::cdm_table;
use omop_cdm::value::CdmDate;
use omop_cdm::vocabulary::{ConceptId, ResolveError};

use super::bounded;
use super::guide::Route;
use super::priority::{self, Candidate, Choice, Hierarchy};
use super::rows::Stop;
use super::tables::Event;
use super::tally::Untranslated;
use super::values::{Answer, ValueMap, ValueSource};
use crate::structuremap::engine::Output;
use crate::structuremap::engine::vocabulary::{Answered, Question};

/// The concepts of one row's event, each a row of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Placed {
    /// The row's place in the map's target.
    pub(super) occurrence: String,
    /// The concept column.
    pub(super) column: String,
    /// The table whose event the column is the concept of.
    pub(super) from: &'static Event,
    /// Each concept with the table it belongs in, `None` for a concept whose
    /// domain nothing says, which stays in the map's table.
    pub(super) concepts: Vec<(i32, Option<&'static Event>)>,
}

/// What answering a map's questions leaves beside the answers.
#[derive(Debug, Default)]
pub(super) struct Left {
    /// The codes of the value sets that wrote concept 0.
    pub(super) untranslated: Vec<Untranslated>,
    /// The concepts of each row's event.
    pub(super) placed: Vec<Placed>,
}

/// One code a `translate` read, and what answered it.
struct Coded {
    code: String,
    /// The Standard concepts the code names, each with its domain where the
    /// vocabulary answered it.
    standard: Vec<(i32, Option<String>)>,
    /// The concept the vocabulary holds for the code itself, with its domain.
    source: Option<(i32, String)>,
    /// The vocabulary the code was looked up in, or the value map's name.
    vocabulary: String,
    /// Whether a user chose the coding.
    selected: bool,
}

/// Answers every `translate` of `output` on `date`, from `values` when the
/// map it names is a value map and from `concepts` otherwise. Returns the
/// codes of the value sets that wrote concept 0.
///
/// A map asks once for each coding of a concept, so the questions that write
/// one column are answered together: the Standard concept their codes name,
/// concept 0 when they name none (section 5.3).
///
/// # Errors
///
/// Returns why when a code cannot be looked up, or when the codes of a column
/// name more than one Standard concept, which section 5.3 refuses as
/// ambiguous.
pub(super) async fn answer<C: ConceptSource + Hierarchy, V: ValueSource>(
    (concepts, values): (&C, &V),
    output: &mut Output,
    date: &CdmDate,
    route: &Route,
) -> Result<Left, Stop> {
    let mut left = Left::default();
    let questions = output.questions.clone();
    let mut answers: Vec<Option<Answered>> = vec![None; questions.len()];
    for (index, question) in questions.iter().enumerate() {
        if answers.get(index).is_some_and(Option::is_some) {
            continue;
        }
        let mut codes = Vec::new();
        let mut unanswered = Vec::new();
        for asked in questions.iter().filter(|other| other.writes_with(question)) {
            match ValueMap::of(asked.map()) {
                Some(map) => {
                    translate(values, map, asked, (&mut codes, &mut unanswered)).await?;
                }
                None if asked.map() == bounded::COMPARATOR => compare(concepts, asked, &mut codes)
                    .await
                    .map_err(|error| format!("{}: {error}", route.name))?,
                None => resolve(concepts, asked, date, &mut codes)
                    .await
                    .map_err(|error| format!("{}: {error}", route.name))?,
            }
        }
        let element = question.element().map_or("", |(_row, element)| element);
        let chosen = priority::choose(concepts, element, &candidates(&codes))
            .await
            .map_err(|error| format!("{}: {error}", route.name))?;
        let named = match chosen {
            None => {
                left.untranslated.append(&mut unanswered);
                BTreeSet::new()
            }
            Some(Choice::Concepts(named)) => named,
            Some(Choice::Ambiguous) => {
                return Err(Stop::Resource(format!(
                    "the codes {} reads for one column name more than one Standard concept",
                    route.name
                )));
            }
        };
        if named.len() > 1 && Event::of_concept(element).is_none() {
            return Err(Stop::Several {
                column: element.to_owned(),
            });
        }
        if let Some(from) = Event::of_concept(element) {
            left.placed.push(Placed {
                occurrence: question.occurrence(),
                column: element.to_owned(),
                from,
                concepts: homes(&named, &codes),
            });
        }
        let concept = named
            .first()
            .map_or(ConceptId::NO_MATCHING_CONCEPT, |id| ConceptId::new(*id));
        let beside = source_columns(output, question, concept, &codes, route);
        let answered = Answered { concept, beside };
        for (other, slot) in questions.iter().zip(&mut answers) {
            if other.writes_with(question) {
                *slot = Some(answered.clone());
            }
        }
    }
    let answers: Vec<Answered> = answers.into_iter().flatten().collect();
    output
        .answer(&answers)
        .map_err(|error| Stop::Resource(format!("{}: {error}", route.name)))?;
    Ok(left)
}

/// Returns the codes that name a Standard concept, for [`priority::choose`].
fn candidates(codes: &[Coded]) -> Vec<Candidate> {
    codes
        .iter()
        .filter(|coded| !coded.standard.is_empty())
        .map(|coded| Candidate {
            vocabulary: coded.vocabulary.clone(),
            concepts: coded.standard.iter().map(|(id, _domain)| *id).collect(),
            selected: coded.selected,
        })
        .collect()
}

/// Returns the concepts `named`, each with the table its domain decides, or
/// concept 0 with the table of the source concept when `named` is empty.
///
/// The CDM conventions ("Mapping") place a record with no Standard concept by
/// the domain of its source concept.
fn homes(named: &BTreeSet<i32>, codes: &[Coded]) -> Vec<(i32, Option<&'static Event>)> {
    if named.is_empty() {
        let source = codes.iter().find_map(|coded| coded.source.as_ref());
        let home = source.map(|(_id, domain)| Event::of_domain(domain));
        return vec![(ConceptId::NO_MATCHING_CONCEPT.get(), home)];
    }
    let domain = |id: i32| {
        codes
            .iter()
            .flat_map(|coded| &coded.standard)
            .find(|(standard, _)| *standard == id)
            .and_then(|(_, domain)| domain.as_deref())
    };
    named
        .iter()
        .map(|id| (*id, domain(*id).map(Event::of_domain)))
        .collect()
}

/// Adds the codes of `question` with what `values` answers through `map`, and
/// the ones no concept answers.
async fn translate<V: ValueSource>(
    values: &V,
    map: &'static ValueMap,
    question: &Question,
    (codes, unanswered): (&mut Vec<Coded>, &mut Vec<Untranslated>),
) -> Result<(), Stop> {
    for asked in question.codes().iter().filter(|asked| {
        asked
            .system
            .as_deref()
            .is_none_or(|uri| uri == map.system())
    }) {
        let code = &asked.code;
        let answer = values.concept(map, code).await.map_err(Stop::Value)?;
        let mut standard = Vec::new();
        if let Answer::Concept(concept) = answer {
            standard.push((concept.get(), None));
        } else {
            unanswered.push(Untranslated {
                map,
                code: code.clone(),
                not_standard: answer == Answer::NotStandard,
            });
        }
        codes.push(Coded {
            code: code.clone(),
            standard,
            source: None,
            vocabulary: map.name().to_owned(),
            selected: asked.selected,
        });
    }
    Ok(())
}

/// Adds the comparators of `question` with the operator concept the vocabulary
/// holds for each, which the CDM finds by its name in the domain
/// `Meas Value Operator` (CDM v5.4 `measurement.operator_concept_id`).
async fn compare<C: ConceptSource>(
    concepts: &C,
    question: &Question,
    codes: &mut Vec<Coded>,
) -> Result<(), LookupError> {
    for asked in question.codes() {
        let concept = match Operator::from_status(&asked.code) {
            Some(operator) => concepts.operator(operator).await?,
            None => None,
        };
        codes.push(Coded {
            code: asked.code.clone(),
            standard: concept
                .map(|concept| (concept.get(), None))
                .into_iter()
                .collect(),
            source: None,
            vocabulary: String::new(),
            selected: asked.selected,
        });
    }
    Ok(())
}

/// Adds the codes of `question` with what the vocabulary answers for each.
async fn resolve<C: ConceptSource>(
    concepts: &C,
    question: &Question,
    date: &CdmDate,
    codes: &mut Vec<Coded>,
) -> Result<(), ResolveError> {
    for asked in question.codes() {
        let mut resolution = None;
        let mut vocabulary = String::new();
        // NOTE: ICD-9-CM is one FHIR system and two OHDSI vocabularies; the first that holds the
        // code answers it.
        for key in asked.keys.iter().flatten() {
            let found = concepts.resolve(key, date).await?;
            if found.source_concept().is_some() {
                key.vocabulary().as_str().clone_into(&mut vocabulary);
                resolution = Some(found);
                break;
            }
        }
        codes.push(Coded {
            code: asked.code.clone(),
            standard: resolution.as_ref().map_or_default(|found| {
                found
                    .standard_concepts()
                    .iter()
                    .map(|concept| {
                        (
                            concept.concept_id,
                            Some(concept.domain_id.as_str().to_owned()),
                        )
                    })
                    .collect()
            }),
            source: resolution.as_ref().and_then(|found| {
                let concept = found.source_concept()?;
                Some((concept.concept_id, concept.domain_id.as_str().to_owned()))
            }),
            vocabulary,
            selected: asked.selected,
        });
    }
    Ok(())
}

/// Returns the source columns of the row beside the concept `question`
/// writes: the code verbatim (§f2o-033) and the source concept (§f2o-031), of
/// the code that names `concept`, or of the first code when none does.
///
/// The CDM names them after the concept's column, and a column its table lacks
/// is left out. A source value the map wrote from another element stays.
fn source_columns(
    output: &mut Output,
    question: &Question,
    concept: ConceptId,
    codes: &[Coded],
    route: &Route,
) -> Vec<(String, codec::Value)> {
    let Some((row, element)) = question.element() else {
        return Vec::new();
    };
    let table = route
        .table
        .as_deref()
        .or(row)
        .and_then(|name| cdm_table(name).ok());
    let (Some(table), Some(name)) = (table, element.strip_suffix("_concept_id")) else {
        return Vec::new();
    };
    let Some(naming) = codes
        .iter()
        .find(|coded| coded.standard.iter().any(|(id, _)| *id == concept.get()))
        .or_else(|| codes.first())
    else {
        return Vec::new();
    };
    // NOTE: OMOP CDM v5.4 Field Level CSV; `value_source_value` is the verbatim result, so a row
    // that holds a number keeps it free of the code of its interpretation.
    let (name, number) = match name {
        "value_as" => (
            "value",
            output.beside(question, "value_as_number").is_some(),
        ),
        other => (other, false),
    };
    let mut beside = Vec::new();
    let value = format!("{name}_source_value");
    let written = output
        .beside(question, &value)
        .and_then(codec::Value::as_str);
    let free = written.is_none_or(|text| codes.iter().any(|coded| coded.code == text));
    if table.column(&value).is_some() && free && !number {
        beside.push((value, codec::Value::String(naming.code.clone())));
    }
    let source = format!("{name}_source_concept_id");
    // NOTE: OMOP CDM conventions, "Mapping"; "If the source code is not found in a vocabulary, the
    // SOURCE_CONCEPT_ID field is set to 0".
    if table.column(&source).is_some() {
        let id = naming.source.as_ref().map_or(0, |(id, _domain)| *id);
        beside.push((source, codec::Value::Number(codec::Number::from(id))));
    }
    beside
}
