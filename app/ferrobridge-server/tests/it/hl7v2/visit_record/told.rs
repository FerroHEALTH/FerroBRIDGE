// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender and the failures queue are told of a visit that is stored: an
//! admission sent again, and an event time without its minutes.

use std::error::Error;

use ferrobridge_operator_api::failures::{FailureSummary, State};
use ferrobridge_server::failures::queue::Filter;
use serde_json::json;

use super::super::segments;
use super::{ADMITTED, Adt, Hospital, accepted};

impl Hospital {
    /// Returns the open entries of the failures queue with the reason `code`.
    pub(super) async fn listed(&self, code: &str) -> Result<Vec<FailureSummary>, Box<dyn Error>> {
        let filter = Filter {
            states: vec![State::NeedsDecision, State::NeedsMappingChange],
            reason_code: Some(code.to_owned()),
            limit: 50,
            ..Filter::default()
        };
        Ok(self.queue.page(&filter).await?.failures)
    }
}

/// Returns the message of `event` recorded and with the place as `at` says.
fn named(
    event: &'static str,
    control: &'static str,
    at: (&'static str, &'static str),
) -> Adt<'static> {
    let (recorded, place) = at;
    Adt {
        event,
        control,
        recorded,
        place,
        ..ADMITTED
    }
}

/// An admission sent again after a transfer and after an update (#3412, #3482).
#[tokio::test]
async fn an_admission_sent_again_is_told_and_listed_and_moves_nobody() -> Result<(), Box<dyn Error>>
{
    // With EVN-6, the time of the admission itself, and without it.
    for (event, occurred) in [("A02", ""), ("A08", ""), ("A02", "0900"), ("A08", "0900")] {
        let Some(hospital) = Hospital::open().await? else {
            return Ok(());
        };
        accepted(&hospital.send(ADMITTED).await?);
        accepted(
            &hospital
                .send(named(event, "ADT-2", ("1200", "WARD-3")))
                .await?,
        );
        let again = named("A01", "ADT-3", ("1400", "WARD-1^ROOM-1^BED-1")).written();
        let again = if occurred.is_empty() {
            again
        } else {
            let recorded = "EVN||202609251400+0200";
            again.replace(recorded, &format!("{recorded}||||20260925{occurred}+0200"))
        };
        let again = hospital.answered(again.as_bytes(), "ADT-3").await?;
        accepted(&again);
        let warned = segments(&again.1, "ERR")
            .iter()
            .any(|err| err.contains("PV1^1^3") && err.contains("|W|"));
        assert!(warned, "{event} {occurred}: {}", again.1);
        let (_, composition) = hospital.visit().await?;
        assert_eq!(
            json!("WARD-3"),
            composition["context"]["location"],
            "{event}"
        );
        let listed = hospital.listed("visit-place-differs").await?;
        assert_eq!(1, listed.len(), "{event}: {listed:?}");
        assert_eq!("ADT-3", listed[0].record, "{event}");
        hospital.serving.stop().await?;
    }
    Ok(())
}

/// A stay that was running when the site connected: the first message of it is an A08
/// (#3482).
#[tokio::test]
async fn an_admission_sent_again_after_a_first_update_moves_nobody() -> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(
        &hospital
            .send(named("A08", "ADT-1", ("1200", "WARD-5")))
            .await?,
    );
    let again = hospital
        .send(named("A01", "ADT-2", ("1400", "WARD-1")))
        .await?;
    accepted(&again);
    let is_warned = |ack: &str| {
        let mut errors = segments(ack, "ERR").into_iter();
        errors.any(|err| err.contains("PV1^1^3") && err.contains("|W|"))
    };
    assert!(is_warned(&again.1), "{}", again.1);
    let (_, composition) = hospital.visit().await?;
    assert_eq!(json!("WARD-5"), composition["context"]["location"]);
    let listed = hospital.listed("visit-place-differs").await?;
    assert_eq!(1, listed.len(), "{listed:?}");
    assert_eq!("ADT-2", listed[0].record);

    // One that states a time after the A08 is another admission.
    let new = Adt {
        admitted: "202609251300+0200",
        ..named("A01", "ADT-3", ("1500", "WARD-1"))
    };
    let answer = hospital.send(new).await?;
    accepted(&answer);
    assert!(!is_warned(&answer.1), "{}", answer.1);
    let (_, composition) = hospital.visit().await?;
    assert_eq!(json!("WARD-1"), composition["context"]["location"]);
    hospital.serving.stop().await
}

