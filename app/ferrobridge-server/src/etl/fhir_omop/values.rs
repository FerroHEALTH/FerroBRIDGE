// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The small FHIR value sets the guide's maps translate, answered by the
//! terminology server (`docs/architecture.md` §5.6).
//!
//! `Patient.gender`, `Encounter.class` and the like are codes of FHIR and HL7
//! code systems the OHDSI vocabulary does not hold, so no `CONCEPT` row
//! answers them. The guide has them translated with
//! `ConceptMap/$translate` (§f2o-038) and ships example maps only, so the
//! bridge ships its own as the FHIR package `terminology/omop-values/`. No
//! specification governs the package: our own design.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use ferrobridge_term::client::Client;
use ferrobridge_term::outcome::{LookupOutcome, TranslateOutcome};
use ferrobridge_term::request::Translation;
use omop_cdm::fields::KeyFields;
use omop_cdm::vocabulary::{ConceptId, ConceptResolver, LookupError};

/// One value set the guide's maps translate and the `ConceptMap` of
/// `terminology/omop-values/` that answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueMap {
    /// The name the guide's own `ConceptMap` URL ends in, `None` when the guide
    /// gives the translation in its text alone.
    guide: Option<&'static str>,
    /// The `id` the package's `ConceptMap` URL ends in.
    id: &'static str,
    /// The code system the source element is bound to.
    system: &'static str,
    /// A code the map holds, which shows a server has it loaded.
    held: &'static str,
    /// Every code of the value set the element is bound to as `required`,
    /// empty for an element that takes other codes.
    bound: &'static [&'static str],
}

/// The base of the guide's `ConceptMap` URLs.
const GUIDE_BASE: &str = "http://hl7.org/fhir/uv/omop/ConceptMap/";

/// The base of the package's `ConceptMap` URLs.
const PACKAGE_BASE: &str = "https://ferrobridge.eu/fhir/omop/ConceptMap/";

/// The code system `AllergyIntolerance.category` is bound to.
const ALLERGY_CATEGORY: &str = "http://hl7.org/fhir/allergy-intolerance-category";

/// Every code of `AllergyIntolerance.category`.
const ALLERGY_CATEGORIES: [&str; 4] = ["food", "medication", "environment", "biologic"];

/// The code system of the race and ethnicity categories of US Core, the CDC's
/// "Race and Ethnicity".
const CDC_RACE_AND_ETHNICITY: &str = "urn:oid:2.16.840.1.113883.6.238";

/// The map of a person's race.
pub static RACE: ValueMap = ValueMap {
    guide: None,
    id: "person-race",
    system: CDC_RACE_AND_ETHNICITY,
    held: "2106-3",
    bound: &["1002-5", "2028-9", "2054-5", "2076-8", "2106-3", "2131-1"],
};

/// The map of a person's ethnicity.
pub static ETHNICITY: ValueMap = ValueMap {
    guide: None,
    id: "person-ethnicity",
    system: CDC_RACE_AND_ETHNICITY,
    held: "2135-2",
    bound: &["2135-2", "2186-5"],
};

/// Every value map of the package.
pub static VALUE_MAPS: [&ValueMap; 11] = [
    &RACE,
    &ETHNICITY,
    &ValueMap {
        guide: Some("GenderClass"),
        id: "patient-gender",
        system: "http://hl7.org/fhir/administrative-gender",
        held: "male",
        bound: &["male", "female", "other", "unknown"],
    },
    &ValueMap {
        guide: Some("EncounterClass"),
        id: "encounter-class",
        system: "http://terminology.hl7.org/CodeSystem/v3-ActCode",
        held: "AMB",
        bound: &[],
    },
    &ValueMap {
        guide: Some("EncounterAdmitSource"),
        id: "encounter-admit-source",
        system: "http://terminology.hl7.org/CodeSystem/admit-source",
        held: "emd",
        bound: &[],
    },
    &ValueMap {
        guide: Some("EncounterDischargeDisposition"),
        id: "encounter-discharge-disposition",
        system: "http://terminology.hl7.org/CodeSystem/discharge-disposition",
        held: "home",
        bound: &[],
    },
    &ValueMap {
        guide: Some("ImmunizationRoute"),
        id: "immunization-route",
        system: "http://terminology.hl7.org/CodeSystem/v3-RouteOfAdministration",
        held: "IM",
        bound: &[],
    },
    &ValueMap {
        guide: Some("ImmunizationSource"),
        id: "immunization-origin",
        system: "http://terminology.hl7.org/CodeSystem/immunization-origin",
        held: "recall",
        bound: &[],
    },
    &ValueMap {
        guide: Some("AllergyType"),
        id: "allergy-category",
        system: ALLERGY_CATEGORY,
        held: "food",
        bound: &ALLERGY_CATEGORIES,
    },
    &ValueMap {
        guide: Some("IntoleranceType"),
        id: "intolerance-category",
        system: ALLERGY_CATEGORY,
        held: "food",
        bound: &ALLERGY_CATEGORIES,
    },
    &ValueMap {
        guide: Some("ConditionStatusConcepts"),
        id: "condition-status",
        system: "http://terminology.hl7.org/CodeSystem/condition-clinical",
        held: "resolved",
        bound: &[],
    },
];

