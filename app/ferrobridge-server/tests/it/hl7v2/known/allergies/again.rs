// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message whose answer was lost and that comes again after another one stored a part
//! of it (#3550). The stub CDR takes each commit, loses the first answers and refuses a
//! uid it holds. Every message here is invented.

use std::collections::BTreeSet;
use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_testkit::containers;
use ferrobridge_testkit::stubs::its_rest;
use wiremock::{Mock, ResponseTemplate, matchers};

use super::super::again::{lost, unreadable};
use super::super::record::listed;
use super::super::{PATIENT, Running, send, stored};
use super::adt;
use super::kept_out::{ALLERGY, PEANUT, PENICILLIN, admission, last, start_at_once, start_losing};
use super::refused_again::uids;
use crate::facade::EHR_ID;
use crate::facade::stub::contribution_created;
use crate::hl7v2::CONTAINERS;

/// What the sender hears of a composition that stands beside another one.
const APART: &str = "may stand in the record twice, or still say";

/// Sends `message` and returns its warnings once it is taken.
pub(super) async fn taken(running: &Running, message: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let (code, errors) = send(running, message).await?;
    assert_eq!("AA", code, "{message}: {errors:?}");
    Ok(errors)
}

/// Returns whether one of `errors` at MSH-10 says that something may stand apart.
pub(super) fn is_apart(errors: &[String]) -> bool {
    (errors.iter()).any(|one| one.contains("MSH^1^10") && one.contains(APART))
}

/// Returns the container of the version with `what` in the last contribution, before
/// which `earlier` were made.
async fn container(
    running: &Running,
    (what, earlier): (&str, usize),
) -> Result<&'static str, Box<dyn Error>> {
    let sent = last(running).await?;
    let versions = sent["versions"].as_array().ok_or("versions")?;
    let mut places = versions.iter();
    let place = places
        .position(|version| version.to_string().contains(what))
        .ok_or("a version")?;
    Ok(CONTAINERS.get(earlier + place).ok_or("a container")?)
}

/// Asserts that `queue`, when there is one, lists each of `expected` as a composition
/// that may stand twice, and no other.
pub(super) async fn twice(queue: Option<&Queue>, expected: &[&str]) -> Result<(), Box<dyn Error>> {
    let Some(queue) = queue else {
        return Ok(());
    };
    let mut found = BTreeSet::new();
    for one in listed(queue).await? {
        if one.reason_code == "may-stand-twice" && one.state == State::NeedsDecision {
            let targets = queue.targets(&[one.id]).await?;
            let key = targets[0].record_key.clone();
            let of = expected.iter().find(|container| key.ends_with(**container));
            found.insert(*of.ok_or_else(|| format!("another one: {key}"))?);
        }
    }
    assert_eq!(
        expected.iter().copied().collect::<BTreeSet<_>>(),
        found,
        "each composition that stands beside another"
    );
    Ok(())
}

/// Runs `case` without a failures queue and, where the harness admits it, with one.
macro_rules! with_and_without_a_queue {
    ($case:ident) => {
        $case(None).await?;
        if containers::e2e_enabled() {
            let postgres = containers::postgres().await?;
            let store = crate::store::open(postgres.url()).await?;
            $case(Some(Arc::new(Queue::new(store.pool().clone())))).await?;
        }
    };
}

/// A-1 brings a visit, penicillin and peanut, and A-2 stores penicillin meanwhile.
async fn a_part_stored_meanwhile(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, queue.clone()).await?;
    let first = admission("A-1", &[PENICILLIN, PEANUT]);
    lost(&running, &first).await?;
    let own = container(&running, ("Rash", 0)).await?;
    let told = taken(&running, &adt(("A-2", 11, PATIENT), &[PENICILLIN])).await?;
    assert!(
        (told.iter()).any(|one| one.contains("AL1^1^3") && one.contains("in the record twice")),
        "{told:?}"
    );
    let other = container(&running, ("Rash", 3)).await?;

    let told = taken(&running, &first).await?;
    assert!(is_apart(&told), "{told:?}");
    twice(queue.as_deref(), &[own, other]).await?;
    assert_eq!(
        vec![3, 1, 2],
        stored(&running).await?,
        "the CDR refuses the uid"
    );

    // The visit and both allergies are known now, and the message is a repeat.
    let told = taken(&running, &adt(("A-3", 12, PATIENT), &[PENICILLIN, PEANUT])).await?;
    assert!(!is_apart(&told), "{told:?}");
    let told = taken(&running, &first).await?;
    assert!(!is_apart(&told), "it is finished: {told:?}");
    assert_eq!(vec![3, 1, 2], stored(&running).await?, "peanut is known");
    running.stop().await
}