#[tokio::test]
async fn an_event_time_to_the_hour_that_starts_a_visit_is_told() -> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let hour = |adt: Adt<'_>| {
        let recorded = format!("EVN||20260925{}", adt.recorded);
        let alone = format!("EVN||20260925{}", adt.recorded.get(..2).unwrap_or_default());
        adt.written().replace(&recorded, &alone)
    };
    let is_told = |ack: &str| {
        let mut errors = segments(ack, "ERR").into_iter();
        errors.any(|err| err.contains("EVN^1^2") && err.contains("full hour"))
    };
    let started = Adt {
        admitted: "",
        ..ADMITTED
    };
    let answer = hospital.answered(hour(started).as_bytes(), "ADT-1").await?;
    accepted(&answer);
    assert!(is_told(&answer.1), "{}", answer.1);
    let (_, composition) = hospital.visit().await?;
    assert_eq!(
        json!("2026-09-25T09:00:00+02:00"),
        composition["context"]["start_time"]["value"]
    );
    // An update takes nothing of its time.
    let update = named("A08", "ADT-2", ("1000", "WARD-1^ROOM-1^BED-1"));
    let answer = hospital.answered(hour(update).as_bytes(), "ADT-2").await?;
    accepted(&answer);
    assert!(!is_told(&answer.1), "{}", answer.1);
    hospital.serving.stop().await
}

/// A message that takes the death of a visit back takes the comment of another application on it
/// out too, and says so (#3598).
#[tokio::test]
async fn what_a_message_takes_out_with_a_death_is_named_to_its_sender() -> Result<(), Box<dyn Error>>
{
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(&hospital.send(ADMITTED).await?);
    let died = Adt {
        admitted: "",
        died: "20260925115500+0200|Y",
        ..named("A03", "ADT-2", ("1200", ""))
    };
    accepted(&hospital.send(died).await?);
    let (_, mut composition) = hospital.visit().await?;
    let content = composition["content"].as_array_mut().ok_or("the content")?;
    let death = content
        .iter_mut()
        .find(|entry| entry["archetype_node_id"] == "openEHR-EHR-EVALUATION.death_summary.v1")
        .ok_or("the death")?;
    let items = death["data"]["items"].as_array_mut().ok_or("the items")?;
    // CKM death_summary.v1 at0105 is "Comment".
    items.push(json!({
        "_type": "ELEMENT",
        "archetype_node_id": "at0105",
        "name": {"_type": "DV_TEXT", "value": "Comment"},
        "value": {"_type": "DV_TEXT", "value": "The family was present."},
    }));
    hospital.rewrite(&composition).await?;

    let is_told = |ack: &str| {
        let mut errors = segments(ack, "ERR").into_iter();
        errors.any(|err| {
            err.contains("|W|") && err.contains("PV1^1") && err.contains("the record held comment")
        })
    };
    let moved = Adt {
        admitted: "",
        ..named("A08", "ADT-3", ("1300", "WARD-2"))
    };
    let answer = hospital.send(moved).await?;
    accepted(&answer);
    assert!(!is_told(&answer.1), "{}", answer.1);
    let (_, stays) = hospital.visit().await?;
    assert!(stays.to_string().contains("The family was present."));

    let back = Adt {
        admitted: "",
        ..named("A13", "ADT-4", ("1400", ""))
    };
    let answer = hospital.send(back).await?;
    accepted(&answer);
    assert!(is_told(&answer.1), "{}", answer.1);
    assert!(!answer.1.contains("The family"), "no value: {}", answer.1);
    let (_, gone) = hospital.visit().await?;
    assert!(!gone.to_string().contains("The family was present."));
    hospital.serving.stop().await
}

/// A discharge whose PV1-45 lies before the time the arrival was entered at: a downtime, or
/// a mistyped year. The end of an earlier visit in an A08 is refused.
#[tokio::test]
async fn a_visit_that_ends_before_its_arrival_was_entered_is_told_and_listed()
-> Result<(), Box<dyn Error>> {
    const CODE: &str = "visit-begins-at-its-end";
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let sent = |event, control, recorded| Adt {
        admitted: "",
        ..named(event, control, (recorded, "WARD-1"))
    };
    let ending = |adt: Adt<'_>| format!("{}{}202509251200+0200", adt.written(), "|".repeat(26));
    accepted(&hospital.send(sent("A04", "ADT-1", "0900")).await?);
    let stands = hospital.visit().await?;
    let update = ending(sent("A08", "ADT-2", "0930"));
    let (code, ack) = hospital.answered(update.as_bytes(), "ADT-2").await?;
    assert_eq!("AE", code, "{ack}");
    assert_eq!(stands, hospital.visit().await?, "the patient stays");
    assert_eq!(1, hospital.listed("visit-ends-before-start").await?.len());
    assert_eq!(0, hospital.listed(CODE).await?.len());

    let discharge = ending(sent("A03", "ADT-3", "1700"));
    let answer = hospital.answered(discharge.as_bytes(), "ADT-3").await?;
    accepted(&answer);
    let is_told = |err: &&str| err.contains("PV1^1^45") && err.contains("|W|");
    assert!(
        segments(&answer.1, "ERR").iter().any(is_told),
        "{}",
        answer.1
    );
    let listed = hospital.listed(CODE).await?;
    assert_eq!(1, listed.len(), "{listed:?}");
    assert_eq!("ADT-3", listed[0].record);
    hospital.serving.stop().await
}