impl ValueMap {
    /// Returns the value map that answers the guide's `ConceptMap` `url`,
    /// `None` when the OHDSI vocabulary answers it.
    #[must_use]
    pub fn of(url: &str) -> Option<&'static Self> {
        let name = url.strip_prefix(GUIDE_BASE)?;
        VALUE_MAPS
            .iter()
            .copied()
            .find(|map| map.guide == Some(name))
    }

    /// Returns the canonical URL of the package's `ConceptMap`.
    #[must_use]
    pub fn url(&self) -> String {
        format!("{PACKAGE_BASE}{}", self.id)
    }

    /// Returns the name the run report counts the value set under.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.id
    }

    /// Returns whether `text` is a code of the value set, `None` when the
    /// element takes codes this map does not list.
    fn lists(&self, text: &str) -> Option<bool> {
        (!self.bound.is_empty()).then(|| self.bound.contains(&text))
    }

    /// Returns the code system the source element is bound to.
    #[must_use]
    pub fn system(&self) -> &'static str {
        self.system
    }
}

/// A value the terminology server did not answer, which stops the run: the
/// answer is unknown, and concept 0 would say the code has none.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ValueError {
    /// The server refused or failed the translation.
    #[error("the terminology server did not translate through {url}")]
    Server {
        /// The `ConceptMap`.
        url: String,
        /// Why.
        #[source]
        source: Box<ferrobridge_term::error::Error>,
    },
    /// The server does not answer a code the `ConceptMap` holds.
    #[error(
        "the terminology server holds no {url}: load the package terminology/omop-values into it"
    )]
    NotLoaded {
        /// The `ConceptMap`.
        url: String,
    },
    /// The server's answer names no one concept id.
    #[error("the terminology server's answer through {url} names no one OMOP concept id")]
    NoConcept {
        /// The `ConceptMap`.
        url: String,
    },
    /// The concept could not be looked up in the CDM's vocabulary.
    #[error("the vocabulary was not asked whether a translated concept is Standard")]
    Vocabulary(#[source] LookupError),
}

/// What a [`ValueSource`] answers for one code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The Standard concept the code is equivalent to.
    Concept(ConceptId),
    /// The map holds no equivalent concept for the code.
    NoEquivalent,
    /// The vocabulary holds the code's concept as no Standard one.
    NotStandard,
}

/// What answers the codes of a [`ValueMap`].
pub trait ValueSource: Sync {
    /// Returns what `map` answers for `code`.
    fn concept(
        &self,
        map: &'static ValueMap,
        code: &str,
    ) -> impl Future<Output = Result<Answer, ValueError>> + Send;

    /// Returns whether the loaded vocabulary holds `concept` as a valid Standard
    /// one.
    fn is_standard(
        &self,
        concept: ConceptId,
    ) -> impl Future<Output = Result<bool, ValueError>> + Send;

    /// Returns the concept the loaded vocabulary names the key column of the CDM
    /// table `table` by, `None` when it names none.
    fn key_field(&self, table: &str) -> Option<ConceptId>;

    /// Returns whether `text` is known to be a code of the value set of
    /// `map`, so a report may name it.
    fn is_code(&self, map: &'static ValueMap, text: &str) -> impl Future<Output = bool> + Send;

    /// Returns whether `text` is known to be the address of a code system, so a
    /// report may name it.
    fn is_system(&self, text: &str) -> impl Future<Output = bool> + Send;
}

/// The value maps on the `[terminology]` server, each code asked once a run.
#[derive(Debug)]
pub struct ServerMaps<'a> {
    client: &'a Client,
    answers: Mutex<BTreeMap<(&'static str, String), Option<ConceptId>>>,
}

impl<'a> ServerMaps<'a> {
    /// Returns the value maps `client` answers, once the server has shown it
    /// holds each of them.
    ///
    /// # Errors
    ///
    /// Returns [`ValueError`] when the server does not answer, or answers no
    /// translation for a code a map holds.
    pub async fn connect(client: &'a Client) -> Result<Self, ValueError> {
        let values = Self {
            client,
            answers: Mutex::new(BTreeMap::new()),
        };
        for map in VALUE_MAPS {
            if values.translated(map, map.held).await?.is_none() {
                return Err(ValueError::NotLoaded { url: map.url() });
            }
        }
        Ok(values)
    }

