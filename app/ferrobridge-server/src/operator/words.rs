// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The words of an allergy a failure asks about, and the answer of a person.
//!
//! `GET /operator/failures/{id}/words` reads the words from the CDR for one request, and
//! `POST` records whether they name an allergen or say that there is no allergy. Both ask
//! for the scope to read an `AllergyIntolerance` beside the operator scope, since the
//! words are patient data. Where the CDR takes the token of a person, it is asked under
//! theirs and decides for itself. No log line, history or answer of an error holds a word.
//! No specification governs the operator surface: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the words are read from the canonical JSON of a composition"
)]

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use ferrobridge_operator_api::failures::Lane;
use ferrobridge_operator_api::words::{Answer, Answered, Asked, Says, Words};
use ferrohealth_smart::kind::CallerKind;
use ferrohealth_smart::resource::Access;
use http::{HeaderMap, StatusCode};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_rm::v1_2::composition::composition::Composition;
use serde_json::Value;

use super::failures::unavailable;
use super::guard::{self, audited};
use super::lane::Optional as _;
use super::refused::Refused;
use super::save::{reasoned, subject_of};
use crate::cdr::CdrClient;
use crate::cdr::error::CdrError;
use crate::cdr::held::Held;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::failures::queue::Queue;
use crate::failures::words::{Question, Said, in_words_key, words_in};
use crate::identity::allergy::{Allergies, Allergy, Settled, SettledWords};
use crate::identity::placed::{self, Key};
use crate::identity::state::erased::holding;
use crate::identity::store::StoreError;
use crate::problem::Kind;

/// The archetype an allergy is stored on.
const ALLERGY: &str = "openEHR-EHR-EVALUATION.adverse_reaction_risk.v2";

/// The node of its substance.
// NOTE: openEHR CKM EVALUATION.adverse_reaction_risk.v2, at0002 "Substance".
const SUBSTANCE: &str = "at0002";

/// How many of the patients with the same words are looked at for one that still stands.
const LOOKS: usize = 5;

/// How often a row another writer changed meanwhile is written again.
const TRIES: usize = 4;

/// The queue and the facade the words are read through, each `None` on a bridge that has
/// none.
pub(crate) type Desk = (Option<Arc<Queue>>, Option<Arc<Facade>>);

/// The routes, behind the guard of `smart` for a person who may read an allergy.
pub(crate) fn routes(desk: Desk, smart: &crate::smart::Smart) -> Router {
    Router::new()
        .route("/operator/failures/{id}/words", get(words).post(answer))
        .with_state(desk)
        .route_layer(guard::reading("AllergyIntolerance", smart))
}

/// One question about words, before they are read.
struct Open {
    /// What a person settles the words by.
    words: String,
    /// The compositions it is about, the newest last.
    compositions: Vec<String>,
}

/// Returns the queue and the facade of `desk`.
fn both(desk: Desk) -> Result<(Arc<Queue>, Arc<Facade>), Refused> {
    let (queue, facade) = desk;
    Ok((queue.ok_or(Queue::OFF)?, facade.ok_or(Facade::OFF)?))
}

/// `GET /operator/failures/{id}/words`: the words nobody answered for yet.
async fn words(
    State(desk): State<Desk>,
    Path(id): Path<String>,
    access: Access,
    headers: HeaderMap,
) -> Result<Response, Refused> {
    let (queue, facade) = both(desk)?;
    let client = reader(&facade, &access, &headers).await?;
    let question = question(&queue, &id).await?;
    let mut asked = Vec::new();
    for open in open_of(&queue, &facade, &question)
        .await?
        .unwrap_or_default()
    {
        let mut read = None;
        for composition in open.compositions.iter().rev().take(LOOKS) {
            if let Some(held) = standing(&client, &queue, composition).await? {
                read = Some((composition.clone(), held));
                break;
            }
        }
        let (composition, substance) = match read {
            Some((composition, held)) => (composition, substance(&held)),
            None => match open.compositions.last() {
                Some(newest) => (newest.clone(), None),
                None => continue,
            },
        };
        let (words, code) = substance.unwrap_or_default();
        asked.push(Asked {
            composition,
            compositions: open.compositions,
            words,
            code,
        });
    }
    audited!(
        subject_of(&access),
        "failures-words-read",
        StatusCode::OK,
        failure = id.as_str()
    )
    .await;
    Ok(axum::Json(Words { asked }).into_response())
}