#[tokio::test]
async fn a_lost_message_is_taken_after_another_stored_a_part_of_it() -> Result<(), Box<dyn Error>> {
    with_and_without_a_queue!(a_part_stored_meanwhile);
    Ok(())
}

/// The other message opens the visit too, which nobody knew to stand.
#[tokio::test]
async fn a_lost_message_is_taken_after_another_stored_its_visit() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, None).await?;
    let first = admission("A-1", &[PENICILLIN, PEANUT]);
    lost(&running, &first).await?;
    taken(&running, &admission("A-2", &[PENICILLIN])).await?;
    let told = taken(&running, &first).await?;
    assert!(is_apart(&told), "{told:?}");
    let told = taken(&running, &adt(("A-3", 12, PATIENT), &[PENICILLIN, PEANUT])).await?;
    assert!(!is_apart(&told), "{told:?}");
    let sent = stored(&running).await?;
    assert_eq!(
        (3, &[3, 2][..]),
        (sent.len(), &sent[..2]),
        "peanut is known"
    );
    running.stop().await
}

/// Everything A-1 says is in the record by then, and its own composition still is not known.
async fn all_stored_meanwhile(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, queue.clone()).await?;
    let first = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    lost(&running, &first).await?;
    taken(&running, &adt(("A-2", 11, PATIENT), &[PENICILLIN])).await?;
    let told = taken(&running, &first).await?;
    assert!(is_apart(&told), "{told:?}");
    twice(queue.as_deref(), &CONTAINERS[..2]).await?;
    assert_eq!(vec![1, 1], stored(&running).await?, "nothing is sent again");
    running.stop().await
}

#[tokio::test]
async fn a_lost_message_is_told_after_another_stored_all_of_it() -> Result<(), Box<dyn Error>> {
    with_and_without_a_queue!(all_stored_meanwhile);
    Ok(())
}

/// Both answers are lost, and the first message comes again first.
async fn two_answers_lost(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(2, queue.clone()).await?;
    let first = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    let second = adt(("A-2", 11, PATIENT), &[PENICILLIN]);
    lost(&running, &first).await?;
    lost(&running, &second).await?;
    let told = taken(&running, &first).await?;
    assert!(!is_apart(&told), "its own is the only one known: {told:?}");
    let told = taken(&running, &second).await?;
    assert!(is_apart(&told), "{told:?}");
    twice(queue.as_deref(), &CONTAINERS[1..2]).await?;
    assert_eq!(
        vec![1, 1, 1],
        stored(&running).await?,
        "nothing is sent again"
    );
    running.stop().await
}

#[tokio::test]
async fn two_lost_answers_for_one_allergen_leave_none_untold() -> Result<(), Box<dyn Error>> {
    with_and_without_a_queue!(two_answers_lost);
    Ok(())
}

/// The CDR loses its answer and says at once that it holds the message, so what became
/// of it is known and nobody has to send it again.
#[tokio::test]
async fn a_lost_answer_the_cdr_accounts_for_is_taken_at_once() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, None).await?;
    let first = admission("A-1", &[PENICILLIN, PEANUT]);
    let told = taken(&running, &first).await?;
    assert!(!is_apart(&told), "{told:?}");
    let next = adt(("A-2", 11, PATIENT), &[PENICILLIN, PEANUT]);
    let told = taken(&running, &next).await?;
    assert!(!is_apart(&told), "{told:?}");
    assert_eq!(vec![3], stored(&running).await?, "both allergies are known");
    running.stop().await
}

