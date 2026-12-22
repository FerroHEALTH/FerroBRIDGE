// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Code Prioritization Framework of the HL7 FHIR to OMOP guide 2.0.0
//! (<https://hl7.org/fhir/uv/omop/2.0.0/en/codemappings.html>, §f2o-034 to
//! §f2o-036), on concept ids invented for these cases.

use std::collections::BTreeSet;
use std::error::Error;

use ferrobridge_server::etl::fhir_omop::priority::{Candidate, Choice, Hierarchy, choose};
use omop_cdm::vocabulary::LookupError;

/// A concept and the one below it.
const PARENT: i32 = 10;
const CHILD: i32 = 11;
/// A concept of another branch.
const OTHER: i32 = 20;

/// The hierarchy of the cases: `CHILD` lies below `PARENT`.
struct OneBranch;

impl Hierarchy for OneBranch {
    fn descends(
        &self,
        descendant: i32,
        ancestor: i32,
    ) -> impl Future<Output = Result<bool, LookupError>> + Send {
        std::future::ready(Ok(descendant == CHILD && ancestor == PARENT))
    }
}

/// A coding of `vocabulary` that names `concept`.
fn coding(vocabulary: &str, concept: i32) -> Candidate {
    Candidate {
        vocabulary: vocabulary.to_owned(),
        concepts: BTreeSet::from([concept]),
        selected: false,
    }
}

/// The choice of `concepts`.
fn named(concepts: &[i32]) -> Choice {
    Choice::Concepts(concepts.iter().copied().collect())
}

/// Asserts `candidates` name `expected` for `column` in either order.
async fn assert_choice(
    column: &str,
    mut candidates: Vec<Candidate>,
    expected: Option<Choice>,
) -> Result<(), Box<dyn Error>> {
    for _order in 0..2 {
        let chosen = choose(&OneBranch, column, &candidates).await?;
        assert_eq!(expected, chosen, "{column}: {candidates:?}");
        candidates.reverse();
    }
    Ok(())
}

#[tokio::test]
async fn the_first_vocabulary_of_the_column_decides() -> Result<(), Box<dyn Error>> {
    for (column, first, second) in [
        ("condition_concept_id", "SNOMED", "ICD10CM"),
        ("condition_concept_id", "SNOMED", "ICD10"),
        ("procedure_concept_id", "SNOMED", "CPT4"),
        ("observation_concept_id", "SNOMED", "LOINC"),
        ("drug_concept_id", "RxNorm", "SNOMED"),
        ("measurement_concept_id", "LOINC", "SNOMED"),
    ] {
        assert_choice(
            column,
            vec![coding(first, CHILD), coding(second, OTHER)],
            Some(named(&[CHILD])),
        )
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_classification_counts_only_when_no_other_vocabulary_answers()
-> Result<(), Box<dyn Error>> {
    assert_choice(
        "drug_concept_id",
        vec![coding("HCPCS", OTHER), coding("ATC", CHILD)],
        Some(named(&[CHILD])),
    )
    .await?;
    assert_choice(
        "condition_concept_id",
        vec![coding("ICD10", OTHER)],
        Some(named(&[OTHER])),
    )
    .await
}

#[tokio::test]
async fn the_more_specific_code_of_one_system_wins() -> Result<(), Box<dyn Error>> {
    assert_choice(
        "condition_concept_id",
        vec![coding("SNOMED", PARENT), coding("SNOMED", CHILD)],
        Some(named(&[CHILD])),
    )
    .await
}

#[tokio::test]
async fn the_hierarchy_never_decides_between_two_systems() -> Result<(), Box<dyn Error>> {
    assert_choice(
        "condition_concept_id",
        vec![coding("ICD10", PARENT), coding("ICD10CM", CHILD)],
        Some(Choice::Ambiguous),
    )
    .await
}

#[tokio::test]
async fn a_selected_coding_breaks_a_tie_and_never_the_order() -> Result<(), Box<dyn Error>> {
    let selected = |vocabulary, concept| Candidate {
        selected: true,
        ..coding(vocabulary, concept)
    };
    assert_choice(
        "condition_concept_id",
        vec![coding("SNOMED", CHILD), selected("SNOMED", OTHER)],
        Some(named(&[OTHER])),
    )
    .await?;
    assert_choice(
        "condition_concept_id",
        vec![coding("SNOMED", CHILD), selected("ICD10", OTHER)],
        Some(named(&[CHILD])),
    )
    .await?;
    assert_choice(
        "condition_concept_id",
        vec![selected("SNOMED", CHILD), selected("SNOMED", OTHER)],
        Some(Choice::Ambiguous),
    )
    .await
}

#[tokio::test]
async fn codings_that_still_differ_are_ambiguous_and_none_name_nothing()
-> Result<(), Box<dyn Error>> {
    assert_choice(
        "condition_concept_id",
        vec![coding("SNOMED", CHILD), coding("SNOMED", OTHER)],
        Some(Choice::Ambiguous),
    )
    .await?;
    assert_choice("condition_concept_id", Vec::new(), None).await
}

#[tokio::test]
async fn one_code_keeps_all_its_concepts_unless_a_better_one_answers() -> Result<(), Box<dyn Error>>
{
    let several = Candidate {
        concepts: BTreeSet::from([CHILD, OTHER]),
        ..coding("ICD10CM", CHILD)
    };
    assert_choice(
        "condition_concept_id",
        vec![several.clone()],
        Some(named(&[CHILD, OTHER])),
    )
    .await?;
    assert_choice(
        "condition_concept_id",
        vec![several.clone(), coding("SNOMED", PARENT)],
        Some(named(&[PARENT])),
    )
    .await?;
    assert_choice(
        "condition_concept_id",
        vec![several, coding("ICD10CM", PARENT)],
        Some(named(&[CHILD, OTHER])),
    )
    .await
}

#[tokio::test]
async fn a_code_with_several_concepts_contradicts_one_it_does_not_cover()
-> Result<(), Box<dyn Error>> {
    let several = Candidate {
        concepts: BTreeSet::from([PARENT, CHILD]),
        ..coding("ICD10CM", CHILD)
    };
    assert_choice(
        "condition_concept_id",
        vec![several, coding("ICD10CM", OTHER)],
        Some(Choice::Ambiguous),
    )
    .await
}
