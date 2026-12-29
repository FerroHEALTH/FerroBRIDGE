// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `POST /operator/failures/{id}/answer`: what a person says of an allergy whose allergen
//! came in words, which they read in the application that shows the record.
//!
//! No word of an allergy is read or answered here, and an answer is about one allergy of one
//! patient. That there is no allergy is taken once that one is gone from the record. No
//! specification governs the operator surface: our own design.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use ferrobridge_operator_api::failures::{Answer, Answered, Says};
use ferrohealth_smart::resource::Access;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::failures::unavailable;
use super::guard::audited;
use super::lane::{Lane, Optional as _};
use super::refused::Refused;
use super::save::{reasoned, subject_of};
use crate::cdr::held::Held;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::failures::queue::Queue;
use crate::failures::words::{Question, Said, is_on_words};
use crate::identity::allergy::Allergies;
use crate::identity::placed::{self, Key};
use crate::identity::store::StoreError;
use crate::problem::Kind;

/// How often a row another writer changed meanwhile is written again.
const TRIES: usize = 4;

/// The refusal of an answer about a composition the failure does not ask about.
const NOT_ASKED: Refused = Refused::Problem(
    Kind::BadFailuresRequest,
    "the failure asks nothing about this composition, or its sender changed or deleted the allergy meanwhile",
);

/// The refusal of an answer while nobody knows whether the allergy stands.
const NOT_SAID: Refused = Refused::Blank(
    StatusCode::BAD_GATEWAY,
    "the CDR did not say whether the allergy still stands in the record, so nothing is recorded; answer again",
);

/// `POST /operator/failures/{id}/answer`: records what a person says of the words of one
/// composition the failure asks about.
pub(super) async fn answer(
    Lane(queue): Lane<Queue>,
    State(facade): State<Option<Arc<Facade>>>,
    Path(id): Path<String>,
    access: Access,
    axum::Json(answer): axum::Json<Answer>,
) -> Result<Response, Refused> {
    let facade = facade.ok_or(Facade::OFF)?;
    let reason = reasoned(&answer.reason).ok_or(Refused::Problem(
        Kind::ReasonRequired,
        "an answer names its reason in one short line",
    ))?;
    let ids: Vec<u64> = id.parse().into_iter().collect();
    let targets = queue.targets(&ids).await;
    let targets = targets.map_err(|error| unavailable(&error))?;
    let entry = targets.iter().find(|one| is_on_words(&one.record_key));
    let entry = entry.ok_or(Refused::Problem(
        Kind::NotFound,
        "no failure with this number asks about an allergy in words",
    ))?;
    let question = queue.question(&entry.record_key, &answer.composition).await;
    let question = question
        .map_err(|error| unavailable(&error))?
        .ok_or(NOT_ASKED)?;
    let ehr = EhrId::new(&question.ehr).map_err(|_unreadable| NOT_ASKED)?;
    let is_in_record = is_in_record(&facade, &ehr, &question.composition).await?;
    if is_in_record && answer.says == Says::SaysThereIsNone {
        return Err(Refused::Detailed(
            Kind::StillInRecord,
            format!(
                "the allergy still stands in the record: delete this one composition there by hand first, and no other, and then answer again: {}",
                question.composition
            ),
        ));
    }
    remember(&facade, &ehr, (&question, answer.says)).await?;
    let said = Said {
        says: answer.says,
        is_in_record,
        by: subject_of(&access),
        reason: &reason,
    };
    let is_closed = queue.answered(&question, said).await;
    let is_closed = is_closed.map_err(|error| unavailable(&error))?;
    audited!(
        said.by,
        match answer.says {
            Says::NamesAnAllergen => "failures-names-an-allergen",
            Says::SaysThereIsNone => "failures-says-there-is-none",
        },
        StatusCode::OK,
        reason = reason.as_str(),
        failure = id.as_str(),
    )
    .await;
    let answered = Answered {
        is_closed,
        is_in_record,
    };
    Ok(axum::Json(answered).into_response())
}

/// Whether `composition` stands in the record `ehr`.
///
/// # Errors
/// Returns the refusal of a CDR that did not say, also by an answer that it knows no such
/// composition: the bridge stored it, so the deletion of one is what says that it is gone.
async fn is_in_record(facade: &Facade, ehr: &EhrId, composition: &str) -> Result<bool, Refused> {
    let container = HierObjectId::new(composition).map_err(|_unreadable| NOT_ASKED)?;
    let held = facade.client().composition_version(ehr, &container, None);
    match held.await {
        Ok(Held::Extant(_)) => Ok(true),
        Ok(Held::Deleted) => Ok(false),
        Ok(Held::Unknown(_)) => Err(NOT_SAID),
        Err(error) => {
            tracing::warn!(
                kind = error.kind(),
                "the CDR did not say whether an allergy still stands"
            );
            Err(NOT_SAID)
        }
    }
}

/// Returns the refusal of a store that could not be read or written.
fn unread(error: &StoreError) -> Refused {
    tracing::warn!(error = %ferrohealth_server::run::chain(error), "an answer about an allergy in words could not be read or written");
    Refused::Problem(
        Kind::FailuresUnavailable,
        "the state store could not be read or written; answer again",
    )
}

/// Remembers in the row of the patient, whose record is `ehr`, what a person said of the
/// allergy of the question, while its sender says the same words.
async fn remember(
    facade: &Facade,
    ehr: &EhrId,
    (question, says): (&Question, Says),
) -> Result<(), Refused> {
    let key = Key::of_ehr::<Allergies>(facade.store(), ehr);
    for _ in 0..TRIES {
        let held = placed::read::<Allergies>(facade.store(), &key).await;
        let held = held.map_err(|error| unread(&error))?.ok_or(NOT_ASKED)?;
        let mut row = held.record;
        let one = row.allergies.iter_mut().find(|one| {
            let allergen = one.allergen.as_ref().map(ToString::to_string);
            one.resource.as_ref() == Some(&question.resource)
                && allergen.as_ref() == Some(&question.allergen)
        });
        one.ok_or(NOT_ASKED)?.answered = Some(says);
        let written = placed::write(facade.store(), &key, &row, Some(held.revision)).await;
        if written.map_err(|error| unread(&error))? {
            return Ok(());
        }
    }
    Err(Refused::Problem(
        Kind::FailuresUnavailable,
        "a message about this patient was being stored meanwhile; answer again",
    ))
}
