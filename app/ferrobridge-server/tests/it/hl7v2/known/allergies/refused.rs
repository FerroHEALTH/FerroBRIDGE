// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An allergy the CDR refuses beside others it takes, and the message that comes again
//! once the cause is put right (#3857). A stub stands for the CDR, and names the version
//! it refuses as the reference CDR does, or names none. Every message here is invented.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_testkit::containers;
use serde_json::{Value, json};
use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::super::{Running, send, stored};
use super::kept_out::{
    ALLERGY, PEANUT, PENICILLIN, SUMMARY, admission, entry, held, last, start, start_at_once,
    start_listing,
};
use crate::facade::EHR_ID;

/// How many commits one message is tried with at most.
const COMMITS: usize = 10;

/// Returns the allergy `set_id` to the allergen `code`, with a reaction.
pub(super) fn allergy(set_id: usize, code: &str) -> String {
    format!("AL1|{set_id}|DA|{code}^Substance {code}^RXNORM|SV|Rash")
}

/// Has the CDR of `running` refuse each contribution with one of `codes`, and name the
/// first version that holds one where it `is_naming`.
pub(super) async fn refuse_each(running: &Running, codes: &[&str], is_naming: bool) {
    let codes: Vec<String> = codes.iter().map(|code| format!("\"{code}\"")).collect();
    let version_of = move |request: &Request| {
        let sent: Value = serde_json::from_slice(&request.body).ok()?;
        let mut versions = sent["versions"].as_array()?.iter();
        versions.position(|one| codes.iter().any(|code| one.to_string().contains(code)))
    };
    let named = version_of.clone();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .and(move |request: &Request| version_of(request).is_some())
        .respond_with(move |request: &Request| {
            let message = match named(request).filter(|_| is_naming) {
                Some(index) => format!("versions[{index}]/content: not taken"),
                None => String::from("not taken"),
            };
            let body = json!({"message": message, "validationErrors": []});
            ResponseTemplate::new(422).set_body_json(body)
        })
        .with_priority(1)
        .mount(&running.cdr)
        .await;
}

/// Returns the errors of `told` that say of an allergy that it is not stored.
pub(super) fn missing(told: &[String]) -> Vec<&String> {
    let mut missing = told.iter().collect::<Vec<_>>();
    missing.retain(|one| one.contains("^3|") && one.contains("this allergy is not stored"));
    missing
}

