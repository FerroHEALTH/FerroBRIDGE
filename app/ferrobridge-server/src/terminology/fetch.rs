// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The calls a session makes for the questions a run met, and the R4 answers
//! the engine reads from what the client decoded.

use core::error::Error;
use std::collections::BTreeSet;
use std::sync::Arc;

use ferrobridge_term::client::Client;
use ferrobridge_term::concept::{Concept, Match};
use ferrobridge_term::freshness::{Fresh, Freshness};
use ferrobridge_term::outcome::{BatchOutcome, LookupOutcome, TranslateOutcome};
use ferrobridge_term::request::{Request, Translation};
use fhir_types::r4::coding::Coding;
use fhir_types::r4::operations::code_system_lookup::CodeSystemLookupResponse;
use fhir_types::r4::operations::concept_map_translate::{
    ConceptMapTranslateResponse, ConceptMapTranslateResponseMatch,
};
use fhir_types::r4::primitives;
use fhir_types::r4::primitives::{Boolean, Canonical, Code, Uri};

/// What the server answered for one question, shared across the repeated
/// runs: its response, or the failure it answered with.
pub(super) type Stored<R> = Result<R, Shared>;

/// A failure in the form every run that meets its question shares.
pub(super) type Shared = Arc<dyn Error + Send + Sync>;

/// What the server answered for one `$translate`.
pub(super) type Answer = Stored<ConceptMapTranslateResponse>;

/// What the server answered for one `$lookup`: the details, `None` for a
/// code it does not know.
pub(super) type Displayed = Stored<Option<CodeSystemLookupResponse>>;

/// One `$lookup` question: the system, the code and the version.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Lookup {
    /// The code system.
    pub(super) system: String,
    /// The code.
    pub(super) code: String,
    /// The code system version, when the coding names one.
    pub(super) version: Option<String>,
}

impl Lookup {
    /// Returns the client request this question sends.
    fn request(&self) -> Request {
        Request::Lookup {
            system: self.system.clone(),
            code: self.code.clone(),
            version: self.version.clone(),
            date: None,
            display_language: None,
            properties: Vec::new(),
        }
    }
}

/// The answers to every question a round of runs met, each with the
/// freshness its server stated.
pub(super) type Fetched = (
    Vec<(Translation, Answer, Freshness)>,
    Vec<(Lookup, Displayed, Freshness)>,
);

/// Returns the answer to every question of `translations` and `lookups`.
///
/// One question is one call; several are one `batch`, answered by position.
/// A batch that failed as a whole is the answer of every question it carried.
pub(super) async fn fetch(
    client: &Client,
    translations: BTreeSet<Translation>,
    lookups: BTreeSet<Lookup>,
) -> Fetched {
    let translations: Vec<Translation> = translations.into_iter().collect();
    let lookups: Vec<Lookup> = lookups.into_iter().collect();
    match (translations.as_slice(), lookups.as_slice()) {
        ([one], []) => {
            let (answer, freshness) = read(client.translate_fresh(one).await, response);
            return (vec![(one.clone(), answer, freshness)], Vec::new());
        }
        ([], [one]) => {
            let answer = client
                .lookup_fresh(&one.system, &one.code, one.version.as_deref())
                .await;
            let (answer, freshness) = read(answer, displayed);
            return (Vec::new(), vec![(one.clone(), answer, freshness)]);
        }
        _ => {}
    }
    let requests: Vec<Request> = translations
        .iter()
        .cloned()
        .map(Request::Translate)
        .chain(lookups.iter().map(Lookup::request))
        .collect();
    match client.batch_fresh(&requests).await {
        Ok(entries) => {
            let mut entries = entries.into_iter();
            let translated = translations
                .into_iter()
                .zip(entries.by_ref())
                .map(|(translation, entry)| {
                    let answer: Answer = match entry.value {
                        Ok(BatchOutcome::Translate(outcome)) => response(&outcome),
                        Ok(_) => Err(Arc::new(UnexpectedAnswer)),
                        Err(error) => Err(Arc::new(error)),
                    };
                    (translation, answer, entry.freshness)
                })
                .collect();
            let looked_up = lookups
                .into_iter()
                .zip(entries)
                .map(|(lookup, entry)| {
                    let answer: Displayed = match entry.value {
                        Ok(BatchOutcome::Lookup(outcome)) => displayed(&outcome),
                        Ok(_) => Err(Arc::new(UnexpectedAnswer)),
                        Err(error) => Err(Arc::new(error)),
                    };
                    (lookup, answer, entry.freshness)
                })
                .collect();
            (translated, looked_up)
        }
        Err(error) => {
            let error: Shared = Arc::new(error);
            (
                translations
                    .into_iter()
                    .map(|translation| {
                        (
                            translation,
                            Err(Arc::clone(&error)),
                            Freshness::not_storable(),
                        )
                    })
                    .collect(),
                lookups
                    .into_iter()
                    .map(|lookup| (lookup, Err(Arc::clone(&error)), Freshness::not_storable()))
                    .collect(),
            )
        }
    }
}

