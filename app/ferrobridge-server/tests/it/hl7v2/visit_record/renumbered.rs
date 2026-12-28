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
    let patient = format!("{}^^^&2.999.1&ISO^MR", ADMITTED.patient);
    let merged = format!("|M\rMRG|{patient}||||{before}\rPV1|");
    step(event, control, ("1000", "WARD-1"))
        .written()
        .replace("VISIT-1", "VISIT-2")
        .replace("|M\rPV1|", &merged)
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
/// that one.
#[tokio::test]
async fn a_visit_before_that_is_not_the_patients_is_told_and_not_listed()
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
        assert_eq!(0, hospital.listed(TO_BE_ENDED).await?.len());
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
