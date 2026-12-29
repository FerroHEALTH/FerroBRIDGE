// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person says of an allergy that came in words whether it names an allergen or says that
//! there is none (#3680). The answer is about one allergy of one patient. The cases run over the
//! reference CDR, and every message is invented. No specification governs the queue: our own
//! design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::{Asked, EntryKind, Failure, FailureSummary, Says, State};
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_testkit::containers::Postgres;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use serde_json::{Value, json};

use super::super::record::{OTHER, Record, listed};
use super::super::{PATIENT, lane};
use super::{NUMBERED, PENICILLIN, SET, adt, held};
use crate::hl7v2::correction_record::disputed::Desk;

/// The entry on the words of the sender.
const WORDS: &str = "allergy-stored-in-words";

/// The entry on the allergies in words of one patient.
const BESIDE: &str = "allergy-in-words-beside-another";

/// The answer that the words name an allergen.
const ALLERGEN: &str = "names-an-allergen";

/// The answer that they say that there is no allergy.
const NO_ALLERGY: &str = "says-there-is-none";

/// A third patient.
const THIRD: &str = "synthetic-subject-0003";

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
        let ehr = EhrId::new(&asked.ehr)?;
        let client = self.record.facade.client();
        client.delete_composition(&ehr, &version).await?;
        Ok(())
    }
}

/// The answer of the operator API to one that is taken.
fn taken(is_closed: bool, is_in_record: bool) -> (StatusCode, Value) {
    let body = json!({"is_closed": is_closed, "is_in_record": is_in_record});
    (StatusCode::OK, body)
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
    assert_eq!((&None, 1), (&entry.composition, entry.waiting));
    let asked = only(&entry)?;
    let id = entry.summary.id;
    let facade = &ward.record.facade;
    assert_eq!(json!("needs-decision"), ward.desk.dismiss(facade).await?);
    for says in ["dismissed", "NKDA", ""] {
        let (status, body) = ward.answer(id, (&asked.composition, says)).await?;
        assert!(status.is_client_error(), "{says}: {status} {body}");
    }
    let elsewhere = "3f2a8c1e-0000-4000-8000-000000000001";
    let (status, body) = ward.answer(id, (elsewhere, ALLERGEN)).await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    let (status, _) = ward.answer(id + 1, (&asked.composition, ALLERGEN)).await?;
    assert_eq!(StatusCode::NOT_FOUND, status);

    let after = ward.entry(WORDS).await?;
    assert_eq!(State::NeedsDecision, after.summary.state);
    assert_eq!(entry.history, after.history, "nothing is recorded");
    assert_eq!(entry.asks, after.asks);
    Ok(())
}

#[tokio::test]
async fn there_is_none_once_the_allergy_is_gone_from_the_record() -> Result<(), Box<dyn Error>> {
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
        detail.contains("and no other") && detail.ends_with(&asked.composition),
        "{detail}"
    );
    assert_eq!(entry.history, ward.entry(WORDS).await?.history);

    ward.delete(&asked).await?;
    let (status, body) = ward.answer(id, (&asked.composition, NO_ALLERGY)).await?;
    assert_eq!(taken(true, false), (status, body));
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
    // The next one is, and the answer before stands beside the question.
    let told = ward.sent(12, OTHER, &[NONE]).await?;
    assert!(told.contains("look whether it names an allergen"), "{told}");
    let again = ward.entry(WORDS).await?;
    assert_eq!(State::NeedsDecision, again.summary.state);
    let [next, before] = again.asks.as_slice() else {
        return Err(format!("two compositions: {:?}", again.asks).into());
    };
    assert_eq!((None, 1), (next.says, again.waiting));
    assert_eq!(asked.composition, before.composition);
    assert_eq!(Some(Says::SaysThereIsNone), before.says);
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
    let answer = (asked.composition.as_str(), ALLERGEN);
    let (status, body) = ward.answer(entry.summary.id, answer).await?;
    assert_eq!(taken(true, true), (status, body));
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
    // Nobody is named who recorded the change (#3575), and two fields are no data.
    let expected = [
        (
            "ERR||EVN^1^5|",
            "nobody is named who recorded the allergies",
        ),
        (
            "ERR||AL1^1^2~AL1^1^4|",
            "these fields are not in the record as data",
        ),
    ];
    let warnings: Vec<&str> = told.lines().collect();
    assert_eq!(expected.len(), warnings.len(), "{told}");
    for (warning, (place, says)) in warnings.into_iter().zip(expected) {
        assert!(
            warning.starts_with(place) && warning.contains("|W|") && warning.contains(says),
            "{warning}"
        );
    }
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

