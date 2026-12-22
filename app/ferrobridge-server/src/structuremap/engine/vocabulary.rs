// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `translate` answered from the OHDSI vocabulary (docs/architecture.md
//! sections 5.3 and 5.6).
//!
//! A map of the HL7 FHIR to OMOP guide writes a concept id with
//! `translate(code, map, 'code')` (FHIR R5 §7.8.0.8.2). On the OMOP route
//! the vocabulary answers it, never the guide's example `ConceptMap`s: the run
//! records each question with the vocabulary keys of its code and leaves the
//! element null, and the caller resolves the keys on the row's record date
//! and writes the concept ids with [`Output::answer`]. The concept a key
//! resolves to depends on the date its row records, which only the finished
//! row names.

use std::collections::BTreeMap;
use std::fmt;

use fhir_types::codec::{Number, Value};
use omop_cdm::vocabulary::{ConceptCode, ConceptId, SourceKey, VocabularyId};

use super::{Bound, MapError, Output, Place, Root, Run, Scope, Step, System, transform};
use crate::structuremap::syntax::Invocation;

/// The OHDSI `vocabulary_id` each FHIR code system URI is read as.
///
/// No specification maps one to the other: our own design. The defaults are
/// the URIs FHIR R4 names for the code systems the guide's maps read
/// (terminologies-systems.html) and the ids the OHDSI vocabulary gives them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Systems(BTreeMap<String, String>);

impl Default for Systems {
    fn default() -> Self {
        Self(BTreeMap::new())
            .with("http://snomed.info/sct", "SNOMED")
            .with("http://loinc.org", "LOINC")
            .with("http://www.nlm.nih.gov/research/umls/rxnorm", "RxNorm")
            .with("http://hl7.org/fhir/sid/cvx", "CVX")
            .with("http://unitsofmeasure.org", "UCUM")
    }
}

impl Systems {
    /// Returns this table with the code system `system` read as the
    /// vocabulary `vocabulary`.
    #[must_use]
    pub fn with(mut self, system: impl Into<String>, vocabulary: impl Into<String>) -> Self {
        self.0.insert(system.into(), vocabulary.into());
        self
    }

    /// Returns the key `code` of `system` is looked up by, `None` when the
    /// table names no vocabulary for the system or the code is wider than
    /// `CONCEPT.concept_code`.
    fn key(&self, system: &str, code: &str) -> Option<SourceKey> {
        // NOTE: a code no vocabulary column can hold is legitimately no key, so the refused
        // construction reads as an unmapped code that writes concept 0 (section 5.3).
        let vocabulary = VocabularyId::new(self.0.get(system)?.as_str()).ok()?;
        let code = ConceptCode::new(code).ok()?;
        Some(SourceKey::new(vocabulary, code))
    }
}

/// One concept a run asked the vocabulary for.
#[derive(Clone, PartialEq)]
pub struct Question {
    place: Place,
    keys: Vec<Option<SourceKey>>,
    codes: Vec<(Option<String>, String)>,
    map: String,
}

impl Question {
    /// Returns the key of each code the source carried, in the order of
    /// [`Question::codes`]; `None` for a code of no known system.
    #[must_use]
    pub fn keys(&self) -> &[Option<SourceKey>] {
        &self.keys
    }

    /// Returns the codes the source carried, in its order, each with its
    /// system when it states one.
    #[must_use]
    pub fn codes(&self) -> &[(Option<String>, String)] {
        &self.codes
    }

    /// Returns the concept map URL the map named.
    #[must_use]
    pub fn map(&self) -> &str {
        &self.map
    }
}

impl From<ConceptId> for Answered {
    fn from(concept: ConceptId) -> Self {
        Self {
            concept,
            beside: Vec::new(),
        }
    }
}

impl Question {
    /// Returns whether this question and `other` write one element, as the
    /// questions a map asks for each coding of a concept do.
    #[must_use]
    pub fn writes_with(&self, other: &Self) -> bool {
        self.place == other.place
    }

    /// Returns the element the answer is written to, and the element of the
    /// target that holds its row, `None` when the target is the row.
    #[must_use]
    pub fn element(&self) -> Option<(Option<&str>, &str)> {
        let mut members = self.place.steps.iter().filter_map(|step| match step {
            Step::Member(name) => Some(name.as_str()),
            Step::Index(_) => None,
        });
        let element = members.next_back()?;
        Some((members.next(), element))
    }
}

/// The answer to one question: the concept, and what is written beside it.
#[derive(Clone, PartialEq)]
pub struct Answered {
    /// The concept id.
    pub concept: ConceptId,
    /// The elements set beside the one the question left null, by name.
    pub beside: Vec<(String, Value)>,
}

impl fmt::Debug for Answered {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.beside.iter().map(|(name, _)| name.as_str()).collect();
        formatter
            .debug_struct("Answered")
            .field("concept", &self.concept)
            .field("beside", &names)
            .finish()
    }
}