#[tokio::test]
async fn the_allergies_beside_a_refused_one_are_stored() -> Result<(), Box<dyn Error>> {
    for is_naming in [true, false] {
        let (running, _names) = start(None).await?;
        refuse_each(&running, &["1002"], is_naming).await;
        let list = [allergy(1, "1001"), allergy(2, "1002"), allergy(3, "1003")];
        let list: Vec<&str> = list.iter().map(String::as_str).collect();
        let (code, errors) = send(&running, &admission("M-1", &list)).await?;
        assert_eq!("AE", code, "{is_naming}: {errors:?}");
        let sent = last(&running).await?;
        assert_eq!(3, sent["versions"].as_array().map_or(0, Vec::len), "{sent}");
        let sent = sent.to_string();
        for (code, is_stored) in [("1001", true), ("1002", false), ("1003", true)] {
            let holds = sent.contains(&format!("\"{code}\""));
            assert_eq!(is_stored, holds, "{is_naming}: {code}");
        }
        let missing = missing(&errors);
        assert_eq!(1, missing.len(), "{is_naming}: {errors:?}");
        assert_eq!(errors.first(), missing.first().copied(), "it is told first");
        let told = missing.first().ok_or("told")?;
        for part in ["AL1^2^3", "|E|", "set id 2", "the rest"] {
            assert!(told.contains(part), "{part}: {told}");
        }
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn two_refused_allergies_are_named_and_the_third_is_stored() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    refuse_each(&running, &["1001", "1003"], true).await;
    let list = [allergy(1, "1001"), allergy(2, "1002"), allergy(3, "1003")];
    let list: Vec<&str> = list.iter().map(String::as_str).collect();
    let (code, errors) = send(&running, &admission("M-1", &list)).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert_eq!(2, missing(&errors).len(), "{errors:?}");
    assert_eq!(vec![4, 3, 2], stored(&running).await?);
    assert!(last(&running).await?.to_string().contains("\"1002\""));
    running.stop().await
}

/// Above the bound no other set is tried: the visit is stored and each allergy is told.
#[tokio::test]
async fn a_message_is_committed_ten_times_at_most() -> Result<(), Box<dyn Error>> {
    let codes: Vec<String> = (1001..=1030).map(|code: u32| code.to_string()).collect();
    let refused: Vec<&str> = codes.iter().take(20).map(String::as_str).collect();
    for (is_naming, commits) in [(true, COMMITS), (false, 2)] {
        let (running, _names) = start(None).await?;
        refuse_each(&running, &refused, is_naming).await;
        let list = codes.iter().zip(1..);
        let list: Vec<String> = list.map(|(code, set_id)| allergy(set_id, code)).collect();
        let list: Vec<&str> = list.iter().map(String::as_str).collect();
        let (code, errors) = send(&running, &admission("M-1", &list)).await?;
        assert_eq!("AE", code, "{is_naming}: {errors:?}");
        assert_eq!(30, missing(&errors).len(), "{is_naming}: {errors:?}");
        let sent = stored(&running).await?;
        assert_eq!((commits, Some(&1)), (sent.len(), sent.last()), "{sent:?}");
        running.stop().await?;
    }
    Ok(())
}

/// A fault of the visit is none of the allergies, so they are not left out for it.
#[tokio::test]
async fn a_refused_visit_refuses_the_message_at_once() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .respond_with(ResponseTemplate::new(422).set_body_json(
            json!({"message": "versions[0]/context: not taken", "validationErrors": []}),
        ))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let (code, errors) = send(&running, &admission("M-1", &[&allergy(1, "1001")])).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert_eq!(vec![2], stored(&running).await?);
    assert!(missing(&errors).is_empty(), "nothing is stored: {errors:?}");
    running.stop().await
}

/// Has the CDR of `running` refuse the version that holds `code`, and name it, until what is
/// returned is dropped.
// NOTE: wiremock 0.6.5, `MountedMockSet`: the guard of a scoped mock keeps its index, which
// sorting by priority moves, so it would end another mock.
pub(super) async fn refused_for_now(running: &Running, code: &str) -> Arc<()> {
    let refusing = Arc::new(());
    let refuses = Arc::downgrade(&refusing);
    let code = format!("\"{code}\"");
    let named = code.clone();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .and(matchers::body_string_contains(code))
        .and(move |_: &Request| refuses.strong_count() > 0)
        .respond_with(move |request: &Request| {
            let sent: Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let versions = sent["versions"].as_array().into_iter().flatten();
            let before = versions.take_while(|one| !one.to_string().contains(&named));
            let message = format!("versions[{}]/content: not taken", before.count());
            let body = json!({"message": message, "validationErrors": []});
            ResponseTemplate::new(422).set_body_json(body)
        })
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    refusing
}

/// The sender's engine keeps the message, so its operator sends the same one again.
#[tokio::test]
async fn the_same_message_again_stores_what_is_missing_alone() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    let list = [allergy(1, "1001"), allergy(2, "1002"), allergy(3, "1003")];
    let list: Vec<&str> = list.iter().map(String::as_str).collect();
    let message = admission("M-1", &list);
    let first = refused_for_now(&running, "1001").await;
    let second = refused_for_now(&running, "1003").await;
    assert_eq!("AE", send(&running, &message).await?.0);

    let before = stored(&running).await?.len();
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AE", code, "the cause stands: {errors:?}");
    assert_eq!(2, missing(&errors).len(), "{errors:?}");
    let again = stored(&running).await?;
    assert!(
        again.iter().skip(before).all(|versions| *versions <= 2),
        "neither the visit nor 1002 goes again: {again:?}"
    );

    drop(first);
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert_eq!(1, missing(&errors).len(), "{errors:?}");
    let sent = last(&running).await?;
    assert_eq!(1, sent["versions"].as_array().map_or(0, Vec::len), "{sent}");
    assert!(sent.to_string().contains("\"1001\""), "{sent}");
    let one = sent["uid"].clone();

    drop(second);
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AA", code, "{errors:?}");
    let sent = last(&running).await?;
    assert_eq!(1, sent["versions"].as_array().map_or(0, Vec::len), "{sent}");
    assert!(sent.to_string().contains("\"1003\""), "{sent}");
    assert_ne!(one, sent["uid"], "the CDR takes a uid once");

    let all = stored(&running).await?.len();
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(missing(&errors).is_empty(), "{errors:?}");
    assert_eq!(all, stored(&running).await?.len(), "nothing is sent again");
    running.stop().await
}