/// NKDA and a local code of one patient. A person deletes the NKDA alone, and the other
/// allergy stays.
#[tokio::test]
async fn the_allergy_beside_the_words_need_not_go() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    let local = "AL1|2|DA|LOC-1^Synthetic one^L|SV|Hives";
    ward.sent(10, PATIENT, &[NONE, local]).await?;
    let entries = ward.entries(BESIDE).await?;
    let mut questions = Vec::new();
    for entry in &entries {
        let entry = ward.queue.one(entry.id).await?.ok_or("it is there")?;
        let asked = only(&entry)?.clone();
        assert_eq!(Some(&asked.composition), entry.composition.as_ref());
        questions.push((entry.summary.id, asked));
    }
    let words = held(&ward.record).await?;
    let words = words.iter().find(|(_, one)| one.contains("NKDA"));
    let words = &words.ok_or("the words stand")?.0;
    questions.sort_by_key(|(_, asked)| !words.starts_with(&asked.composition));
    let [(none, of_none), (other, of_other)] = questions.as_slice() else {
        return Err(format!("an entry for each: {questions:?}").into());
    };
    ward.delete(of_none).await?;
    let answered = ward.answer(*none, (&of_none.composition, NO_ALLERGY));
    assert_eq!(taken(true, false), answered.await?);
    let left = held(&ward.record).await?;
    assert!(left.len() == 1 && left[0].1.contains("LOC-1"), "{left:?}");
    let answered = ward.answer(*other, (&of_other.composition, ALLERGEN));
    assert_eq!(taken(true, true), answered.await?);
    let states: Vec<State> = (ward.entries(BESIDE).await?.iter())
        .map(|one| one.state)
        .collect();
    assert_eq!(vec![State::Resolved; 2], states);
    ward.sent(11, PATIENT, &[NONE, local]).await?;
    assert_eq!(1, held(&ward.record).await?.len(), "it is not stored again");
    // A list without the words asks nothing about what is gone.
    ward.sent(12, PATIENT, &[local]).await?;
    assert_eq!(0, ward.entries("allergy-left-out").await?.len());
    Ok(())
}

/// Somebody answers wrongly for the first of three patients, which closes the entry, and one
/// more patient comes. The other answer is about the first one, and the others are asked.
#[tokio::test]
async fn a_wrong_answer_is_put_right_and_the_others_are_asked_about() -> Result<(), Box<dyn Error>>
{
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    ward.sent(10, PATIENT, &[NONE]).await?;
    let first = only(&ward.entry(WORDS).await?)?.clone();
    ward.sent(11, OTHER, &[NONE]).await?;
    let entry = ward.entry(WORDS).await?;
    assert_eq!((2, 2), (entry.asks.len(), entry.waiting));
    let id = entry.summary.id;
    let wrong = ward.answer(id, (&first.composition, ALLERGEN)).await?;
    assert_eq!(taken(true, true), wrong);
    ward.sent(12, THIRD, &[NONE]).await?;
    let closed = ward.entry(WORDS).await?;
    assert_eq!(State::Dismissed, closed.summary.state);
    assert_eq!((3, 2), (closed.asks.len(), closed.waiting));

    let (status, body) = ward.answer(id, (&first.composition, NO_ALLERGY)).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    let detail = body["detail"].as_str().ok_or("a detail")?;
    assert!(detail.ends_with(&first.composition), "{detail}");
    ward.delete(&first).await?;
    let right = ward.answer(id, (&first.composition, NO_ALLERGY)).await?;
    assert_eq!(taken(false, false), right);
    let open = ward.entry(WORDS).await?;
    assert_eq!(
        (State::NeedsDecision, 2),
        (open.summary.state, open.waiting)
    );
    let waiting: Vec<Asked> = open.asks.into_iter().take(2).collect();
    for (asked, is_closed) in waiting.iter().zip([false, true]) {
        ward.delete(asked).await?;
        let answered = ward.answer(id, (&asked.composition, NO_ALLERGY)).await?;
        assert_eq!(taken(is_closed, false), answered);
    }
    assert_eq!(0, held(&ward.record).await?.len());
    Ok(())
}

/// A person deleted a real allergen and answered that there is none. The other answer says
/// that it is no longer there.
#[tokio::test]
async fn an_allergen_that_is_gone_is_said_to_be_gone() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    ward.sent(10, PATIENT, &[NONE]).await?;
    ward.sent(11, OTHER, &[NONE]).await?;
    let entry = ward.entry(WORDS).await?;
    let (id, asked) = (entry.summary.id, entry.asks[0].clone());
    ward.delete(&asked).await?;
    for says in [NO_ALLERGY, ALLERGEN] {
        let answered = ward.answer(id, (&asked.composition, says)).await?;
        assert_eq!(taken(false, false), answered, "{says}");
    }
    let after = ward.entry(WORDS).await?;
    assert_eq!(
        (State::NeedsDecision, 1),
        (after.summary.state, after.waiting)
    );
    Ok(())
}

