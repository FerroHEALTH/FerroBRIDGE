// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which of several codings of one element names its concept.
//!
//! It is the Code Prioritization Framework of the HL7 FHIR to OMOP guide 2.0.0
//! (<https://hl7.org/fhir/uv/omop/2.0.0/en/codemappings.html>,
//! §f2o-034 to §f2o-036). The vocabulary decides first, then the more specific concept of one code
//! system, then the coding a user selected. Codings that still name different
//! Standard concepts are ambiguous (`docs/architecture.md` §5.3).

use std::collections::{BTreeMap, BTreeSet};

use omop_cdm::vocabulary::LookupError;

/// The vocabularies the guide has used only when no other gives a Standard
/// concept: ICD-10 and ICD-9, CPT and HCPCS.
const LAST: [&str; 7] = [
    "ICD10", "ICD10CM", "ICD10PCS", "ICD9CM", "ICD9Proc", "CPT4", "HCPCS",
];

/// The Standard concept one coding names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The OHDSI `vocabulary_id` of the coding's system.
    pub vocabulary: String,
    /// The Standard concept.
    pub concept: i32,
    /// Whether a user chose the coding (FHIR R4 `Coding.userSelected`).
    pub selected: bool,
    /// Whether the code of the coding names further Standard concepts.
    pub several: bool,
}

/// What the candidates of one column name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// One Standard concept.
    Concept(i32),
    /// One code that names several Standard concepts, each of them right.
    Several,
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
    if first.iter().any(|candidate| candidate.several) {
        return Ok(Some(Choice::Several));
    }
    let mut systems: BTreeMap<&str, BTreeSet<i32>> = BTreeMap::new();
    for candidate in &first {
        systems
            .entry(&candidate.vocabulary)
            .or_default()
            .insert(candidate.concept);
    }
    let mut named = BTreeSet::new();
    for concepts in systems.values() {
        named.extend(most_specific(hierarchy, concepts).await?);
    }
    if let Some(only) = single(&named) {
        return Ok(Some(Choice::Concept(only)));
    }
    let selected: BTreeSet<i32> = first
        .iter()
        .filter(|candidate| candidate.selected && named.contains(&candidate.concept))
        .map(|candidate| candidate.concept)
        .collect();
    Ok(Some(
        single(&selected).map_or(Choice::Ambiguous, Choice::Concept),
    ))
}

/// Returns the concepts of `concepts` that are no ancestor of another one.
async fn most_specific<H: Hierarchy>(
    hierarchy: &H,
    concepts: &BTreeSet<i32>,
) -> Result<BTreeSet<i32>, LookupError> {
    let mut kept = BTreeSet::new();
    for concept in concepts {
        let mut parent = false;
        for other in concepts {
            if other != concept && hierarchy.descends(*other, *concept).await? {
                parent = true;
                break;
            }
        }
        if !parent {
            kept.insert(*concept);
        }
    }
    Ok(kept)
}

/// Returns the one concept of `concepts`, `None` for none or several.
fn single(concepts: &BTreeSet<i32>) -> Option<i32> {
    let mut concepts = concepts.iter();
    match (concepts.next(), concepts.next()) {
        (Some(only), None) => Some(*only),
        _ => None,
    }
}