/// Returns the answer `decode` reads from what one call `fetched`, with its
/// freshness, or the call's failure, which is never kept.
fn read<O, R>(
    fetched: Result<Fresh<O>, ferrobridge_term::error::Error>,
    decode: fn(&O) -> Stored<R>,
) -> (Stored<R>, Freshness) {
    match fetched {
        Ok(fresh) => (decode(&fresh.value), fresh.freshness),
        Err(error) => {
            let failed: Shared = Arc::new(error);
            (Err(failed), Freshness::not_storable())
        }
    }
}

/// A batch entry answered with an outcome of another operation.
#[derive(Debug, thiserror::Error)]
#[error("the terminology server answered a batch entry with another operation's outcome")]
pub struct UnexpectedAnswer;

/// Returns the R4 `$translate` answer `outcome` carries.
///
/// The client carries each match's equivalence, concept and source; `product`
/// and the other `out` parts the client does not decode are absent here, and
/// the engine reads none of them.
fn response(outcome: &TranslateOutcome) -> Answer {
    match outcome {
        TranslateOutcome::Translated {
            matches, message, ..
        } => Ok(ConceptMapTranslateResponse {
            result: Boolean::from(true),
            message: message.as_deref().map(primitives::String::from),
            r#match: matches.iter().map(matched).collect(),
            ..ConceptMapTranslateResponse::default()
        }),
        TranslateOutcome::NoMatch { message, .. } => Ok(ConceptMapTranslateResponse {
            result: Boolean::from(false),
            message: message.as_deref().map(primitives::String::from),
            ..ConceptMapTranslateResponse::default()
        }),
        _ => Err(Arc::new(UnexpectedAnswer)),
    }
}

/// Returns the R4 `$lookup` answer `outcome` carries, `None` for a code the
/// server does not know.
///
/// The engine reads the display alone, so the designations and properties
/// the client decoded stay out of the answer.
fn displayed(outcome: &LookupOutcome) -> Displayed {
    match outcome {
        LookupOutcome::Found {
            name,
            version,
            display,
            warnings,
            ..
        } => Ok(Some(CodeSystemLookupResponse {
            name: primitives::String::from(name.as_str()),
            version: version.as_deref().map(primitives::String::from),
            display: primitives::String::from(display.as_str()),
            warning: warnings
                .iter()
                .map(|warning| primitives::String::from(warning.as_str()))
                .collect(),
            ..CodeSystemLookupResponse::default()
        })),
        LookupOutcome::NotFound { .. } => Ok(None),
        _ => Err(Arc::new(UnexpectedAnswer)),
    }
}

/// Returns one R4 `match` part.
fn matched(found: &Match) -> ConceptMapTranslateResponseMatch {
    ConceptMapTranslateResponseMatch {
        equivalence: found
            .equivalence
            .as_ref()
            .map(|equivalence| Code::from(equivalence.as_str())),
        concept: found.concept.as_ref().map(coding),
        source: found.source.as_deref().map(Canonical::from),
        normalized_concept: found.normalized_concept.as_ref().map(coding),
        ..ConceptMapTranslateResponseMatch::default()
    }
}

/// Returns the R4 `Coding` of `concept`.
fn coding(concept: &Concept) -> Coding {
    Coding {
        system: concept.system.as_deref().map(Uri::from),
        version: concept.version.as_deref().map(primitives::String::from),
        code: concept.code.as_deref().map(Code::from),
        display: concept.display.as_deref().map(primitives::String::from),
        ..Coding::default()
    }
}