/// The number (IAM-7) of words that a person said to be none comes back with an allergen.
#[tokio::test]
async fn an_allergen_under_the_number_of_answered_words_is_stored() -> Result<(), Box<dyn Error>> {
    for action in ["A", "U", "X"] {
        let Some(ward) = Ward::open().await? else {
            return Ok(());
        };
        let none = "IAM|1|DA|NKDA^No Known Drug Allergies^L|SV|Rash|A|77^NORTH";
        ward.sent(10, PATIENT, &[none]).await?;
        let entry = ward.entry(WORDS).await?;
        let asked = only(&entry)?;
        ward.delete(asked).await?;
        let answer = (asked.composition.as_str(), NO_ALLERGY);
        let answered = ward.answer(entry.summary.id, answer).await?;
        assert_eq!(taken(true, false), answered);
        let real = NUMBERED.replace("|A|77", &format!("|{action}|77"));
        for hour in [11, 12] {
            ward.sent(hour, PATIENT, &[&real]).await?;
            let stands = held(&ward.record).await?;
            let [(_, one)] = stands.as_slice() else {
                return Err(format!("{action} at {hour}: {} allergies", stands.len()).into());
            };
            assert!(one.contains("7980"), "{action}: {one}");
        }
    }
    Ok(())
}

/// The same words with another reaction after the answer: nothing is stored, and a person is
/// told.
#[tokio::test]
async fn answered_words_that_say_more_are_told_to_a_person() -> Result<(), Box<dyn Error>> {
    const CHANGED: &str = "allergy-changed-in-record";
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    ward.sent(10, PATIENT, &[NONE]).await?;
    let entry = ward.entry(WORDS).await?;
    let asked = only(&entry)?;
    ward.delete(asked).await?;
    let answer = (asked.composition.as_str(), NO_ALLERGY);
    ward.answer(entry.summary.id, answer).await?;
    ward.sent(11, PATIENT, &[NONE]).await?;
    assert_eq!(0, ward.entries(CHANGED).await?.len());
    let more = NONE.replace("Rash", "Anaphylaxis");
    ward.sent(12, PATIENT, &[&more]).await?;
    assert_eq!(1, ward.entries(CHANGED).await?.len());
    assert_eq!(0, held(&ward.record).await?.len());
    Ok(())
}

/// The sender puts an allergen in the place of the words before a person reads them. What
/// that person reads then answers nothing about the words.
#[tokio::test]
async fn words_their_sender_replaced_are_no_question_any_more() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    let none = "IAM|1|DA|NKDA^No Known Drug Allergies^L|SV|Rash|A|77^NORTH";
    ward.sent(10, PATIENT, &[none]).await?;
    ward.sent(11, OTHER, &[none]).await?;
    let entry = ward.entry(WORDS).await?;
    let [_, first] = entry.asks.as_slice() else {
        return Err(format!("two compositions: {:?}", entry.asks).into());
    };
    let real = NUMBERED.replace("|A|77", "|U|77");
    ward.sent(12, PATIENT, &[&real]).await?;
    let id = entry.summary.id;
    let (status, body) = ward.answer(id, (&first.composition, ALLERGEN)).await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    let after = ward.entry(WORDS).await?;
    assert_eq!(
        (State::NeedsDecision, 1),
        (after.summary.state, after.waiting)
    );
    // Once the last one has other words too, the entry asks nothing and closes.
    ward.sent(13, OTHER, &[&real]).await?;
    let closed = ward.entry(WORDS).await?;
    assert_eq!(
        (State::Resolved, 0),
        (closed.summary.state, closed.asks.len())
    );
    ward.sent(14, THIRD, &[none]).await?;
    assert_eq!(State::NeedsDecision, ward.entry(WORDS).await?.summary.state);
    Ok(())
}

/// Words under the number 77 that a person deleted and said to be none, of a patient whose
/// penicillin came in a list without a number. Returns where the penicillin stands.
async fn none_beside_penicillin(ward: &Ward) -> Result<Asked, Box<dyn Error>> {
    let none = "IAM|1|DA|NKDA^No Known Drug Allergies^L|SV|Rash|A|77^NORTH";
    ward.sent(10, PATIENT, &[none]).await?;
    ward.sent(11, PATIENT, &[PENICILLIN]).await?;
    let entry = ward.entry(WORDS).await?;
    let asked = only(&entry)?;
    ward.delete(asked).await?;
    let answer = (asked.composition.as_str(), NO_ALLERGY);
    let answered = ward.answer(entry.summary.id, answer).await?;
    assert_eq!(taken(true, false), answered, "the words were none");
    let stands = held(&ward.record).await?;
    let [(version, _)] = stands.as_slice() else {
        return Err(format!("the penicillin alone: {} allergies", stands.len()).into());
    };
    let composition = version.split("::").next().unwrap_or_default().to_owned();
    Ok(Asked {
        composition,
        ..asked.clone()
    })
}

