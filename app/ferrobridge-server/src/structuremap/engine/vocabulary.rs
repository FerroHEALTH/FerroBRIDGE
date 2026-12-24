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

/// The OHDSI vocabularies each FHIR code system URI is read as.
///
/// The table starts empty: no publication connects the two, so the caller
/// says which system is read as which vocabulary. A system may be held with no
/// vocabulary, which says that OHDSI has none for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Systems(BTreeMap<String, Vec<String>>);

impl Systems {
    /// Returns this table with the code system `system` read as the
    /// vocabulary `vocabulary` too, after those it is read as already.
    #[must_use]
    pub fn with(mut self, system: impl Into<String>, vocabulary: impl Into<String>) -> Self {
        self.0
            .entry(system.into())
            .or_default()
            .push(vocabulary.into());
        self
    }

    /// Returns this table holding `system` with no vocabulary, unless it is
    /// read as one already.
    #[must_use]
    pub fn without(mut self, system: impl Into<String>) -> Self {
        self.0.entry(system.into()).or_default();
        self
    }

    /// Returns this table with every system of `stated` read as `stated`
    /// says, whatever this one says.
    #[must_use]
    pub fn overridden(mut self, stated: &Self) -> Self {
        self.0.extend(stated.0.clone());
        self
    }

    /// Returns whether the table holds `system`, with a vocabulary or
    /// without one.
    #[must_use]
    pub fn holds(&self, system: &str) -> bool {
        self.0.contains_key(system)
    }

    /// Returns each system both tables read as a vocabulary and not as the
    /// same ones, with what this table and `other` say.
    #[must_use]
    pub fn disagreements(&self, other: &Self) -> Vec<(String, String, String)> {
        self.0
            .iter()
            .filter_map(|(system, mine)| {
                let theirs = other.0.get(system)?;
                let apart = !mine.is_empty()
                    && !theirs.is_empty()
                    && !theirs.iter().all(|vocabulary| mine.contains(vocabulary));
                apart.then(|| (system.clone(), mine.join(", "), theirs.join(", ")))
            })
            .collect()
    }

    /// Returns the keys `code` of `system` is looked up by, one for each
    /// vocabulary of the system; none for a code wider than
    /// `CONCEPT.concept_code`, and `None` for a system the table lacks or holds
    /// with no vocabulary.
    fn keys(&self, system: &str, code: &str) -> Option<Vec<SourceKey>> {
        // NOTE: a code no vocabulary column can hold is legitimately no key, so the refused
        // construction reads as an unmapped code that writes concept 0 (section 5.3).
        let vocabularies = self.0.get(system).filter(|held| !held.is_empty())?;
        let key = |vocabulary: &String| {
            Some(SourceKey::new(
                VocabularyId::new(vocabulary.as_str()).ok()?,
                ConceptCode::new(code).ok()?,
            ))
        };
        Some(vocabularies.iter().filter_map(key).collect())
    }
}

/// One code a `translate` reads.
#[derive(Clone, PartialEq, Eq)]
pub struct Asked {
    /// The code system, when the source states one.
    pub system: Option<String>,
    /// The code.
    pub code: String,
    /// Whether a user chose the coding (FHIR R4 `Coding.userSelected`).
    pub selected: bool,
    /// The vocabulary keys of the code, `None` when its system is not one the
    /// table reads.
    pub keys: Option<Vec<SourceKey>>,
}

impl fmt::Debug for Asked {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Asked").finish_non_exhaustive()
    }
}

/// One concept a run asked the vocabulary for.
#[derive(Clone, PartialEq)]
pub struct Question {
    place: Place,
    codes: Vec<Asked>,
    map: String,
}

impl Question {
    /// Returns the codes the source carried, in its order.
    #[must_use]
    pub fn codes(&self) -> &[Asked] {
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

    /// Returns the place of the row the answer is written in: `/` for the
    /// target itself, and `/member[index]` for an item of its member.
    #[must_use]
    pub fn occurrence(&self) -> String {
        let row = self
            .place
            .steps
            .split_last()
            .map_or(&[][..], |(_element, row)| row);
        let mut occurrence = String::from("/");
        for step in row {
            match step {
                Step::Member(name) => occurrence.push_str(name),
                Step::Index(index) => {
                    occurrence.push('[');
                    occurrence.push_str(&index.to_string());
                    occurrence.push(']');
                }
            }
        }
        occurrence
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
            .field("codes", &self.codes.len())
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
        let codes = codes(&transform::coded(self, source, scope), systems);
        let written = self.write(place, element, Value::Null, many, element_type)?;
        self.questions.push(Question {
            place: written.clone(),
            codes,
            map,
        });
        Ok(Some(Bound::Target(written)))
    }
}

/// Returns the codes of a coded `source`, in order, each with its keys in
/// `systems`: a `Coding`, each coding of a `CodeableConcept`, or a bare `code`.
fn codes(source: &Value, systems: &Systems) -> Vec<Asked> {
    let asked = |coding: &Value| {
        let system = coding.get("system").and_then(Value::as_str);
        let code = coding.get("code").and_then(Value::as_str)?;
        Some(Asked {
            system: system.map(str::to_owned),
            code: code.to_owned(),
            selected: coding.get("userSelected") == Some(&Value::Bool(true)),
            keys: system.and_then(|system| systems.keys(system, code)),
        })
    };
    if let Value::String(code) = source {
        return vec![Asked {
            system: None,
            code: code.clone(),
            selected: false,
            keys: None,
        }];
    }
    match source.get("coding") {
        Some(Value::Array(codings)) => codings.iter().filter_map(asked).collect(),
        _ => asked(source).into_iter().collect(),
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
        if self.selected {
            object.insert(String::from("userSelected"), Value::Bool(true));
        }
        Value::Object(object)
    }
}