/// `POST /operator/failures/{id}/words`: records what a person says of the words.
///
/// Words that say that there is no allergy are recorded once no patient the entry asks
/// about has them in the record any more, since the entry is what reminds of them.
async fn answer(
    State(desk): State<Desk>,
    Path(id): Path<String>,
    access: Access,
    headers: HeaderMap,
    axum::Json(answer): axum::Json<Answer>,
) -> Result<Response, Refused> {
    let (queue, facade) = both(desk)?;
    let reason = reasoned(&answer.reason).ok_or(Refused::Problem(
        Kind::ReasonRequired,
        "an answer names its reason in one short line",
    ))?;
    let client = reader(&facade, &access, &headers).await?;
    let question = question(&queue, &id).await?;
    let open = answered_for(&queue, &facade, &question, &answer.composition).await?;
    if answer.says == Says::SaysThereIsNone {
        let mut left = Vec::new();
        for composition in &open.compositions {
            if standing(&client, &queue, composition).await?.is_some() {
                left.push(composition.clone());
            }
        }
        if !left.is_empty() {
            return Ok(axum::Json(Answered {
                is_closed: false,
                standing: left,
            })
            .into_response());
        }
        for composition in &open.compositions {
            says_none(&queue, &facade, composition).await?;
        }
    }
    let names = answer.says == Says::NamesAnAllergen;
    settle(&facade, &open.words, names).await?;
    let said = Said {
        says: answer.says,
        by: subject_of(&access),
        reason: &reason,
    };
    let is_closed = close(&queue, &facade, (&question, &open), said).await?;
    audited!(
        said.by,
        if names {
            "failures-names-an-allergen"
        } else {
            "failures-says-there-is-none"
        },
        StatusCode::OK,
        reason = reason.as_str(),
        failure = id.as_str(),
    )
    .await;
    Ok(axum::Json(Answered {
        is_closed,
        standing: Vec::new(),
    })
    .into_response())
}

/// Whether the failure `id` still asks a person about words, so that an answer alone
/// closes it.
///
/// # Errors
/// Returns the refusal of a store that could not be read.
pub(super) async fn still_asks(queue: &Queue, facade: &Facade, id: u64) -> Result<bool, Refused> {
    let question = queue
        .question(id)
        .await
        .map_err(|error| unavailable(&error))?;
    let Some(question) = question else {
        return Ok(false);
    };
    let open = open_of(queue, facade, &question).await?;
    Ok(open.is_some_and(|open| !open.is_empty()))
}

/// Returns the client that reads as the person behind `access`.
async fn reader(
    facade: &Facade,
    access: &Access,
    headers: &HeaderMap,
) -> Result<CdrClient, Refused> {
    let is_a_patient = access.caller().is_some_and(|caller| {
        matches!(
            caller.kind(),
            CallerKind::Patient | CallerKind::RelatedPerson
        )
    });
    if is_a_patient {
        return Err(MAY_NOT_READ);
    }
    let client = facade.client().for_caller(access, headers).await;
    client.map_err(|refusal| {
        tracing::warn!(error = %ferrohealth_server::run::chain(&refusal), "a person was not carried onto the CDR to read the words of an allergy");
        MAY_NOT_READ
    })
}

/// The refusal of a person who may not read the words.
const MAY_NOT_READ: Refused = Refused::Blank(
    StatusCode::FORBIDDEN,
    "your account may not read the record of this patient",
);