/// The CDR refused the allergy at first, so the visit went alone and its answer was lost.
#[tokio::test]
async fn what_the_first_delivery_was_stored_without_is_told() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, None).await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .and(matchers::body_string_contains(ALLERGY))
        .respond_with(ResponseTemplate::new(422))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let first = admission("A-1", &[PENICILLIN]);
    lost(&running, &first).await?;
    let (code, told) = send(&running, &first).await?;
    assert_eq!("AE", code, "{told:?}");
    assert!(
        (told.iter()).any(|one| one.contains("AL1^1^3") && one.contains("stored without it")),
        "{told:?}"
    );
    assert!(!is_apart(&told), "{told:?}");
    assert_eq!(vec![2, 1, 2], stored(&running).await?);
    let told = taken(&running, &first).await?;
    assert!(!is_apart(&told), "{told:?}");
    assert_eq!(vec![2, 1, 2, 1], stored(&running).await?, "the allergy");
    running.stop().await
}

/// The answer of a first commit names two versions for one allergy.
#[tokio::test]
async fn a_fresh_commit_with_a_version_too_many_is_refused() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    let versions = [0, 1].map(|place| format!("{}::ferrobridge.test::1", CONTAINERS[place]));
    let answer = contribution_created(
        "7b0a4c2e-0000-4000-8000-00000000000c",
        &[&versions[0], &versions[1]],
    );
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .respond_with(answer)
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let message = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AR", code, "{errors:?}");
    running.stop().await
}

/// Returns the visit of [`admission`] in the message `control` of `kind`, whose event was
/// recorded at `hour`.
pub(super) fn visit((control, kind, hour): (&str, &str, u8), allergies: &[&str]) -> String {
    let message = admission(control, allergies);
    message.replace("ADT^A01^ADT_A01", kind).replace(
        "EVN||20261204100000",
        &format!("EVN||20261204{hour:02}0000"),
    )
}

/// A-1 opens a visit and names no allergy, and A-2 opens it too meanwhile. `first` is
/// older than A-2 in all it says, or names a doctor that A-2 leaves out.
async fn a_visit_opened_meanwhile(
    queue: Option<Arc<Queue>>,
    (first, sent): (&str, &[usize]),
) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, queue.clone()).await?;
    lost(&running, first).await?;
    let next = visit(("A-2", "ADT^A08^ADT_A01", 11), &[]);
    taken(&running, &next).await?;
    let told = taken(&running, first).await?;
    assert!(is_apart(&told), "{told:?}");
    assert_eq!(sent, stored(&running).await?, "nothing more is stored");
    twice(queue.as_deref(), &CONTAINERS[..1]).await?;
    if let Some(queue) = queue.as_deref() {
        let open = listed(queue).await?;
        let mut reasons = open.iter().map(|one| one.reason.as_str());
        assert!(
            reasons.any(|one| one.contains("stored this visit")),
            "the entry names the kind: {open:?}"
        );
    }

    // The visit the bridge knows is still the one of A-2, so a cancel withdraws that one.
    taken(&running, &visit(("A-3", "ADT^A11^ADT_A09", 12), &[])).await?;
    let withdrawn = last(&running).await?["versions"][0]["preceding_version_uid"].to_string();
    assert!(withdrawn.contains(CONTAINERS[1]), "{withdrawn}");
    running.stop().await
}

#[tokio::test]
async fn a_lost_visit_without_an_allergy_is_told_beside_the_one_opened_meanwhile()
-> Result<(), Box<dyn Error>> {
    let older = admission("A-1", &[]);
    let doctor = older.replacen("BED-1||||", "BED-1||||DR-1^Dokter^Dana", 1);
    assert_ne!(older, doctor, "it names the attending doctor");
    let cases: [(&str, &[usize]); 2] = [(&older, &[1, 1]), (&doctor, &[1, 1, 1])];
    for case in cases {
        a_visit_opened_meanwhile(None, case).await?;
        if containers::e2e_enabled() {
            let postgres = containers::postgres().await?;
            let store = crate::store::open(postgres.url()).await?;
            let queue = Arc::new(Queue::new(store.pool().clone()));
            a_visit_opened_meanwhile(Some(queue), case).await?;
        }
    }
    Ok(())
}

