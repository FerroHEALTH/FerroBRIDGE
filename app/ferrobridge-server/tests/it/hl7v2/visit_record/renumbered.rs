// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient of the emergency department who is admitted under a new visit number, the one
//! before in MRG-5 (#3580): two visits, of which the first has to be ended. No
//! specification governs what becomes of it: our own design.

use std::error::Error;

use super::{ADMITTED, Adt, Hospital, accepted};
use crate::hl7v2::segments;

/// The reason code of the visit before while it stands open.
const TO_BE_ENDED: &str = "visit-to-be-ended";

/// Returns the message `control` of `event` at `recorded` with the patient at `place`.
fn step(
    event: &'static str,
    control: &'static str,
    (recorded, place): (&'static str, &'static str),
) -> Adt<'static> {
    Adt {
        event,
        control,
        recorded,
        place,
        admitted: "",
        ..ADMITTED
    }
}

/// Returns the message `control` of `event` that gives the patient of the visit `before` the
/// number `VISIT-2`.
fn renumbered(event: &'static str, control: &'static str, before: &str) -> String {
    between(
        step(event, control, ("1000", "WARD-1")),
        ("VISIT-2", before),
    )
}

/// Returns `message` with the patient in the visit `now` and, in MRG-5, `before`.
fn between(message: Adt<'_>, (now, before): (&str, &str)) -> String {
    let patient = format!("{}^^^&2.999.1&ISO^MR", message.patient);
    let merged = format!("|M\rMRG|{patient}||||{before}\rPV1|");
    let written = message.written().replace("VISIT-1", now);
    written.replace("|M\rPV1|", &merged)
}

/// Returns the A07 `control` that brings the patient back from `VISIT-2` to `VISIT-1`.
fn back(control: &'static str, recorded: &'static str) -> String {
    let release = step("A07", control, (recorded, "ED-1"));
    between(release, ("VISIT-1", "VISIT-2"))
}

impl Hospital {
    /// Sends `message`, which is taken, and returns what its answer warns of the visit before.
    async fn warned(&self, message: &str, control: &str) -> Result<Vec<String>, Box<dyn Error>> {
        let answer = self.answered(message.as_bytes(), control).await?;
        accepted(&answer);
        let errors = segments(&answer.1, "ERR").into_iter();
        let of_mrg = errors.filter(|err| err.contains("MRG^1^5") && err.contains("|W|"));
        Ok(of_mrg.map(str::to_owned).collect())
    }

    /// Returns the place and the start of each visit, by the place.
    async fn stays(&self) -> Result<Vec<(String, String)>, Box<dyn Error>> {
        let mut stays = Vec::new();
        for (_, composition) in self.compositions().await? {
            let context = &composition["context"];
            let place = context["location"].as_str().ok_or("a place")?;
            let start = context["start_time"]["value"].as_str().ok_or("a start")?;
            let start = start.get(..16).ok_or("a time")?;
            stays.push((place.to_owned(), start.to_owned()));
        }
        stays.sort();
        Ok(stays)
    }
}

/// Returns the stays the cases expect: `place` at `hour` of the day.
fn stay(place: &str, hour: &str) -> (String, String) {
    (place.to_owned(), format!("2026-09-25T{hour}:00"))
}

#[tokio::test]
async fn an_admission_under_a_new_number_opens_a_visit_and_lists_the_one_before()
-> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(
        &hospital
            .send(step("A04", "ADT-1", ("0900", "ED-1")))
            .await?,
    );
    let before = hospital.visit().await?;
    let both = vec![stay("ED-1", "09"), stay("WARD-1", "10")];
    // Sent again as it is, and in a message of its own.
    for control in ["ADT-2", "ADT-2", "ADT-3"] {
        let warned = hospital
            .warned(&renumbered("A06", control, "VISIT-1"), control)
            .await?;
        let [one] = warned.as_slice() else {
            return Err(format!("{control}: one warning: {warned:?}").into());
        };
        assert!(one.contains("send an A03"), "{one}");
        assert!(!one.contains("VISIT-"), "no value is told: {one}");
        assert_eq!(both, hospital.stays().await?, "{control}");
        assert_eq!(1, hospital.listed(TO_BE_ENDED).await?.len(), "{control}");
    }
    let stands = hospital.compositions().await?;
    assert!(
        stands.iter().any(|(_, one)| *one == before.1),
        "the one before is unchanged"
    );

    accepted(
        &hospital
            .send(step("A03", "ADT-4", ("1005", "ED-1")))
            .await?,
    );
    assert_eq!(0, hospital.listed(TO_BE_ENDED).await?.len(), "it is ended");
    let warned = hospital
        .warned(&renumbered("A06", "ADT-5", "VISIT-1"), "ADT-5")
        .await?;
    assert_eq!(Vec::<String>::new(), warned, "nothing is left to do");
    assert_eq!(0, hospital.listed(TO_BE_ENDED).await?.len());
    assert_eq!(both, hospital.stays().await?);
    hospital.serving.stop().await
}