/// The number of words that were none comes back with an allergen the patient has already:
/// it is that one, and not a second one.
#[tokio::test]
async fn an_allergen_that_stands_already_takes_the_number() -> Result<(), Box<dyn Error>> {
    for action in ["A", "U"] {
        let Some(ward) = Ward::open().await? else {
            return Ok(());
        };
        let penicillin = none_beside_penicillin(&ward).await?;
        let real = NUMBERED.replace("|A|77", &format!("|{action}|77"));
        for hour in [12, 13] {
            ward.sent(hour, PATIENT, &[&real]).await?;
            let stands = held(&ward.record).await?;
            let [(version, _)] = stands.as_slice() else {
                return Err(format!("{action} at {hour}: {} allergies", stands.len()).into());
            };
            let next = version.starts_with(&penicillin.composition) && version.ends_with("::2");
            assert!(next, "{action} at {hour}: {version}");
        }
        // The number is that of the penicillin now, so a change under it is one of that.
        let none = "IAM|1|DA|NKDA^No Known Drug Allergies^L|SV|Rash|U|77^NORTH";
        ward.sent(14, PATIENT, &[none]).await?;
        let stands = held(&ward.record).await?;
        let is_changed = |(version, _): &(String, String)| version.ends_with("::3");
        assert!(stands.len() == 1 && is_changed(&stands[0]), "{action}");
        let asked = ward.entry(WORDS).await?;
        assert_eq!(
            (State::NeedsDecision, 1),
            (asked.summary.state, asked.waiting)
        );
    }
    Ok(())
}

/// The same after a person deleted that allergen by hand: it does not come back, and a person
/// is told.
#[tokio::test]
async fn an_allergen_a_person_deleted_does_not_come_back_by_a_number() -> Result<(), Box<dyn Error>>
{
    for action in ["A", "U"] {
        let Some(ward) = Ward::open().await? else {
            return Ok(());
        };
        let penicillin = none_beside_penicillin(&ward).await?;
        ward.delete(&penicillin).await?;
        let real = NUMBERED.replace("|A|77", &format!("|{action}|77"));
        let told = ward.sent(12, PATIENT, &[&real]).await?;
        assert!(told.contains("changed or removed"), "{action}: {told}");
        assert_eq!(0, held(&ward.record).await?.len(), "{action}");
        let changed = ward.entries("allergy-changed-in-record").await?;
        assert_eq!(1, changed.len(), "{action}");
    }
    Ok(())
}

/// A message older than the words under a number brings nothing back.
#[tokio::test]
async fn an_older_message_under_the_number_stores_nothing() -> Result<(), Box<dyn Error>> {
    for action in ["A", "U"] {
        let Some(ward) = Ward::open().await? else {
            return Ok(());
        };
        let penicillin = none_beside_penicillin(&ward).await?;
        ward.delete(&penicillin).await?;
        let peanut = "IAM|1|FA|91935009^Allergy to peanut^SCT|MO|Hives|A|77^NORTH";
        let peanut = peanut.replace("|A|77", &format!("|{action}|77"));
        let told = ward.sent(9, PATIENT, &[&peanut]).await?;
        assert!(told.contains("older"), "{action}: {told}");
        assert_eq!(0, held(&ward.record).await?.len(), "{action}");
    }
    Ok(())
}

/// The number comes back after the patient was merged into another one. The new allergy is of
/// the record it is stored in, so a person can answer what its words say.
#[tokio::test]
async fn an_allergy_after_a_merge_is_answered_where_it_stands() -> Result<(), Box<dyn Error>> {
    let Some(ward) = Ward::open().await? else {
        return Ok(());
    };
    let none = "IAM|1|DA|NKDA^No Known Drug Allergies^L|SV|Rash|A|77^NORTH";
    ward.sent(10, PATIENT, &[none]).await?;
    let entry = ward.entry(WORDS).await?;
    let first = only(&entry)?;
    ward.delete(first).await?;
    let answer = (first.composition.as_str(), NO_ALLERGY);
    ward.answer(entry.summary.id, answer).await?;
    ward.sent(11, OTHER, &[PENICILLIN]).await?;
    let _merge = crate::support::merged(&ward.record.answering.0, (OTHER, PATIENT)).await;

    let local = "IAM|1|DA|LOC-1^Synthetic one^L|SV|Hives|U|77^NORTH";
    ward.sent(12, OTHER, &[local]).await?;
    let entry = ward.entry(BESIDE).await?;
    let asked = only(&entry)?;
    assert_ne!(first.ehr, asked.ehr, "it is in the record that goes on");
    let answer = (asked.composition.as_str(), ALLERGEN);
    let answered = ward.answer(entry.summary.id, answer).await?;
    assert_eq!(taken(true, true), answered);
    Ok(())
}
