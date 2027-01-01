// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A question about whose a number is outlives the message that asked it. Once the bridge cleared that
//! message, no message of the patient who has the number closes the question, and results under the
//! number are compared as strictly as before: a person ends it. No specification governs this: our own
//! design. Every person and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's wire assertions are JSON"
)]

use std::error::Error;
use std::time::Duration;

use serde_json::json;

use super::another_person::code;
use super::passing::{Asks, BO, SAM, Told, Ward, adt};

/// How long the intake keeps a record that waits.
const KEPT: Duration = Duration::from_hours(7 * 24);

/// What the entry says once the message in question is cleared.
const STILL: &str = "number-still-in-question";

/// Has the time of what waits in `ward` run out, and returns how many records are cleared.
pub(super) async fn runs_out(ward: &Ward) -> Result<u64, Box<dyn Error>> {
    sqlx::query("UPDATE inbound_work SET looks_again_at = NULL")
        .execute(ward.desk.inbox.pool())
        .await?;
    ward.parked_since(7).await?;
    Ok(ward.desk.inbox.expire_parked_bodies(KEPT).await?)
}

/// The reason code, the state and the words of the one entry of the intake.
async fn entry(ward: &Ward) -> Result<(String, String, String), Box<dyn Error>> {
    Ok(
        sqlx::query_as("SELECT reason_code, state, reason FROM failure WHERE lane = 'inbound'")
            .fetch_one(ward.desk.inbox.pool())
            .await?,
    )
}

/// Checks that the entry still asks a person, and says what to do.
async fn still_asks(ward: &Ward, of: &str) -> Result<(), Box<dyn Error>> {
    assert_eq!(vec![STILL], ward.parked().await?, "{of}: it waits");
    let (code, state, words) = entry(ward).await?;
    assert_eq!(
        (STILL, "needs-decision"),
        (code.as_str(), state.as_str()),
        "{of}"
    );
    for part in [
        "a number of their own at the source",
        "sent again under it",
        "dismiss this",
    ] {
        assert!(words.contains(part), "{of}: {words}");
    }
    Ok(())
}

/// Two children born on one day. The registration of the second under the number of the first was
/// cleared, and then the first child is updated: that is applied and closes nothing. A result of the
/// second child is stored nowhere, one of the first child is, and the second child sent again under the
/// same number waits. A person ends it.
#[tokio::test]
async fn a_twin_never_closes_the_question_whose_message_is_cleared() -> Result<(), Box<dyn Error>> {
    const DAY: &str = "19920304|F";
    for (first, second) in [("Anna", "Bo"), ("Anna Maria", "Maria Anna")] {
        let Some(ward) = Ward::open(Asks::AtOne, (first, DAY)).await? else {
            return Ok(());
        };
        ward.takes("A31", 10, (second, DAY), "").await?;
        let asked = vec!["waits-for-the-patient-index"];
        assert_eq!(asked, ward.parked().await?, "{first}: it is asked");
        assert_eq!(1, runs_out(&ward).await?, "{first}: the record goes");

        ward.takes("A31", 20, (first, DAY), "").await?;
        still_asks(&ward, "the first child is updated").await?;
        assert_eq!(0, ward.kept().await?, "{first}: the update is applied");
        assert_eq!((first.to_owned(), false), ward.index.holds());
        let held = ward.result(1, second).await?;
        assert_eq!(Some("AE"), code(&held), "{second}: {held}");
        assert_eq!(0, ward.desk.running.contributions().await, "{second}");
        let stored = ward.result(2, first).await?;
        assert_eq!(Some("AA"), code(&stored), "{first}: {stored}");
        assert_eq!(1, ward.desk.running.contributions().await, "{first}");

        let again = adt("A31", 30, (second, DAY), "");
        let ack = ward.desk.running.send(again.as_bytes()).await?;
        assert!(ack.contains("MSA|A"), "{second}: {ack}");
        ward.work().await?;
        still_asks(&ward, "the second child came again").await?;
        assert_eq!(1, ward.kept().await?, "{second}: it waits");
        let waits = json!({"messages": 1, "deaths": 0, "deaths_gone": 0, "merges": 0});
        assert_eq!(waits, ward.behind().await?, "{second}: the entry says it");
        let held = ward.result(3, second).await?;
        assert_eq!(Some("AE"), code(&held), "{second}: {held}");
        assert_eq!(1, ward.desk.running.contributions().await, "{second}");

        ward.dismiss().await?;
        assert_eq!(Vec::<String>::new(), ward.parked().await?, "{first}");
        assert_eq!(0, ward.kept().await?, "{first}: nothing waits");
        assert_eq!("dismissed", entry(&ward).await?.1, "{first}");
        assert_eq!((first.to_owned(), false), ward.index.holds());
        ward.desk.running.stop().await?;
    }
    Ok(())
}