/// The visit before is not known, or it is one of another patient: nobody is asked to end
/// that one, and a person looks at the second, since a merge can be missing (#3699).
#[tokio::test]
async fn a_visit_before_that_is_not_the_patients_is_told_and_nobody_has_to_end_it()
-> Result<(), Box<dyn Error>> {
    for is_anothers in [false, true] {
        let Some(hospital) = Hospital::open().await? else {
            return Ok(());
        };
        let mut stays = vec![stay("WARD-1", "10")];
        if is_anothers {
            let of_another = Adt {
                patient: "synthetic-subject-0002",
                ..step("A04", "ADT-1", ("0900", "ED-1"))
            };
            accepted(&hospital.send(of_another).await?);
            stays.insert(0, stay("ED-1", "09"));
        }
        let warned = hospital
            .warned(&renumbered("A06", "ADT-2", "VISIT-1"), "ADT-2")
            .await?;
        let [one] = warned.as_slice() else {
            return Err(format!("one warning: {warned:?}").into());
        };
        assert!(one.contains("holds no visit of this patient"), "{one}");
        assert_eq!(stays, hospital.stays().await?, "of another {is_anothers}");
        assert!(!one.contains("VISIT-"), "no value is told: {one}");
        assert_eq!(0, hospital.listed(TO_BE_ENDED).await?.len());
        let listed = hospital.listed("visit-before-of-another-patient").await?;
        assert_eq!(usize::from(is_anothers), listed.len(), "a person looks");
        hospital.serving.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_release_under_a_new_number_changes_nothing() -> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    accepted(&hospital.send(ADMITTED).await?);
    let before = hospital.visit().await?;
    let message = renumbered("A07", "ADT-2", "VISIT-1");
    let (code, ack) = hospital.answered(message.as_bytes(), "ADT-2").await?;
    assert_eq!("AE", code, "{ack}");
    assert!(ack.contains("(MRG-5)"), "{ack}");
    assert_eq!(before, hospital.visit().await?, "the patient stays");
    assert_eq!(1, hospital.listed("visit-renumbered").await?.len());
    hospital.serving.stop().await
}

/// The visit an A07 goes back to is of another patient, or it was over by then (HL7 v2.5.1
/// §3.3.7: "PV1-19 - Visit Number can also be changed during this event").
#[tokio::test]
async fn a_release_to_a_visit_that_is_not_open_for_the_patient_changes_nothing()
-> Result<(), Box<dyn Error>> {
    for is_anothers in [false, true] {
        let Some(hospital) = Hospital::open().await? else {
            return Ok(());
        };
        let mut arrival = step("A04", "ADT-1", ("0900", "ED-1"));
        if is_anothers {
            arrival.patient = "synthetic-subject-0002";
        }
        accepted(&hospital.send(arrival).await?);
        let admission = renumbered("A06", "ADT-2", "VISIT-1");
        accepted(&hospital.answered(admission.as_bytes(), "ADT-2").await?);
        if !is_anothers {
            let discharge = step("A03", "ADT-3", ("1005", "ED-1"));
            accepted(&hospital.send(discharge).await?);
        }
        let stands = hospital.compositions().await?;
        let release = back("ADT-4", "1030");
        let (code, ack) = hospital.answered(release.as_bytes(), "ADT-4").await?;
        assert_eq!("AE", code, "of another {is_anothers}: {ack}");
        let (why, reason) = if is_anothers {
            ("of another patient", "visit-of-another-patient")
        } else {
            ("send an A04", "visit-renumbered")
        };
        assert!(ack.contains(why), "{ack}");
        assert_eq!(1, hospital.listed(reason).await?.len(), "{reason}");
        assert_eq!(stands, hospital.compositions().await?, "{reason}");
        hospital.serving.stop().await?;
    }
    Ok(())
}

/// A patient who was admitted by mistake goes back to the visit they came in.
#[tokio::test]
async fn a_release_goes_back_to_the_visit_before_and_lists_the_admission()
-> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let arrival = step("A04", "ADT-1", ("0900", "ED-1"));
    accepted(&hospital.send(arrival).await?);
    let admission = renumbered("A06", "ADT-2", "VISIT-1");
    accepted(&hospital.answered(admission.as_bytes(), "ADT-2").await?);
    let before = hospital.listed(TO_BE_ENDED).await?;
    let [arrived] = before.as_slice() else {
        return Err(format!("one entry: {before:?}").into());
    };
    let both = vec![stay("ED-1", "09"), stay("WARD-1", "10")];
    for control in ["ADT-3", "ADT-4"] {
        let warned = hospital.warned(&back(control, "1030"), control).await?;
        let [one] = warned.as_slice() else {
            return Err(format!("{control}: one warning: {warned:?}").into());
        };
        assert!(one.contains("A03") && one.contains("A11"), "{one}");
        let listed = hospital.listed(TO_BE_ENDED).await?;
        let [admitted] = listed.as_slice() else {
            return Err(format!("{control}: one entry: {listed:?}").into());
        };
        assert_ne!(arrived.id, admitted.id, "the arrival goes on");
        assert_eq!(both, hospital.stays().await?, "{control}");
    }
    // The admission comes once more, after the release that followed it.
    let late = renumbered("A06", "ADT-5", "VISIT-1");
    let warned = hospital.warned(&late, "ADT-5").await?;
    assert_eq!(Vec::<String>::new(), warned);
    assert_eq!(1, hospital.listed(TO_BE_ENDED).await?.len());

    for (event, control, recorded) in [("A07", "ADT-6", "1040"), ("A11", "ADT-7", "1050")] {
        let message = step(event, control, (recorded, "WARD-1")).written();
        let message = message.replace("VISIT-1", "VISIT-2");
        accepted(&hospital.answered(message.as_bytes(), control).await?);
    }
    assert_eq!(vec![stay("ED-1", "09")], hospital.stays().await?);
    assert_eq!(0, hospital.listed(TO_BE_ENDED).await?.len());
    hospital.serving.stop().await
}

