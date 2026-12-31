// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a sender is told of an allergy that is missing or out of date in the record, and
//! what a later or a repeated message makes of it (#3857). A stub stands for the CDR.
//! Every message here is invented.

use std::collections::BTreeSet;
use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_testkit::containers;
use ferrobridge_testkit::stubs::its_rest;
use serde_json::Value;
use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::super::{PATIENT, Running, send, stored};
use super::kept_out::{
    ALLERGY, PENICILLIN, admission, entry, last, start, start_at_once, start_losing,
};
use super::refused::{allergy, missing, refuse_each, refused_for_now};
use super::{NUMBERED, adt};
use crate::facade::EHR_ID;

/// The other allergy of the message of changes.
const PEANUT: &str = "IAM|2|FA|91935009^Allergy to peanut^SCT|MO|Hives|A|78^NORTH";

/// M-1 stored the allergy with a rash, and the CDR refuses the hives of M-2.
async fn an_outdated_one(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(queue.clone()).await?;
    let (code, errors) = send(&running, &admission("M-1", &[PENICILLIN])).await?;
    assert_eq!("AA", code, "{errors:?}");
    let refused = refused_for_now(&running, "Hives").await;
    let changed = admission("M-2", &[&PENICILLIN.replace("Rash", "Hives")]);
    let (code, errors) = send(&running, &changed).await?;
    assert_eq!("AE", code, "{errors:?}");
    let first = errors.first().ok_or("told")?;
    for part in [
        "AL1^1^3",
        "|E|",
        "the earlier entry stands",
        "is out of date",
    ] {
        assert!(first.contains(part), "{part}: {first}");
    }
    assert!(!first.contains("this allergy is not stored"), "{first}");
    let sent = last(&running).await?.to_string();
    assert!(!sent.contains(ALLERGY), "the visit alone is stored: {sent}");
    if let Some(queue) = &queue {
        let one = entry(queue, "allergy-refused").await?;
        assert!(one.reason.contains("is out of date"), "{}", one.reason);
        assert!(!one.reason.contains("Hives"), "{}", one.reason);
    }

    drop(refused);
    let (code, errors) = send(&running, &changed).await?;
    assert_eq!("AA", code, "{errors:?}");
    let sent = last(&running).await?;
    assert_eq!(1, sent["versions"].as_array().map_or(0, Vec::len), "{sent}");
    assert!(sent.to_string().contains("Hives"), "{sent}");
    let earlier = &sent["versions"][0]["preceding_version_uid"];
    assert!(earlier.is_object(), "the next version of it: {sent}");
    running.stop().await
}

#[tokio::test]
async fn a_refused_change_says_that_the_earlier_entry_is_out_of_date() -> Result<(), Box<dyn Error>>
{
    an_outdated_one(None).await?;
    if containers::e2e_enabled() {
        let postgres = containers::postgres().await?;
        let store = crate::store::open(postgres.url()).await?;
        let queue = Arc::new(Queue::new(store.pool().clone()));
        an_outdated_one(Some(queue)).await?;
    }
    Ok(())
}

/// Two of the three are at fault and the CDR names none, so the good one is not blamed.
#[tokio::test]
async fn an_allergy_left_out_beside_others_is_not_called_refused() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    refuse_each(&running, &["1001", "1003"], false).await;
    let list = [allergy(1, "1001"), allergy(2, "1002"), allergy(3, "1003")];
    let list: Vec<&str> = list.iter().map(String::as_str).collect();
    let (code, errors) = send(&running, &admission("M-1", &list)).await?;
    assert_eq!("AE", code, "{errors:?}");
    let told = missing(&errors);
    assert_eq!(3, told.len(), "{errors:?}");
    for one in told {
        assert!(one.contains("did not say of this one"), "{one}");
        assert!(!one.contains("refuses its content"), "{one}");
    }
    running.stop().await
}

/// The sender deletes the allergy after the CDR refused it, and then sends the old message
/// again.
#[tokio::test]
async fn an_allergy_deleted_since_does_not_come_back_with_an_old_message()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    let refused = refused_for_now(&running, "7980").await;
    let first = adt(("A-1", 10, PATIENT), &[NUMBERED, PEANUT]);
    assert_eq!("AE", send(&running, &first).await?.0);
    let delete = adt(("A-2", 11, PATIENT), &["IAM|1|||||D|77^NORTH"]);
    let (code, errors) = send(&running, &delete).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("never got")),
        "{errors:?}"
    );

    drop(refused);
    let before = stored(&running).await?.len();
    let (code, errors) = send(&running, &first).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("IAM^1^3") && one.contains("a later message said")),
        "{errors:?}"
    );
    assert_eq!(before, stored(&running).await?.len(), "it stays out");
    running.stop().await
}