impl fmt::Debug for Question {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Question")
            .field("keys", &self.keys.len())
            .field("map", &self.map)
            .finish_non_exhaustive()
    }
}

impl Output {
    /// Returns the value of the element `name` beside the one `question`
    /// writes, `None` when the map wrote none.
    pub fn beside(&mut self, question: &Question, name: &str) -> Option<&Value> {
        match self.row(&question.place)? {
            Value::Object(row) => row.get(name),
            _ => None,
        }
    }

    /// Writes `answers`, one per question in order, into the places the
    /// questions left null and beside them.
    ///
    /// # Errors
    /// Returns [`MapError::Answers`] when the count differs from the
    /// questions', and [`MapError::NotTarget`] when a place is gone.
    pub fn answer(&mut self, answers: &[Answered]) -> Result<(), MapError> {
        if answers.len() != self.questions.len() {
            return Err(MapError::Answers {
                asked: self.questions.len(),
                answered: answers.len(),
            });
        }
        for (question, answer) in std::mem::take(&mut self.questions).iter().zip(answers) {
            let slot = self
                .slot(&question.place)
                .ok_or_else(|| MapError::NotTarget(question.map.clone()))?;
            *slot = Value::Number(Number::from(answer.concept.get()));
            if let Some(Value::Object(row)) = self.row(&question.place) {
                for (name, value) in &answer.beside {
                    row.insert(name.clone(), value.clone());
                }
            }
        }
        Ok(())
    }

    /// Returns the object that holds the element at `place`.
    fn row(&mut self, place: &Place) -> Option<&mut Value> {
        let (_element, steps) = place.steps.split_last()?;
        self.slot(&Place {
            root: place.root,
            steps: steps.to_vec(),
            type_name: None,
        })
    }

    /// Returns the value at `place`.
    fn slot(&mut self, place: &Place) -> Option<&mut Value> {
        let mut node = match place.root {
            Root::Target => &mut self.target,
            Root::Produced(index) => self.produced.get_mut(index)?,
        };
        for step in &place.steps {
            node = match (step, node) {
                (Step::Member(name), Value::Object(object)) => object.get_mut(name)?,
                (Step::Index(index), Value::Array(items)) => items.get_mut(*index)?,
                _ => return None,
            };
        }
        Some(node)
    }
}

impl Run<'_> {
    /// Records `translate` as a question to the vocabulary and writes null
    /// as `element` of `place` until it is answered.
    pub(super) fn ask(
        &mut self,
        systems: &Systems,
        (place, element): (&Place, &str),
        (many, element_type): (bool, Option<String>),
        invocation: &Invocation,
        scope: &Scope,
    ) -> Result<Option<Bound>, MapError> {
        let [source, map, output] = invocation.params.as_slice() else {
            return Err(refused("takes a source, a concept map URL and an output"));
        };
        let map = transform::parameter(self, map, scope)
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| refused("takes the concept map URL as text"))?;
        // NOTE: R5 §7.8.0.8.2; `code` is the output that names the target code, here a concept id.
        if transform::parameter(self, output, scope).as_str() != Some("code") {
            return Err(refused(
                "asks the OHDSI vocabulary for a concept id, which only the output code names",
            ));
        }
        let codes = codes(&transform::coded(self, source, scope));
        let keys = codes
            .iter()
            .map(|(system, code)| systems.key(system.as_deref()?, code))
            .collect();
        let written = self.write(place, element, Value::Null, many, element_type)?;
        self.questions.push(Question {
            place: written.clone(),
            keys,
            codes,
            map,
        });
        Ok(Some(Bound::Target(written)))
    }
}

/// Returns the codes of a coded `source`, in order, each with its system when
/// it states one: a `Coding`, each coding of a `CodeableConcept`, or a bare
/// `code`.
fn codes(source: &Value) -> Vec<(Option<String>, String)> {
    let pair = |coding: &Value| {
        let system = coding.get("system").and_then(Value::as_str);
        let code = coding.get("code").and_then(Value::as_str)?;
        Some((system.map(str::to_owned), code.to_owned()))
    };
    if let Value::String(code) = source {
        return vec![(None, code.clone())];
    }
    match source.get("coding") {
        Some(Value::Array(codings)) => codings.iter().filter_map(pair).collect(),
        _ => pair(source).into_iter().collect(),
    }
}

/// Returns the refusal of `translate` for `reason`.
fn refused(reason: &'static str) -> MapError {
    MapError::Transform {
        name: String::from("translate"),
        reason,
    }
}

impl System {
    /// Returns `code` of this system as a `Coding`.
    pub(super) fn coding(&self, code: &str) -> Value {
        let mut object = fhir_types::codec::Object::new();
        object.insert(String::from("system"), Value::String(self.uri.clone()));
        if let Some(version) = &self.version {
            object.insert(String::from("version"), Value::String(version.clone()));
        }
        object.insert(String::from("code"), Value::String(code.to_owned()));
        Value::Object(object)
    }
}
