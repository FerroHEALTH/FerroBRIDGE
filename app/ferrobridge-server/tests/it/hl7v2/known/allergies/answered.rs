// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person says of an allergy that came in words whether it names an allergen or says that
//! there is none (#3680). The answer holds for that patient. The cases run over the
//! reference CDR, and every message is invented. No specification governs the queue: our own
//! design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::{Asked, EntryKind, Failure, FailureSummary, State};
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_testkit::containers::Postgres;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use serde_json::{Value, json};

use super::super::record::{OTHER, Record, listed};
use super::super::{PATIENT, lane};
use super::{PENICILLIN, SET, adt, held};
use crate::hl7v2::correction_record::disputed::Desk;

/// The entry on the words of the sender.
const WORDS: &str = "allergy-stored-in-words";

/// The entry on the allergies in words of one patient.
const BESIDE: &str = "allergy-in-words-beside-another";

/// Words with a reaction, whatever they say.
const NONE: &str = "AL1|1|DA|NKDA^No Known Drug Allergies^L|SV|Rash";

/// A bridge over the reference CDR with a failures queue and its operator API.
struct Ward {
    /// The state store's database.
    _postgres: Postgres,
    /// The face.
    record: Record,
    /// The queue.
    queue: Arc<Queue>,
    /// The operator API.
    desk: Desk,
}

impl Ward {
    /// Starts one, `None` without the harness.
    async fn open() -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let queue = Arc::new(Queue::new(store.pool().clone()));
        let map = Arc::new(StateStore::open(&store).await?);
        let settings = (lane(), Some(Arc::clone(&queue)));
        let record = Record::shipping_all(&[SET], settings, map).await?;
        let desk = Desk::open(&queue).await;
        Ok(Some(Self {
            _postgres: postgres,
            record: record.ok_or("the harness is admitted")?,
            queue,
            desk,
        }))
    }

    /// Sends the `allergies` of `patient` at the `hour`, and returns what the sender is told.
    async fn sent(
        &self,
        hour: u8,
        patient: &str,
        allergies: &[&str],
    ) -> Result<String, Box<dyn Error>> {
        let control = format!("A-{hour}");
        let message = adt((&control, hour, patient), allergies);
        let (code, errors) = self.record.answered(&message).await?;
        assert_eq!("AA", code, "{control}: {errors:?}");
        Ok(errors.join("\n"))
    }

    /// Returns the entries with `reason_code`.
    async fn entries(&self, reason_code: &str) -> Result<Vec<FailureSummary>, Box<dyn Error>> {
        let mut all = listed(&self.queue).await?;
        all.retain(|one| one.reason_code == reason_code);
        Ok(all)
    }

    /// Returns the one entry with `reason_code` whole.
    async fn entry(&self, reason_code: &str) -> Result<Failure, Box<dyn Error>> {
        let all = self.entries(reason_code).await?;
        let [one] = all.as_slice() else {
            return Err(format!("one entry of {reason_code}: {all:?}").into());
        };
        Ok(self.queue.one(one.id).await?.ok_or("it is there")?)
    }

    /// Answers `says` about `composition` in the entry `id`.
    async fn answer(
        &self,
        id: u64,
        (composition, says): (&str, &str),
    ) -> Result<(StatusCode, Value), Box<dyn Error>> {
        let body =
            json!({"composition": composition, "says": says, "reason": "read in the record"});
        let path = format!("/operator/failures/{id}/answer");
        self.desk.post(&self.record.facade, &path, &body).await
    }

    /// Deletes the first version of what is `asked` from the record, as a person does.
    async fn delete(&self, asked: &Asked) -> Result<(), Box<dyn Error>> {
        let stands = held(&self.record).await?;
        let version = stands
            .iter()
            .find(|(at, _)| at.starts_with(&asked.composition));
        let version = ObjectVersionId::new(&version.ok_or("it stands")?.0)?;
        let ehr = EhrId::new(asked.ehr.as_deref().ok_or("the bridge knows the EHR")?)?;
        let client = self.record.facade.client();
        client.delete_composition(&ehr, &version).await?;
        Ok(())
    }
}

/// Returns the one composition `entry` asks about.
fn only(entry: &Failure) -> Result<&Asked, Box<dyn Error>> {
    match entry.asks.as_slice() {
        [one] => Ok(one),
        asks => Err(format!("one composition: {asks:?}").into()),
    }
}

#[tokio::test]
async fn nothing_but_the_two_answers_closes_the_entry() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    ward.sent(10, PATIENT, &[NONE]).await?;
    let entry = ward.entry(WORDS).await?;
    let asked = only(&entry)?;
    let id = entry.summary.id;
    let facade = &ward.record.facade;
    assert_eq!(json!("needs-decision"), ward.desk.dismiss(facade).await?);
    for says in ["dismissed", "NKDA", ""] {
        let (status, body) = ward.answer(id, (&asked.composition, says)).await?;
        assert!(status.is_client_error(), "{says}: {status} {body}");
    }
    let elsewhere = "3f2a8c1e-0000-4000-8000-000000000001";
    let (status, body) = ward.answer(id, (elsewhere, "names-an-allergen")).await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    let (status, _) = ward
        .answer(id + 1, (&asked.composition, "names-an-allergen"))
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, status);

    let after = ward.entry(WORDS).await?;
    assert_eq!(State::NeedsDecision, after.summary.state);
    assert_eq!(entry.history, after.history, "nothing is recorded");
    assert_eq!(entry.asks, after.asks);
    Ok(())
}

