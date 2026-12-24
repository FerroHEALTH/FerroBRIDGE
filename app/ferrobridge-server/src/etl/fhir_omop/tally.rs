// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The codes of the value sets that wrote concept 0, counted for the run
//! report (§f2o-063 of the HL7 FHIR to OMOP guide 2.0.0).
//!
//! A code element may hold any text its sender typed, a name included. The
//! tally keeps the texts to itself while the run goes on, and names one in the
//! report only when it is known to be a code. No specification governs this:
//! our own design.

use std::collections::BTreeMap;
use std::fmt;

use super::values::{ValueMap, ValueSource};

/// What the report counts a text under that is not known to be a code.
pub const NOT_A_CODE: &str = "not a known code";

/// What the report counts a code system under that HL7 does not list.
pub const OTHER_SYSTEM: &str = "other code system";

/// The value set the report counts the operators of bounded numbers under.
const OPERATORS: &str = "quantity-comparator";

/// The code systems HL7 publishes a URI for (the `NamingSystem`s of
/// `hl7.terminology`) that OHDSI loads no vocabulary from, so the report may
/// name them.
const LISTED: [&str; 12] = [
    "http://hl7.org/fhir/sid/icd-10-nl",
    "http://hl7.org/fhir/sid/icd-10-ca",
    "http://id.who.int/icd/release/11/mms",
    "http://hl7.org/fhir/sid/icpc-1",
    "http://hl7.org/fhir/sid/icpc-2",
    "http://hl7.org/fhir/sid/icf",
    "http://hl7.org/fhir/sid/icf-nl",
    "http://hl7.org/fhir/ndfrt",
    "http://fdasis.nlm.nih.gov",
    "https://www.orpha.net",
    "http://human-phenotype-ontology.org",
    "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
];

/// Returns `system` as the report names it: itself when HL7 lists it, and
/// never another text of the input.
#[must_use]
pub fn system_name(system: &str) -> &'static str {
    LISTED
        .into_iter()
        .find(|listed| *listed == system)
        .unwrap_or(OTHER_SYSTEM)
}

/// The counts of the report: by value set, then by code.
pub type Counts = BTreeMap<String, BTreeMap<String, u64>>;

/// A code of a value set that wrote concept 0, as the source wrote it.
#[derive(Clone, PartialEq, Eq)]
pub struct Untranslated {
    /// The value set.
    pub map: &'static ValueMap,
    /// The text of the code element.
    pub code: String,
    /// Whether the map has an equivalent concept that the vocabulary holds as
    /// no Standard one.
    pub not_standard: bool,
}

impl fmt::Debug for Untranslated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Untranslated")
            .field("map", &self.map.name())
            .field("not_standard", &self.not_standard)
            .finish_non_exhaustive()
    }
}

/// The texts a run wrote concept 0 for, each with its count.
#[derive(Default)]
pub struct Tally {
    no_equivalent: Texts,
    not_standard: Texts,
    /// The operators of bounded numbers that no concept answered.
    operators: BTreeMap<&'static str, u64>,
}

/// The texts of each value set, by the set's name.
type Texts = BTreeMap<&'static str, (&'static ValueMap, BTreeMap<String, u64>)>;

impl fmt::Debug for Tally {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tally").finish_non_exhaustive()
    }
}

impl Tally {
    /// Counts `codes`.
    pub fn add(&mut self, codes: Vec<Untranslated>) {
        for code in codes {
            let sets = if code.not_standard {
                &mut self.not_standard
            } else {
                &mut self.no_equivalent
            };
            let (_map, texts) = sets
                .entry(code.map.name())
                .or_insert_with(|| (code.map, BTreeMap::new()));
            let count = texts.entry(code.code).or_default();
            *count = count.saturating_add(1);
        }
    }

    /// Counts the operators the vocabulary has no concept for, each a symbol of
    /// the value set or [`NOT_A_CODE`].
    pub fn add_operators(&mut self, symbols: &[&'static str]) {
        for &symbol in symbols {
            let count = self.operators.entry(symbol).or_default();
            *count = count.saturating_add(1);
        }
    }

    /// Returns the counts of the codes with no equivalent concept, and of the
    /// codes whose concept is not Standard, naming each code `values` knows
    /// and counting every other text under [`NOT_A_CODE`]. It asks `values`
    /// once for each text of a value set.
    pub async fn counts<V: ValueSource>(self, values: &V) -> (Counts, Counts) {
        let mut known = Known::new();
        let mut no_equivalent = named(self.no_equivalent, values, &mut known).await;
        if !self.operators.is_empty() {
            let operators = self
                .operators
                .into_iter()
                .map(|(symbol, count)| (symbol.to_owned(), count));
            no_equivalent.insert(OPERATORS.to_owned(), operators.collect());
        }
        (
            no_equivalent,
            named(self.not_standard, values, &mut known).await,
        )
    }
}

/// Whether each text asked so far is a code, by its value set and the text.
type Known = BTreeMap<(&'static str, String), bool>;

/// Returns the counts of `sets`, with every text `values` does not know as a
/// code under [`NOT_A_CODE`]; `known` holds the answers already given.
async fn named<V: ValueSource>(sets: Texts, values: &V, known: &mut Known) -> Counts {
    let mut counts = Counts::new();
    for (set, (map, texts)) in sets {
        let codes = counts.entry(set.to_owned()).or_default();
        for (text, count) in texts {
            let asked = (set, text.clone());
            let is_code = if let Some(answer) = known.get(&asked) {
                *answer
            } else {
                let answer = values.is_code(map, &text).await;
                known.insert(asked, answer);
                answer
            };
            let name = if is_code { text } else { NOT_A_CODE.to_owned() };
            let total = codes.entry(name).or_default();
            *total = total.saturating_add(count);
        }
    }
    counts
}