/// Returns the question of the failure `id`.
async fn question(queue: &Queue, id: &str) -> Result<Question, Refused> {
    let question = match id.parse::<u64>() {
        Ok(id) => queue
            .question(id)
            .await
            .map_err(|error| unavailable(&error))?,
        Err(_) => None,
    };
    question.ok_or(Refused::Problem(
        Kind::NotFound,
        "no failure with this number asks about the words of an allergy",
    ))
}

/// Returns the refusal of a store that could not be read or written.
fn unread(error: &StoreError) -> Refused {
    tracing::warn!(error = %ferrohealth_server::run::chain(error), "what is asked about the words of an allergy could not be read or written");
    Refused::Problem(
        Kind::FailuresUnavailable,
        "the state store could not be read or written; ask again",
    )
}

/// Whether the bridge stored `one` in `composition`.
fn is_in(one: &Allergy, composition: &str) -> bool {
    let version = one.version.as_deref();
    one.resource.is_some() && version.and_then(|one| one.split("::").next()) == Some(composition)
}

/// A row of allergies as it was read, with the key and the revision a write names.
type Row = (Key, Option<i64>, Allergies);

/// Returns the allergies of the patient in whose record the bridge stored `composition`.
async fn row_of(queue: &Queue, facade: &Facade, composition: &str) -> Result<Option<Row>, Refused> {
    let ehrs = holding(queue.pool(), composition).await;
    for ehr in ehrs.map_err(|error| unread(&error))? {
        let key = Key::of_ehr::<Allergies>(facade.store(), &ehr);
        let held = placed::read::<Allergies>(facade.store(), &key).await;
        if let Some(held) = held.map_err(|error| unread(&error))?
            && (held.record.allergies.iter()).any(|one| is_in(one, composition))
        {
            return Ok(Some((key, Some(held.revision), held.record)));
        }
    }
    Ok(None)
}

/// Returns what `question` still asks, `None` when the row of its patient is not known.
async fn open_of(
    queue: &Queue,
    facade: &Facade,
    question: &Question,
) -> Result<Option<Vec<Open>>, Refused> {
    let Some(composition) = &question.composition else {
        return Ok(None);
    };
    if let Some(words) = words_in(&question.record_key) {
        let mut compositions = question.asked.clone();
        if compositions.is_empty() {
            compositions.push(composition.clone());
        }
        return Ok(Some(vec![Open {
            words: words.to_owned(),
            compositions,
        }]));
    }
    let Some((_, _, row)) = row_of(queue, facade, composition).await? else {
        return Ok(None);
    };
    let words: BTreeSet<String> = row.allergies.iter().filter_map(Allergy::words).collect();
    let named = SettledWords::named(facade.store(), words).await;
    let named = named.map_err(|error| unread(&error))?;
    let doubted = row.allergies.iter().filter(|one| one.is_doubted(&named));
    Ok(Some(doubted.filter_map(open).collect()))
}

/// Returns the question about `one` allergy of a patient that stands.
fn open(one: &Allergy) -> Option<Open> {
    one.resource.as_ref()?;
    Some(Open {
        words: one.words()?,
        compositions: vec![one.version.as_deref()?.split("::").next()?.to_owned()],
    })
}

/// Returns what of `question` an answer about `composition` is for, also when a person
/// answered it before: who erred says the other.
async fn answered_for(
    queue: &Queue,
    facade: &Facade,
    question: &Question,
    composition: &str,
) -> Result<Open, Refused> {
    const NOT_ASKED: Refused = Refused::Problem(
        Kind::BadFailuresRequest,
        "the failure asks nothing about this composition",
    );
    if words_in(&question.record_key).is_some() {
        let open = open_of(queue, facade, question).await?.unwrap_or_default();
        let mut open = open.into_iter();
        return open
            .find(|open| open.compositions.iter().any(|one| one == composition))
            .ok_or(NOT_ASKED);
    }
    let patient = question.composition.as_deref().ok_or(NOT_ASKED)?;
    let row = row_of(queue, facade, patient).await?.ok_or(NOT_ASKED)?;
    let mut unknown = row.2.allergies.iter().filter(|one| !one.is_known);
    unknown
        .find(|one| is_in(one, composition))
        .and_then(open)
        .ok_or(NOT_ASKED)
}