#[tokio::test]
async fn there_is_none_once_the_allergy_is_gone_from_the_record() -> Result<(), Box<dyn Error>> {
    const NO_ALLERGY: &str = "says-there-is-none";
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    ward.sent(10, PATIENT, &[NONE]).await?;
    let entry = ward.entry(WORDS).await?;
    let (id, asked) = (entry.summary.id, only(&entry)?.clone());
    let (status, body) = ward.answer(id, (&asked.composition, NO_ALLERGY)).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    let detail = body["detail"].as_str().ok_or("a detail")?;
    assert!(
        detail.contains("delete it there by hand first") && detail.contains(&asked.composition),
        "{detail}"
    );
    assert_eq!(entry.history, ward.entry(WORDS).await?.history);

    ward.delete(&asked).await?;
    let (status, body) = ward.answer(id, (&asked.composition, NO_ALLERGY)).await?;
    assert_eq!((StatusCode::OK, json!({"is_closed": true})), (status, body));
    let closed = ward.entry(WORDS).await?;
    assert_eq!(State::Resolved, closed.summary.state);
    let step = closed.history.last().ok_or("a step")?;
    assert_eq!(EntryKind::SaysThereIsNone, step.kind);
    assert!(step.by.is_some() && !step.at.is_empty());

    // The same patient is not asked about again, and gets no allergy.
    ward.sent(11, PATIENT, &[NONE]).await?;
    assert_eq!(0, held(&ward.record).await?.len());
    let open = listed(&ward.queue).await?;
    assert!(
        open.iter().all(|one| one.state == State::Resolved),
        "{open:?}"
    );
    // The next one is, alone.
    let told = ward.sent(12, OTHER, &[NONE]).await?;
    assert!(told.contains("look whether it names an allergen"), "{told}");
    let again = ward.entry(WORDS).await?;
    assert_eq!(State::NeedsDecision, again.summary.state);
    let next = only(&again)?;
    assert!(!next.is_answered && next.composition != asked.composition);
    Ok(())
}

#[tokio::test]
async fn an_answer_for_one_patient_stores_nothing_more_for_another() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    let local = "AL1|1|DA|LOC-1^Synthetic one^L|SV|Rash";
    ward.sent(10, PATIENT, &[local]).await?;
    let entry = ward.entry(WORDS).await?;
    let asked = only(&entry)?;
    let answer = (asked.composition.as_str(), "names-an-allergen");
    let (status, body) = ward.answer(entry.summary.id, answer).await?;
    assert_eq!((StatusCode::OK, json!({"is_closed": true})), (status, body));
    let closed = ward.entry(WORDS).await?;
    assert_eq!(State::Dismissed, closed.summary.state);

    // The same words without a severity or a reaction are stored for nobody.
    let bare = "AL1|1|DA|LOC-1^Synthetic one^L";
    let told = ward.sent(11, OTHER, &[bare]).await?;
    assert!(told.contains("this allergy is not stored"), "{told}");
    assert_eq!(1, held(&ward.record).await?.len());
    // The sender is told of another patient, and not of this one any more.
    let told = ward.sent(12, OTHER, &[local]).await?;
    assert!(told.contains("look whether it names an allergen"), "{told}");
    let hives = local.replace("Rash", "Hives");
    let told = ward.sent(13, PATIENT, &[&hives]).await?;
    assert_eq!("", told);
    assert_eq!(2, held(&ward.record).await?.len());
    assert_eq!(State::Dismissed, ward.entry(WORDS).await?.summary.state);

    // Beside another allergy the patient with an answer is asked nothing, and the other is.
    let real = PENICILLIN.replace("AL1|1", "AL1|2");
    ward.sent(14, PATIENT, &[&hives, &real]).await?;
    assert_eq!(0, ward.entries(BESIDE).await?.len());
    ward.sent(15, OTHER, &[local, &real]).await?;
    assert_eq!(1, ward.entries(BESIDE).await?.len());
    Ok(())
}

#[tokio::test]
async fn the_entry_of_one_patient_closes_with_its_last_answer() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    let local = "AL1|2|DA|LOC-1^Synthetic one^L|SV|Hives";
    ward.sent(10, PATIENT, &[NONE, local]).await?;
    let entry = ward.entry(BESIDE).await?;
    let id = entry.summary.id;
    let [first, second] = entry.asks.as_slice() else {
        return Err(format!("two compositions: {:?}", entry.asks).into());
    };
    for (asked, is_closed) in [(first, false), (second, true)] {
        let answer = (asked.composition.as_str(), "names-an-allergen");
        let (status, body) = ward.answer(id, answer).await?;
        let expected = json!({"is_closed": is_closed});
        assert_eq!((StatusCode::OK, expected), (status, body));
    }
    assert_eq!(State::Resolved, ward.entry(BESIDE).await?.summary.state);

    // Who erred gives the other answer in the closed entry.
    ward.delete(first).await?;
    let answer = (first.composition.as_str(), "says-there-is-none");
    let (status, body) = ward.answer(id, answer).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    ward.sent(11, PATIENT, &[NONE, local]).await?;
    assert_eq!(1, held(&ward.record).await?.len(), "it is not stored again");
    Ok(())
}