/// The visit moved on between the two deliveries, and the first message is not a newer one.
#[tokio::test]
async fn the_message_again_leaves_the_later_visit_as_it_is() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    let refused = refused_for_now(&running, "1001").await;
    let first = admission("M-1", &[&allergy(1, "1001")]);
    assert_eq!("AE", send(&running, &first).await?.0);
    let moved = admission("M-2", &[])
        .replace("ADT^A01^ADT_A01", "ADT^A02^ADT_A02")
        .replace("EVN||20261204100000", "EVN||20261204120000")
        .replace("WARD-1", "WARD-2");
    let (code, errors) = send(&running, &moved).await?;
    assert_eq!("AA", code, "{errors:?}");
    drop(refused);
    let (code, errors) = send(&running, &first).await?;
    assert_eq!("AA", code, "{errors:?}");
    let sent = last(&running).await?;
    assert_eq!(1, sent["versions"].as_array().map_or(0, Vec::len), "{sent}");
    assert!(sent.to_string().contains(ALLERGY), "{sent}");
    running.stop().await
}

/// A later list without the allergy does not say that it was stored.
#[tokio::test]
async fn the_entry_stays_after_a_list_without_the_allergy_and_closes_once_it_is_stored()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let (running, _names) = start_at_once(Some(Arc::clone(&queue))).await?;
    let refused = refused_for_now(&running, "1001").await;
    let (gone, kept) = (allergy(1, "1001"), allergy(2, "1002"));
    let first = admission("M-1", &[&gone, &kept]);
    assert_eq!("AE", send(&running, &first).await?.0);
    let one = entry(&queue, "allergy-refused").await?;
    assert_eq!(State::NeedsDecision, one.state);
    assert!(!one.reason.contains("Substance"), "{}", one.reason);

    let (code, errors) = send(&running, &admission("M-2", &[&kept])).await?;
    assert_eq!("AA", code, "{errors:?}");
    let one = entry(&queue, "allergy-refused").await?;
    assert_eq!(State::NeedsDecision, one.state, "nobody stored it");

    drop(refused);
    let (code, errors) = send(&running, &first).await?;
    assert_eq!("AA", code, "{errors:?}");
    let one = entry(&queue, "allergy-refused").await?;
    assert_eq!(State::Resolved, one.state);
    running.stop().await
}

/// The sender may send the allergy in a new message as well.
#[tokio::test]
async fn a_new_message_stores_the_visit_and_the_allergy_that_was_missing()
-> Result<(), Box<dyn Error>> {
    let holds = held(Some(SUMMARY));
    let (running, _names) = start_listing(Arc::clone(&holds), None).await?;
    let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert_eq!(vec![1], stored(&running).await?, "the visit");
    holds.release(SUMMARY);

    let (code, errors) = send(&running, &admission("M-2", &[PENICILLIN])).await?;
    assert_eq!("AA", code, "{errors:?}");
    // M-2 is another message about the visit, and each one that is no older writes a version
    // of it (`hl7v2::visit::plan`), so the allergy stands beside the visit.
    assert_eq!(
        vec![1, 2],
        stored(&running).await?,
        "the visit and the allergy"
    );
    assert!(last(&running).await?.to_string().contains(ALLERGY));

    let (code, errors) = send(&running, &admission("M-2", &[PEANUT])).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("differs")),
        "another message under the number: {errors:?}"
    );
    running.stop().await
}