/// A-2 says something graver of the same allergy, and both answers are lost. The one of
/// A-1 is known first, and A-2 changes nothing when it comes again, so it is answered
/// `AE` each time, for a person to look which of the two holds.
async fn other_words_lost(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(2, queue.clone()).await?;
    let first = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    let worse = PENICILLIN.replace("Rash", "Anaphylaxis");
    let second = adt(("A-2", 11, PATIENT), &[&worse]);
    lost(&running, &first).await?;
    lost(&running, &second).await?;
    taken(&running, &first).await?;
    let (code, told) = send(&running, &second).await?;
    assert_eq!("AE", code, "{told:?}");
    assert!(is_apart(&told), "{told:?}");
    assert!(
        (told.iter()).any(|one| one.contains("AL1^1^3") && one.contains("is unchanged")),
        "{told:?}"
    );
    twice(queue.as_deref(), &CONTAINERS[1..2]).await?;
    let (code, told) = send(&running, &second).await?;
    assert_eq!("AE", code, "{told:?}");
    let uids = uids(&running, 0).await?;
    assert_eq!(2, uids.len(), "the CDR takes a uid once: {uids:?}");
    running.stop().await
}

#[tokio::test]
async fn other_words_about_an_allergy_are_told_after_two_lost_answers() -> Result<(), Box<dyn Error>>
{
    with_and_without_a_queue!(other_words_lost);
    Ok(())
}

/// No answer now is asked for again, and a CDR that never lets the bridge read a
/// contribution stops no feed.
#[tokio::test]
async fn only_a_cdr_without_an_answer_has_the_message_sent_again() -> Result<(), Box<dyn Error>> {
    let alone: &[&str] = &[PENICILLIN];
    for (status, allergies, answer) in [
        (503, alone, "AR"),
        (503, &[PENICILLIN, PEANUT], "AR"),
        (403, alone, "AA"),
    ] {
        let (running, _names) = start_losing(1, None).await?;
        let first = adt(("A-1", 10, PATIENT), allergies);
        lost(&running, &first).await?;
        taken(&running, &adt(("A-2", 11, PATIENT), alone)).await?;
        unreadable(status).mount(&running.cdr).await;
        let (code, errors) = send(&running, &first).await?;
        assert_eq!(answer, code, "{status}, {allergies:?}: {errors:?}");
        running.stop().await?;
    }
    Ok(())
}

/// A message of which the record holds everything is still taken where the CDR lets the
/// bridge read no contribution.
#[tokio::test]
async fn a_list_that_is_known_is_taken_without_the_right_to_read_a_contribution()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    unreadable(403).mount(&running.cdr).await;
    taken(&running, &adt(("A-1", 10, PATIENT), &[PENICILLIN])).await?;
    taken(&running, &adt(("A-2", 11, PATIENT), &[PENICILLIN])).await?;
    assert_eq!(vec![1], stored(&running).await?, "stored once");
    running.stop().await
}

/// The composition of the first delivery says something else than the message maps to now,
/// as after an upgrade of its mapping.
#[tokio::test]
async fn a_composition_that_differs_from_the_message_now_is_told_and_not_bound()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, None).await?;
    let first = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    lost(&running, &first).await?;
    let sent = last(&running).await?["versions"][0]["data"].to_string();
    let other = sent.replace("Rash", "Itching");
    assert_ne!(sent, other, "it says something else");
    let version = format!("{}::ferrobridge.test::1", CONTAINERS[0]);
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{version}"
        )))
        .respond_with(its_rest::retrieved(&other))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let told = taken(&running, &first).await?;
    assert!(is_apart(&told), "{told:?}");
    assert!(
        (told.iter()).any(|one| one.contains("AL1^1^3") && one.contains("says something else now")),
        "{told:?}"
    );
    assert_eq!(
        vec![1, 1],
        stored(&running).await?,
        "nothing more is stored"
    );
    running.stop().await
}