/// Returns the latest version of `composition` as `client` reads it, `None` when it stands
/// in no record any more.
async fn standing(
    client: &CdrClient,
    queue: &Queue,
    composition: &str,
) -> Result<Option<Composition>, Refused> {
    let container = HierObjectId::new(composition).map_err(|_unreadable| {
        Refused::Problem(
            Kind::FailuresUnavailable,
            "the failure names no composition",
        )
    })?;
    let ehrs = holding(queue.pool(), composition).await;
    let ehrs: Vec<EhrId> = ehrs.map_err(|error| unread(&error))?;
    for ehr in &ehrs {
        let held = client.composition_version(ehr, &container, None).await;
        if let Held::Extant(held) = held.map_err(|error| unanswered(&error))? {
            return Ok(Some(held.composition));
        }
    }
    Ok(None)
}

/// Returns the refusal of a CDR that did not give the composition.
fn unanswered(error: &CdrError) -> Refused {
    const REFUSED: [StatusCode; 2] = [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN];
    if (error.upstream_status()).is_some_and(|status| REFUSED.contains(&status)) {
        return MAY_NOT_READ;
    }
    tracing::warn!(
        kind = error.kind(),
        "the CDR did not give the words of an allergy"
    );
    Refused::Blank(
        StatusCode::BAD_GATEWAY,
        "the CDR did not give the record of this patient; ask again",
    )
}

/// Returns the words and the code of the substance of the allergy in `composition`.
fn substance(composition: &Composition) -> Option<(Option<String>, Option<String>)> {
    let value = openehr_its::json::to_canonical_value(composition);
    let of_allergy = |one: &Value| {
        node(one, ALLERGY).and_then(|one| node(one, SUBSTANCE)?.get("value").cloned())
    };
    let named = of_allergy(&value)?;
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    let code = named.pointer("/defining_code/code_string");
    Some((text(named.get("value")), text(code)))
}

/// Returns the first object in `value` that is the archetype node `id`.
fn node<'v>(value: &'v Value, id: &str) -> Option<&'v Value> {
    match value {
        Value::Object(fields) => {
            if fields.get("archetype_node_id").and_then(Value::as_str) == Some(id) {
                return Some(value);
            }
            fields.values().find_map(|one| node(one, id))
        }
        Value::Array(items) => items.iter().find_map(|one| node(one, id)),
        _ => None,
    }
}

/// Remembers that a person said that the words of the allergy in `composition` say that
/// there is none.
async fn says_none(queue: &Queue, facade: &Facade, composition: &str) -> Result<(), Refused> {
    for _ in 0..TRIES {
        // The row goes with the record of its patient, and then nothing is asked again.
        let Some((key, after, mut row)) = row_of(queue, facade, composition).await? else {
            return Ok(());
        };
        for one in &mut row.allergies {
            if is_in(one, composition) {
                one.answered = Some(Settled::NoAllergy);
            }
        }
        let written = placed::write(facade.store(), &key, &row, after).await;
        if written.map_err(|error| unread(&error))? {
            return Ok(());
        }
    }
    Err(Refused::Problem(
        Kind::FailuresUnavailable,
        "a message about this patient was being stored meanwhile; ask again",
    ))
}