/// The release arrives before the admission it follows, or after the end of the visit it
/// goes back to.
#[tokio::test]
async fn a_release_out_of_order_is_taken() -> Result<(), Box<dyn Error>> {
    let Some(hospital) = Hospital::open().await? else {
        return Ok(());
    };
    let arrival = step("A04", "ADT-1", ("0900", "ED-1"));
    accepted(&hospital.send(arrival).await?);
    let warned = hospital.warned(&back("ADT-3", "1030"), "ADT-3").await?;
    assert!(warned.iter().all(|one| one.contains("holds no visit")));
    assert_eq!(1, warned.len(), "{warned:?}");
    let admission = renumbered("A06", "ADT-2", "VISIT-1");
    let warned = hospital.warned(&admission, "ADT-2").await?;
    let [one] = warned.as_slice() else {
        return Err(format!("one warning: {warned:?}").into());
    };
    assert!(one.contains("back to the visit"), "{one}");
    assert_eq!(1, hospital.listed(TO_BE_ENDED).await?.len());

    let discharge = step("A03", "ADT-4", ("1100", "ED-1"));
    accepted(&hospital.send(discharge).await?);
    let warned = hospital.warned(&back("ADT-5", "1030"), "ADT-5").await?;
    assert_eq!(1, warned.len(), "the admission stands open: {warned:?}");
    assert_eq!(1, hospital.listed(TO_BE_ENDED).await?.len());
    hospital.serving.stop().await
}