    /// Returns whether `text` is a code the value set of `map` lists, or one
    /// the server finds in its code system (`CodeSystem/$lookup`).
    pub async fn is_code(&self, map: &'static ValueMap, text: &str) -> bool {
        if let Some(listed) = map.lists(text) {
            return listed;
        }
        // NOTE: no specification governs this: our own design; a text the server does not
        // confirm, a failed lookup included, is counted and never named.
        matches!(
            self.client.lookup(map.system, text, None).await,
            Ok(LookupOutcome::Found { .. })
        )
    }

    /// Returns whether the server registers or serves a code system under the
    /// address `text`.
    pub async fn is_system(&self, text: &str) -> bool {
        // NOTE: no specification governs this: our own design; a text the server does not
        // confirm, a failed search included, is counted and never named.
        matches!(
            self.client.registered_code_system_count(text).await,
            Ok(1..)
        ) || matches!(self.client.code_system_count(text).await, Ok(1..))
    }

    /// Returns the concept id the server translates `code` to through `map`.
    async fn translated(
        &self,
        map: &'static ValueMap,
        code: &str,
    ) -> Result<Option<ConceptId>, ValueError> {
        let asked = (map.id, code.to_owned());
        // NOTE: no specification governs this: our own design; an answer is inserted whole, so
        // a map a panicking thread left behind is still sound.
        let held = self
            .answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&asked)
            .copied();
        if let Some(answer) = held {
            return Ok(answer);
        }
        let question = Translation::new(map.system, code).with_concept_map(map.url());
        let outcome =
            self.client
                .translate(&question)
                .await
                .map_err(|source| ValueError::Server {
                    url: map.url(),
                    source: Box::new(source),
                })?;
        let answer = match outcome {
            TranslateOutcome::NoMatch { .. } => None,
            TranslateOutcome::Translated { matches, .. } => {
                let mut codes: Vec<&str> = matches
                    .iter()
                    .filter(|found| found.accepted())
                    .filter_map(|found| found.concept.as_ref()?.code.as_deref())
                    .collect();
                codes.sort_unstable();
                codes.dedup();
                match codes.as_slice() {
                    [] => None,
                    [only] => Some(
                        only.parse::<i32>()
                            .map(ConceptId::new)
                            .map_err(|_text| ValueError::NoConcept { url: map.url() })?,
                    ),
                    _ => return Err(ValueError::NoConcept { url: map.url() }),
                }
            }
            // NOTE: `TranslateOutcome` may grow; an outcome this code does not know is no answer.
            _ => return Err(ValueError::NoConcept { url: map.url() }),
        };
        self.answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(asked, answer);
        Ok(answer)
    }
}

/// The value maps on the terminology server, each concept checked against the
/// vocabulary the CDM database holds.
#[derive(Debug)]
pub struct ServerValues<'a> {
    /// The maps the server answers.
    pub maps: ServerMaps<'a>,
    /// The vocabulary of the CDM database.
    pub vocabulary: ConceptResolver,
    /// The concepts of the CDM's key columns, read from that vocabulary.
    pub fields: KeyFields,
}

impl ValueSource for ServerValues<'_> {
    async fn concept(&self, map: &'static ValueMap, code: &str) -> Result<Answer, ValueError> {
        let Some(concept) = self.maps.translated(map, code).await? else {
            return Ok(Answer::NoEquivalent);
        };
        // NOTE: HL7 FHIR to OMOP 2.0.0 §f2o-031; a *_concept_id column takes a Standard concept
        // alone, and the vocabulary release loaded decides which one is.
        Ok(if self.is_standard(concept).await? {
            Answer::Concept(concept)
        } else {
            Answer::NotStandard
        })
    }

    async fn is_standard(&self, concept: ConceptId) -> Result<bool, ValueError> {
        self.vocabulary
            .is_standard(concept)
            .await
            .map_err(ValueError::Vocabulary)
    }

    fn key_field(&self, table: &str) -> Option<ConceptId> {
        self.fields.of(table)
    }

    async fn is_code(&self, map: &'static ValueMap, text: &str) -> bool {
        self.maps.is_code(map, text).await
    }

    async fn is_system(&self, text: &str) -> bool {
        self.maps.is_system(text).await
    }
}