/// Settles `words` for their sender: whether they name an allergen.
async fn settle(facade: &Facade, words: &str, names_an_allergen: bool) -> Result<(), Refused> {
    let store = facade.store();
    let key = Key::of_name::<SettledWords>(store, words);
    let settled = SettledWords { names_an_allergen };
    for _ in 0..TRIES {
        let held = placed::read::<SettledWords>(store, &key).await;
        let held = held.map_err(|error| unread(&error))?;
        let is_said = held.as_ref().map(|held| held.record.names_an_allergen);
        if is_said.unwrap_or_default() == names_an_allergen {
            return Ok(());
        }
        let after = held.map(|held| held.revision);
        let written = placed::write(store, &key, &settled, after).await;
        if written.map_err(|error| unread(&error))? {
            return Ok(());
        }
    }
    Err(Refused::Problem(
        Kind::FailuresUnavailable,
        "somebody else answered for these words meanwhile; ask again",
    ))
}

/// Records `said` of what is `open` in the `question`, and closes each entry that asks
/// nothing any more. Answers whether `question` is one of those.
async fn close(
    queue: &Queue,
    facade: &Facade,
    (question, open): (&Question, &Open),
    said: Said<'_>,
) -> Result<bool, Refused> {
    let failed = |error: sqlx::Error| unavailable(&error);
    let of_words = in_words_key(&open.words);
    let is_left = if question.record_key == of_words {
        false
    } else {
        let left = open_of(queue, facade, question).await?;
        left.is_some_and(|left| !left.is_empty())
    };
    let own = queue.answered(&question.record_key, said, !is_left).await;
    own.map_err(failed)?;
    if question.record_key != of_words {
        let mut is_over = said.says == Says::NamesAnAllergen;
        for composition in &open.compositions {
            let asks = queue.asks_no_more(&of_words, composition).await;
            is_over |= asks.map_err(failed)?;
        }
        if is_over {
            let other = queue.answered(&of_words, said, true).await;
            other.map_err(failed)?;
        }
    }
    let mut over = Vec::new();
    for (record_key, composition) in queue.beside().await.map_err(failed)? {
        let other = Question {
            record_key,
            composition: Some(composition),
            asked: Vec::new(),
        };
        let left = open_of(queue, facade, &other).await?;
        if left.is_some_and(|left| left.is_empty()) {
            over.push(other.record_key);
        }
    }
    let resolved = queue.resolve(Lane::Hl7v2, &over, "a person answered for the same words");
    resolved.await.map_err(failed)?;
    Ok(!is_left)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{ALLERGY, SUBSTANCE, is_in, node};
    use crate::identity::allergy::Allergy;
    use crate::identity::placed::Digest;

    #[test]
    fn the_substance_of_the_allergy_is_read_and_no_other_node() {
        let composition = json!({
            "context": {"other_context": {"items": [
                {"archetype_node_id": "at0002", "value": {"value": "of the context"}}
            ]}},
            "content": [{"archetype_node_id": ALLERGY, "data": {"items": [
                {"archetype_node_id": "at0006", "value": {"value": "a comment"}},
                {"archetype_node_id": "at0002", "value": {"value": "Synthetic words"}}
            ]}}]
        });
        let found = node(&composition, ALLERGY).and_then(|one| node(one, SUBSTANCE));
        let words = found.and_then(|one| one.pointer("/value/value")?.as_str());
        assert_eq!(Some("Synthetic words"), words);
    }

    #[test]
    fn an_allergy_is_found_by_its_whole_composition_id() {
        let mut one = Allergy {
            resource: Some(String::from("a-1")),
            version: Some(String::from("c-12::cdr::2")),
            sender: Digest::of(b"sender"),
            number: None,
            allergen: None,
            content: Digest::of(b"content"),
            shared: [None, None, None, None],
            at: None,
            listed: true,
            by_change: false,
            is_known: false,
            answered: None,
        };
        assert!(is_in(&one, "c-12") && !is_in(&one, "c-1"));
        one.resource = None;
        assert!(!is_in(&one, "c-12"), "its sender deleted it");
    }
}