/// The CDR refuses to delete the one allergy and stores the other.
#[tokio::test]
async fn a_deletion_the_cdr_refuses_is_made_by_the_same_message() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    let (code, errors) = send(&running, &adt(("A-1", 10, PATIENT), &[NUMBERED])).await?;
    assert_eq!("AA", code, "{errors:?}");
    let refusing = Arc::new(());
    let refuses = Arc::downgrade(&refusing);
    // `523` is the lifecycle state of a deletion (openEHR support terminology).
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .and(matchers::body_string_contains("\"523\""))
        .and(move |_: &Request| refuses.strong_count() > 0)
        .respond_with(ResponseTemplate::new(409))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let unheld = Arc::downgrade(&refusing);
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{EHR_ID}/contribution/[^/]+$"
        )))
        .and(move |_: &Request| unheld.strong_count() > 0)
        .respond_with(its_rest::not_found("no such contribution"))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let message = adt(("A-2", 11, PATIENT), &["IAM|1|||||D|77^NORTH", PEANUT]);
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AE", code, "{errors:?}");
    let first = errors.first().ok_or("told")?;
    for part in ["IAM^1", "|E|", "the change was refused"] {
        assert!(first.contains(part), "{part}: {first}");
    }
    assert!(last(&running).await?.to_string().contains("91935009"));

    drop(refusing);
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AA", code, "{errors:?}");
    let sent = last(&running).await?.to_string();
    assert!(
        sent.contains("\"523\"") && !sent.contains("91935009"),
        "{sent}"
    );
    running.stop().await
}

/// Returns the uids of the contributions the CDR of `running` was sent after the first `before`.
pub(super) async fn uids(
    running: &Running,
    before: usize,
) -> Result<BTreeSet<String>, Box<dyn Error>> {
    let path = format!("/ehr/{EHR_ID}/contribution");
    let sent = running.requests("POST", &path).await;
    let mut uids = BTreeSet::new();
    for body in sent.iter().skip(before) {
        let sent: Value = serde_json::from_slice(body)?;
        uids.insert(sent["uid"].to_string());
    }
    Ok(uids)
}

/// Has the CDR of `running` answer no read of a `kind` of the patient until what is returned
/// is dropped.
async fn silent(running: &Running, kind: &str) -> Arc<()> {
    let is_silent = Arc::new(());
    let silent = Arc::downgrade(&is_silent);
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!("^/ehr/{EHR_ID}/{kind}/.+$")))
        .and(move |_: &Request| silent.strong_count() > 0)
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    is_silent
}

/// The message comes again once the cause is put right, and the CDR takes what was missing:
/// its answer is lost, or the bridge cannot read back what it committed.
#[tokio::test]
async fn a_repeat_nobody_heard_of_is_finished_by_the_next_and_stored_once()
-> Result<(), Box<dyn Error>> {
    for (lost, kind) in [(2, "contribution"), (0, "composition")] {
        let (running, _names) = start_losing(lost, None).await?;
        let refused = refused_for_now(&running, "1001").await;
        let message = admission("M-1", &[&allergy(1, "1001"), &allergy(2, "1002")]);
        let (code, errors) = send(&running, &message).await?;
        assert_eq!("AE", code, "{kind}: {errors:?}");
        let before = stored(&running).await?.len();

        drop(refused);
        let unread = silent(&running, kind).await;
        let (code, errors) = send(&running, &message).await?;
        assert_ne!("AA", code, "{kind}: {errors:?}");
        drop(unread);
        let (code, errors) = send(&running, &message).await?;
        assert_eq!("AA", code, "{kind}: {errors:?}");
        assert!(
            (errors.iter()).all(|one| !one.contains("not stored")),
            "all of it is stored: {kind}: {errors:?}"
        );

        let sent = stored(&running).await?;
        let repeated: Vec<&usize> = sent.iter().skip(before).collect();
        assert!(repeated.iter().all(|one| **one == 1), "it alone: {sent:?}");
        let uids = uids(&running, before).await?;
        assert_eq!(1, uids.len(), "{kind}: the CDR takes a uid once: {uids:?}");
        running.stop().await?;
    }
    Ok(())
}
