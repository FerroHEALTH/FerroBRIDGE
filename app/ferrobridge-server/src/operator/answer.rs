// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `POST /operator/failures/{id}/answer`: what a person says of an allergy whose allergen
//! came in words, which they read in the application that shows the record.
//!
//! No word of an allergy is read or answered here. An answer that there is no allergy is
//! taken once the allergy is gone from the record. No specification governs the operator
//! surface: our own design.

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
use crate::facade::Facade;
use crate::failures::queue::Queue;
use crate::failures::words::Said;
use crate::identity::allergy::{Allergies, Allergy, Settled};
use crate::identity::placed::{self, Key};
use crate::identity::state::erased::holding;
use crate::identity::store::StoreError;
use crate::problem::Kind;

/// How often a row another writer changed meanwhile is written again.
const TRIES: usize = 4;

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
    let question = match id.parse::<u64>() {
        Ok(id) => (queue.question(id).await).map_err(|error| unavailable(&error))?,
        Err(_) => None,
    };
    let question = question.ok_or(Refused::Problem(
        Kind::NotFound,
        "no failure with this number asks about an allergy in words",
    ))?;
    if !question.is_about(&answer.composition) {
        return Err(Refused::Problem(
            Kind::BadFailuresRequest,
            "the failure asks nothing about this composition",
        ));
    }
    let covered = question.covered(answer.says, &answer.composition);
    let settled = match answer.says {
        Says::NamesAnAllergen => Settled::Allergen,
        Says::SaysThereIsNone => {
            gone(&queue, &facade, &covered).await?;
            Settled::NoAllergy
        }
    };
    for composition in &covered {
        remember(&queue, &facade, composition, settled).await?;
    }
    let said = Said {
        says: answer.says,
        by: subject_of(&access),
        reason: &reason,
    };
    let is_closed = queue.answered(&question, &covered, said).await;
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
    Ok(axum::Json(Answered { is_closed }).into_response())
}

/// Checks that each of `compositions` is gone from the record.
///
/// # Errors
/// Returns the refusal that names those that stand and what to do first, and the refusal of
/// a store or a CDR that did not answer.
async fn gone(queue: &Queue, facade: &Facade, compositions: &[String]) -> Result<(), Refused> {
    let mut standing = Vec::new();
    for composition in compositions {
        if stands(queue, facade, composition).await? {
            standing.push(composition.as_str());
        }
    }
    if standing.is_empty() {
        return Ok(());
    }
    Err(Refused::Detailed(
        Kind::StillInRecord,
        format!(
            "the allergy still stands in the record: delete it there by hand first, in each of these compositions, and then answer again: {}",
            standing.join(", ")
        ),
    ))
}

/// Whether `composition` stands in a record the bridge knows it in.
async fn stands(queue: &Queue, facade: &Facade, composition: &str) -> Result<bool, Refused> {
    let container = HierObjectId::new(composition).map_err(|_unreadable| {
        Refused::Problem(
            Kind::FailuresUnavailable,
            "the failure names no composition",
        )
    })?;
    let ehrs = holding(queue.pool(), composition).await;
    for ehr in ehrs.map_err(|error| unread(&error))? {
        let held = facade.client().composition_version(&ehr, &container, None);
        let held = held.await.map_err(|error| {
            tracing::warn!(
                kind = error.kind(),
                "the CDR did not say whether an allergy still stands"
            );
            Refused::Blank(
                StatusCode::BAD_GATEWAY,
                "the CDR did not say whether the allergy still stands in the record, so nothing is recorded; answer again",
            )
        })?;
        if matches!(held, Held::Extant(_)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Returns the refusal of a store that could not be read or written.
fn unread(error: &StoreError) -> Refused {
    tracing::warn!(error = %ferrohealth_server::run::chain(error), "an answer about an allergy in words could not be read or written");
    Refused::Problem(
        Kind::FailuresUnavailable,
        "the state store could not be read or written; answer again",
    )
}

/// Whether the bridge stored `one` in `composition`.
fn is_in(one: &Allergy, composition: &str) -> bool {
    let version = one.version.as_deref();
    one.resource.is_some() && version.and_then(|one| one.split("::").next()) == Some(composition)
}

/// Remembers what a person said of the allergy in `composition`, for its patient alone.
///
/// The row goes with the record of its patient, and then nothing is left to remember.
async fn remember(
    queue: &Queue,
    facade: &Facade,
    composition: &str,
    settled: Settled,
) -> Result<(), Refused> {
    let ehrs = holding(queue.pool(), composition).await;
    for ehr in ehrs.map_err(|error| unread(&error))? {
        let key = Key::of_ehr::<Allergies>(facade.store(), &ehr);
        let mut is_kept = false;
        for _ in 0..TRIES {
            let held = placed::read::<Allergies>(facade.store(), &key).await;
            let Some(held) = held.map_err(|error| unread(&error))? else {
                is_kept = true;
                break;
            };
            let mut row = held.record.clone();
            for one in &mut row.allergies {
                if is_in(one, composition) {
                    one.answered = Some(settled);
                }
            }
            if row == held.record {
                is_kept = true;
                break;
            }
            let written = placed::write(facade.store(), &key, &row, Some(held.revision)).await;
            if written.map_err(|error| unread(&error))? {
                is_kept = true;
                break;
            }
        }
        if !is_kept {
            return Err(Refused::Problem(
                Kind::FailuresUnavailable,
                "a message about this patient was being stored meanwhile; answer again",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_in;
    use crate::identity::allergy::Allergy;
    use crate::identity::placed::Digest;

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