/// The bridge asks by itself, and its message is cleared, by this release or an earlier one. The
/// death of the patient who has the number goes to the index, one in doubt waits, is counted and
/// notified, and clearing that one too leaves the question open. A retry finds nothing to send and asks the same.
#[tokio::test]
async fn a_question_of_the_bridge_outlives_its_message_too() -> Result<(), Box<dyn Error>> {
    for is_of_an_earlier_release in [false, true] {
        let Some(ward) = Ward::open(Asks::Never, SAM).await? else {
            return Ok(());
        };
        ward.takes("A31", 10, BO, "").await?;
        assert_eq!(vec!["number-of-another-person"], ward.parked().await?);
        if is_of_an_earlier_release {
            sqlx::query("UPDATE inbound_event SET body = NULL, body_key_id = NULL")
                .execute(ward.desk.inbox.pool())
                .await?;
        }
        let gone = u64::from(!is_of_an_earlier_release);
        assert_eq!(gone, runs_out(&ward).await?);
        still_asks(&ward, "the record is gone").await?;
        assert_eq!(0, runs_out(&ward).await?, "there is nothing left");

        sqlx::query("UPDATE inbound_work SET state = 'pending', next_at = now()")
            .execute(ward.desk.inbox.pool())
            .await?;
        ward.work().await?;
        still_asks(&ward, "it is tried again").await?;

        let doubt = adt("A31", 20, ("Sam", "19800214|"), "|Y");
        let ack = ward.desk.running.send(doubt.as_bytes()).await?;
        assert!(ack.contains("MSA|A"), "{ack}");
        ward.work().await?;
        still_asks(&ward, "a death in doubt came").await?;
        assert_eq!((String::from("Sam"), false), ward.index.holds());
        let told = Told::open(&ward, Some(KEPT)).await?.summaries().await?;
        let of_death = told.iter().filter(|one| one.contains("the patient died"));
        assert_eq!(1, of_death.count(), "it is notified: {told:?}");
        let waits = json!({"messages": 1, "deaths": 1, "deaths_gone": 0, "merges": 0});
        assert_eq!(waits, ward.behind().await?);

        ward.takes("A31", 30, SAM, "|Y").await?;
        still_asks(&ward, "the death of the one who has the number came").await?;
        assert_eq!((String::from("Sam"), true), ward.index.holds());
        assert_eq!(1, ward.kept().await?, "the one in doubt waits");
        assert_eq!(1, runs_out(&ward).await?, "its time ends as well");
        still_asks(&ward, "both records are gone").await?;
        let gone = json!({"messages": 0, "deaths": 0, "deaths_gone": 1, "merges": 0});
        assert_eq!(gone, ward.behind().await?);

        ward.dismiss().await?;
        assert_eq!(Vec::<String>::new(), ward.parked().await?);
        assert_eq!((String::from("Sam"), true), ward.index.holds());
        ward.desk.running.stop().await?;
    }
    Ok(())
}
