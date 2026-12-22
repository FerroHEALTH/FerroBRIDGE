// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which of several codings of one element names its concept.
//!
//! It is the Code Prioritization Framework of the HL7 FHIR to OMOP guide 2.0.0
//! (<https://hl7.org/fhir/uv/omop/2.0.0/en/codemappings.html>,
//! §f2o-034 to §f2o-036). The vocabulary decides first, then the more specific concept of one code
//! system, then the coding a user selected. Codings that still name different
//! Standard concepts are ambiguous (`docs/architecture.md` §5.3).

use std::collections::BTreeSet;

use omop_cdm::vocabulary::LookupError;

/// The vocabularies the guide has used only when no other gives a Standard
/// concept: ICD-10 and ICD-9, CPT and HCPCS.
const LAST: [&str; 7] = [
    "ICD10", "ICD10CM", "ICD10PCS", "ICD9CM", "ICD9Proc", "CPT4", "HCPCS",
];

/// One coding that names a Standard concept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The OHDSI `vocabulary_id` of the coding's system.
    pub vocabulary: String,
    /// The Standard concepts its code names, several when each is right.
    pub concepts: BTreeSet<i32>,
    /// Whether a user chose the coding (FHIR R4 `Coding.userSelected`).
    pub selected: bool,
}

/// What the candidates of one column name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// The Standard concepts of one code.
    Concepts(BTreeSet<i32>),
    /// Codings that contradict each other.
    Ambiguous,
}

/// The hierarchy of the OHDSI vocabulary.
pub trait Hierarchy: Sync {
    /// Returns whether `descendant` lies below `ancestor` in
    /// `CONCEPT_ANCESTOR`.
    fn descends(
        &self,
        descendant: i32,
        ancestor: i32,
    ) -> impl Future<Output = Result<bool, LookupError>> + Send;
}

/// Returns the place `vocabulary` takes for `column`, the lowest first.
fn rank(column: &str, vocabulary: &str) -> u8 {
    let first = match column {
        "drug_concept_id" => "RxNorm",
        "measurement_concept_id" => "LOINC",
        _ => "SNOMED",
    };
    // NOTE: the guide orders the vocabularies above and those of `LAST`; that every other one
    // stands between them is our own design.
    if vocabulary == first {
        0
    } else if LAST.contains(&vocabulary) {
        2
    } else {
        1
    }
}

/// Returns what `candidates` name for `column`, `None` when there are none.
///
/// # Errors
///
/// Returns [`LookupError`] when the hierarchy cannot be read.
pub async fn choose<H: Hierarchy>(
    hierarchy: &H,
    column: &str,
    candidates: &[Candidate],
) -> Result<Option<Choice>, LookupError> {
    let Some(best) = candidates
        .iter()
        .map(|candidate| rank(column, &candidate.vocabulary))
        .min()
    else {
        return Ok(None);
    };
    let first: Vec<&Candidate> = candidates
        .iter()
        .filter(|candidate| rank(column, &candidate.vocabulary) == best)
        .collect();
    let mut named: BTreeSet<&BTreeSet<i32>> = BTreeSet::new();
    for candidate in &first {
        let mut general = false;
        for other in &first {
            if other.vocabulary == candidate.vocabulary
                && refines(hierarchy, &other.concepts, &candidate.concepts).await?
            {
                general = true;
                break;
            }
        }
        if !general {
            named.insert(&candidate.concepts);
        }
    }
    if let Some(only) = single(&named) {
        return Ok(Some(Choice::Concepts(only.clone())));
    }
    let selected: BTreeSet<&BTreeSet<i32>> = first
        .iter()
        .filter(|candidate| candidate.selected && named.contains(&candidate.concepts))
        .map(|candidate| &candidate.concepts)
        .collect();
    Ok(Some(single(&selected).map_or(Choice::Ambiguous, |only| {
        Choice::Concepts(only.clone())
    })))
}

/// Returns whether `specific` says all `general` says and more: each concept
/// of `general` is one of `specific` or lies above one, and the two differ.
async fn refines<H: Hierarchy>(
    hierarchy: &H,
    specific: &BTreeSet<i32>,
    general: &BTreeSet<i32>,
) -> Result<bool, LookupError> {
    if specific == general {
        return Ok(false);
    }
    for concept in general {
        let mut covered = specific.contains(concept);
        for other in specific {
            if covered {
                break;
            }
            covered = hierarchy.descends(*other, *concept).await?;
        }
        if !covered {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Returns the one item of `items`, `None` for none or several.
fn single<'a, T>(items: &BTreeSet<&'a T>) -> Option<&'a T> {
    let mut items = items.iter();
    match (items.next(), items.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}
